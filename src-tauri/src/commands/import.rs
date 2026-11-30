// playlist import from a ZIP produced by our own export (see commands::export)
//
// 2-phase, mirroring export.rs but reversed:
//   1 : no lock : extract zip to disk + parse metadata for every track (file I/O + tag parsing)
//   2 : short lock : create playlist, insert/resolve tracks, wire up playlist_tracks
//
// duplicate handling: tracks are matched by content_hash against the existing library.
// If a match is found the *existing* track_id is reused (not skipped) so playlists
// re-import cleanly even when some/most tracks are already in the library.

use crate::db::{models::TrackInsert, queries, Database};
use rusqlite::{params, Connection};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use tauri::{Manager, State};
use rayon::prelude::*;
use super::pipeline::capped_thread_count;

// manifest mirror (subset of export::ExportPlaylist/ExportTrack we actually need) =========

// title/artist/album etc. are re-derived from the extracted file's own tags rather than
// trusted from the manifest, so only zip_path (needed to locate the bundled file) is kept.
#[derive(Deserialize)]
struct ManifestTrack {
    zip_path: Option<String>,
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
    cover_url: Option<String>,
    tracks: Vec<ManifestTrack>,
}

pub struct ImportSummary {
    pub playlist_id: i64,
    /// tracks listed in the manifest
    pub track_count: usize,
    /// tracks newly inserted into the library
    pub added_count: usize,
    /// tracks matched to an already-existing library track (by content hash)
    pub matched_count: usize,
    /// tracks that had no bundled file in the zip (were streaming-only at export time)
    pub skipped_count: usize,
    /// tracks whose bundled file failed to parse (corrupt/unsupported) — not fatal to the rest
    pub failed_count: usize,
}

// phase 1: extract zip + read tags (no db lock held) ===========================

struct ExtractedTrack {
    manifest: ManifestTrack,
    insert: Option<TrackInsert>,
}

/// one unit of work for a worker thread: pull the bundled file for this manifest
/// track out of the zip, write it to disk, then parse its tags. all in one shot
/// per thread since both steps need to happen regardless, and fusing them avoids
/// a second serial pass over the extracted files.
struct ExtractJob {
    manifest_index: usize,
    zip_name: String,
}

fn extract_and_read(zip_path: &Path, extract_dir: &Path) -> Result<(String, Option<String>, Vec<ExtractedTrack>), String> {
    let file = std::fs::File::open(zip_path)
        .map_err(|e| format!("Cannot open {}: {e}", zip_path.display()))?;
    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|e| format!("Not a valid zip file: {e}"))?;

    // playlist.json first
    let manifest: Manifest = {
        let mut entry = archive
            .by_name("playlist.json")
            .map_err(|_| "playlist.json not found in zip — not an Audion export".to_string())?;
        let mut buf = String::new();
        std::io::Read::read_to_string(&mut entry, &mut buf).map_err(|e| e.to_string())?;
        serde_json::from_str(&buf).map_err(|e| format!("Invalid playlist.json: {e}"))?
    };

    std::fs::create_dir_all(extract_dir)
        .map_err(|e| format!("Cannot create {}: {e}", extract_dir.display()))?;

    // drop the archive handle now — worker threads each open their own, since
    // ZipArchive<BufReader<File>> isn't shareable across threads and re-opening
    // is cheap (central directory parse is just metadata, not file contents)
    drop(archive);

    let Manifest { name, cover_url, tracks } = manifest;

    let jobs: Vec<ExtractJob> = tracks
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            m.zip_path.clone().map(|zip_name| ExtractJob { manifest_index: i, zip_name })
        })
        .collect();

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(capped_thread_count(jobs.len()))
        .build()
        .map_err(|e| e.to_string())?;

    let job_results: Vec<(usize, Option<TrackInsert>)> = pool.install(|| {
        jobs.par_iter()
            .map(|job| {
                // each worker opens its own handle — read-only opens of the
                // same path are safe to do concurrently on windows/linux/macos/android
                let insert = (|| -> Option<TrackInsert> {
                    let file = std::fs::File::open(zip_path).ok()?;
                    let mut archive = zip::ZipArchive::new(std::io::BufReader::new(file)).ok()?;
                    let mut entry = archive.by_name(&job.zip_name).ok()?;

                    // zip_name is "files/<name>" — flatten into extract_dir/<name>
                    // so we don't have to trust nested zip paths for filesystem writes
                    let file_name = Path::new(&job.zip_name)
                        .file_name()
                        .map(|n| n.to_owned())
                        .unwrap_or_else(|| std::ffi::OsString::from(&job.zip_name));
                    let dest_path = extract_dir.join(file_name);

                    let mut out = std::fs::File::create(&dest_path).ok()?;
                    std::io::copy(&mut entry, &mut out).ok()?;
                    drop(out);

                    crate::scanner::extract_metadata(&dest_path.to_string_lossy())
                })();

                (job.manifest_index, insert)
            })
            .collect()
    });

    let mut extracted: Vec<Option<ExtractedTrack>> = tracks.iter().map(|_| None).collect();
    for (idx, insert) in job_results {
        extracted[idx] = Some(ExtractedTrack {
            manifest: ManifestTrack { zip_path: tracks[idx].zip_path.clone() },
            insert,
        });
    }
    // fill in the tracks that had no zip_path at all (streaming-only at export time)
    for (i, m) in tracks.into_iter().enumerate() {
        if extracted[i].is_none() {
            extracted[i] = Some(ExtractedTrack { manifest: m, insert: None });
        }
    }

    let extracted: Vec<ExtractedTrack> = extracted.into_iter().map(|e| e.unwrap()).collect();

    Ok((name, cover_url, extracted))
}

// phase 2: write to db (lock held only here) ====================================

fn resolve_track_id(conn: &Connection, insert: &TrackInsert) -> Result<(i64, bool), String> {
    // matched-existing check by content hash, regardless of the (temp) path we imported from
    if let Some(ref hash) = insert.content_hash {
        let existing: Option<i64> = conn
            .query_row(
                "SELECT id FROM tracks WHERE content_hash = ?1",
                params![hash],
                |row| row.get(0),
            )
            .ok();
        if let Some(id) = existing {
            return Ok((id, false)); // matched, not newly added
        }
    }

    let (track_id, _was_new) =
        queries::insert_or_update_track(conn, insert).map_err(|e| e.to_string())?;
    if track_id == 0 {
        return Err("insert_failed".to_string());
    }
    Ok((track_id, true)) // newly added
}

fn write_to_db(
    conn: &Connection,
    manifest_name: String,
    cover_url: Option<String>,
    extracted: Vec<ExtractedTrack>,
) -> Result<ImportSummary, String> {
    let playlist_id = queries::create_playlist(conn, &manifest_name, cover_url.as_deref())
        .map_err(|e| e.to_string())?;

    let track_count = extracted.len();
    let mut added_count = 0;
    let mut matched_count = 0;
    let mut skipped_count = 0;
    let mut failed_count = 0;

    for entry in extracted {
        let Some(insert) = entry.insert else {
            // either no zip_path (streaming-only at export) or bundled file failed to parse
            if entry.manifest.zip_path.is_some() {
                failed_count += 1;
            } else {
                skipped_count += 1;
            }
            continue;
        };

        match resolve_track_id(conn, &insert) {
            Ok((track_id, was_new)) => {
                if was_new {
                    added_count += 1;
                } else {
                    matched_count += 1;
                }
                let _ = queries::add_track_to_playlist(conn, playlist_id, track_id);
            }
            Err(_) => failed_count += 1,
        }
    }

    Ok(ImportSummary {
        playlist_id,
        track_count,
        added_count,
        matched_count,
        skipped_count,
        failed_count,
    })
}

// public entry point ==========================================================

#[tauri::command]
pub async fn import_playlist_zip(
    app: tauri::AppHandle,
    zip_path: String,
    db: State<'_, Database>,
) -> Result<serde_json::Value, String> {
    let zip_path = PathBuf::from(zip_path);
    if !zip_path.exists() {
        return Err("file_not_found".to_string());
    }

    let app_data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let extract_dir = app_data_dir
        .join("imports")
        .join("zip")
        .join(uuid::Uuid::new_v4().to_string());

    let conn_arc = db.conn.clone();
    let extract_dir_clone = extract_dir.clone();

    let summary = tokio::task::spawn_blocking(move || {
        // phase 1 : no lock — extract + tag-parse
        let (name, cover_url, extracted) = extract_and_read(&zip_path, &extract_dir_clone)?;

        // phase 2 : lock only for the db writes
        let conn = conn_arc.lock().map_err(|e| e.to_string())?;
        write_to_db(&conn, name, cover_url, extracted)
    })
    .await
    .map_err(|e| format!("Import task panicked: {e}"))??;

    Ok(serde_json::json!({
        "playlistId": summary.playlist_id,
        "trackCount": summary.track_count,
        "addedCount": summary.added_count,
        "matchedCount": summary.matched_count,
        "skippedCount": summary.skipped_count,
        "failedCount": summary.failed_count,
    }))
}
