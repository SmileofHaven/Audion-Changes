// small helper shared by export.rs and folder_export.rs: a single background
// thread that reads a sequence of files into memory one (or two) buffers
// ahead of the caller, so the caller — which is doing the actual write to a
// single output — never blocks waiting on disk reads.
//
// deliberately NOT "many reader threads": with one writer on the other end
// (a single zip file, or sequential folder-copy), more readers just contend
// for the same source disk without speeding up the bottleneck, which is the
// write side. one extra reader thread is enough to hide read latency behind
// write latency — the classic double-buffered producer/consumer pattern.

use std::path::PathBuf;
use crossbeam::channel::{bounded, Receiver};

// thread count shared by every parallel cpu-bound pass in the import/export
// commands (zip extraction + tag parsing, m3u/folder tag parsing for tracks
// new to the library). scaled to the platform rather than a single fixed
// number:
//  - desktop (windows/linux/macos): scale with core count, but still capped —
//    this work is I/O + per-file tag parsing, not raw compute, so a 32-core
//    workstation gains little past ~8 threads; it's scheduling overhead
//    past that point, not real throughput
//  - android: capped much lower regardless of how many cores the device
//    reports — more concurrent threads means more battery drain / thermal
//    throttling risk on hardware that isn't plugged in, so we deliberately
//    don't chase every core here even on an 8-core flagship
//  - never exceeds job_count — no point spawning idle threads for a
//    handful of tracks
pub fn capped_thread_count(job_count: usize) -> usize {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);

    #[cfg(target_os = "android")]
    let platform_cap = 4;
    #[cfg(not(target_os = "android"))]
    let platform_cap = 8;

    cpus.min(platform_cap).max(1).min(job_count.max(1))
}

pub struct PrefetchedFile {
    pub path: PathBuf,
    pub data: Result<Vec<u8>, String>,
}

/// spawns one reader thread that reads `paths` in order into memory, sending
/// each buffer through a small bounded channel. capacity 2 means the reader
/// can get at most one file ahead of whatever the caller is doing with the
/// previous buffer — enough to hide read latency without unbounded memory
/// growth on a playlist with many large (lossless) tracks.
///
/// the receiver yields items in the same order `paths` was given. if the
/// caller drops the Receiver early (e.g. it hit an unrelated error and is
/// bailing out), the reader thread notices the next failed send and stops
/// reading rather than prefetching into the void.
pub fn prefetch_reader(paths: Vec<PathBuf>) -> Receiver<PrefetchedFile> {
    let (tx, rx) = bounded(2);
    std::thread::spawn(move || {
        for path in paths {
            let data = std::fs::read(&path)
                .map_err(|e| format!("Cannot read {}: {e}", path.display()));
            if tx.send(PrefetchedFile { path: path.clone(), data }).is_err() {
                break;
            }
        }
    });
    rx
}
