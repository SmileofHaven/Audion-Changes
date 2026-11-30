// playlist export as a plain folder: <dest>/<Playlist Name>/ containing the
// audio files (flat, deduplicated names) plus a playlist.m3u8 that references
// them by relative (bare) filename — so the folder is self-contained and
// portable (drag it anywhere, the m3u8 still resolves).
//
// same 2-phase lock discipline as export.rs: metadata loaded under a short
// lock, then all file copying happens with no lock held.

use rusqlite::{params, Connection};
use std::io::Write;
use std::path::{Path, PathBuf};
use tauri::State;
use rayon::prelude::*;
use super::pipeline::capped_thread_count;

struct FolderEntry {
    local_path: Option<PathBuf>,
    title: Option<String>,
    artist: Option<String>,
    duration: Option<i32>,
}

pub struct FolderExportSummary {
    pub dest_dir: PathBuf,
    pub track_count: usize,
    pub skipped_count: usize,
}

fn sanitize_name(raw: &str) -> String {
    // strip characters invalid in Windows path segments; collapse the result
    // if it ends up empty
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if (c as u32) < 0x20 => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    if trimmed.is_empty() { "Playlist".to_string() } else { trimmed }
}

fn dedupe_filename(raw: &str, seen: &mut std::collections::HashMap<String, u32>) -> String {
    let count = seen.entry(raw.to_owned()).or_insert(0);
    if *count == 0 {
        *count += 1;
        raw.to_owned()
    } else {
        let stem = Path::new(raw)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| raw.to_owned());
        let ext = Path::new(raw)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let name = format!("{stem}_{count}{ext}");
        *count += 1;
        name
    }
}

// phase 1: load metadata (call with lock held) ==================================

fn load_entries(conn: &Connection, playlist_id: i64) -> Result<(String, Vec<FolderEntry>), String> {
    let playlist_name: String = conn
        .query_row(
            "SELECT name FROM playlists WHERE id = ?1",
            params![playlist_id],
            |row| row.get(0),
        )
        .map_err(|e| format!("Playlist {playlist_id} not found: {e}"))?;

    let mut stmt = conn
        .prepare(
            "SELECT t.path, t.local_src, t.title, t.artist, t.duration
             FROM playlist_tracks pt
             JOIN tracks t ON t.id = pt.track_id
             WHERE pt.playlist_id = ?1
             ORDER BY pt.position ASC, pt.rowid ASC",
        )
        .map_err(|e| e.to_string())?;

    let entries = stmt
        .query_map(params![playlist_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<i32>>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .map(|row| -> Result<FolderEntry, String> {
            let (path, local_src, title, artist, duration) = row.map_err(|e| e.to_string())?;
            let candidate = local_src.unwrap_or(path);
            let abs_path = PathBuf::from(&candidate);
            let local_path = if abs_path.exists() { Some(abs_path) } else { None };
            Ok(FolderEntry { local_path, title, artist, duration })
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok((playlist_name, entries))
}

// phase 2: copy files + write m3u8 (no lock held) ================================

fn write_folder(
    playlist_name: &str,
    entries: Vec<FolderEntry>,
    parent_dir: &Path,
) -> Result<FolderExportSummary, String> {
    let folder_name = sanitize_name(playlist_name);
    let mut dest_dir = parent_dir.join(&folder_name);

    // avoid clobbering an existing folder of the same name
    if dest_dir.exists() {
        let mut n = 2;
        loop {
            let candidate = parent_dir.join(format!("{folder_name} ({n})"));
            if !candidate.exists() {
                dest_dir = candidate;
                break;
            }
            n += 1;
        }
    }

    std::fs::create_dir_all(&dest_dir)
        .map_err(|e| format!("Cannot create {}: {e}", dest_dir.display()))?;

    let mut seen_names: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    let mut m3u_lines: Vec<String> = vec!["#EXTM3U".to_string()];
    let track_count = entries.len();
    let mut skipped_count = 0;

    let result = (|| -> Result<(), String> {
        // pass 1 (sequential, cheap): compute deduplicated dest filenames and
        // build the m3u lines — this has to stay sequential since dedupe_filename
        // depends on processing entries in order, and the m3u must reflect
        // playlist order regardless of copy completion order
        struct CopyJob {
            src: PathBuf,
            dest: PathBuf,
        }
        let mut jobs = Vec::new();

        for entry in &entries {
            let Some(src_path) = &entry.local_path else {
                skipped_count += 1;
                continue;
            };

            let raw_name = src_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "track.bin".to_string());
            let file_name = dedupe_filename(&raw_name, &mut seen_names);
            let out_path = dest_dir.join(&file_name);

            let duration = entry.duration.unwrap_or(-1);
            let label = match (&entry.artist, &entry.title) {
                (Some(a), Some(t)) => format!("{a} - {t}"),
                (None, Some(t)) => t.clone(),
                (Some(a), None) => a.clone(),
                (None, None) => Path::new(&file_name)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Unknown".to_string()),
            };
            m3u_lines.push(format!("#EXTINF:{duration},{label}"));
            // bare relative filename — playlist folder is self-contained
            m3u_lines.push(file_name);

            jobs.push(CopyJob { src: src_path.clone(), dest: out_path });
        }

        // pass 2 (parallel, capped): each track copies to its own independent
        // destination file, so — unlike the zip export, which must serialize
        // into one output file — there's no single-writer bottleneck here.
        // multiple threads copying genuinely helps, capped the same way as
        // zip extraction (platform-aware, see pipeline.rs).
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(capped_thread_count(jobs.len()))
            .build()
            .map_err(|e| e.to_string())?;

        let copy_results: Vec<Result<(), String>> = pool.install(|| {
            jobs.par_iter()
                .map(|job| {
                    std::fs::copy(&job.src, &job.dest)
                        .map(|_| ())
                        .map_err(|e| format!("IO error copying {}: {e}", job.src.display()))
                })
                .collect()
        });
        for r in copy_results {
            r?;
        }

        let m3u_path = dest_dir.join("playlist.m3u8");
        let mut m3u_file = std::fs::File::create(&m3u_path)
            .map_err(|e| format!("Cannot write {}: {e}", m3u_path.display()))?;
        writeln!(m3u_file, "{}", m3u_lines.join("\n")).map_err(|e| e.to_string())?;

        Ok(())
    })();

    match result {
        Ok(()) => Ok(FolderExportSummary { dest_dir, track_count, skipped_count }),
        Err(e) => {
            // best-effort cleanup of the partially-written folder
            let _ = std::fs::remove_dir_all(&dest_dir);
            Err(e)
        }
    }
}

fn map_folder_entry_row(
    path: String,
    local_src: Option<String>,
    title: Option<String>,
    artist: Option<String>,
    duration: Option<i32>,
) -> FolderEntry {
    let candidate = local_src.unwrap_or(path);
    let abs_path = PathBuf::from(&candidate);
    let local_path = if abs_path.exists() { Some(abs_path) } else { None };
    FolderEntry { local_path, title, artist, duration }
}

fn load_liked_entries(conn: &Connection) -> Result<Vec<FolderEntry>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT t.path, t.local_src, t.title, t.artist, t.duration
             FROM liked_tracks lt
             JOIN tracks t ON t.id = lt.track_id
             ORDER BY lt.liked_at DESC",
        )
        .map_err(|e| e.to_string())?;

    let result: Result<Vec<FolderEntry>, String> = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<i32>>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .map(|row| {
            let (path, local_src, title, artist, duration) = row.map_err(|e| e.to_string())?;
            Ok(map_folder_entry_row(path, local_src, title, artist, duration))
        })
        .collect();
    result
}

#[tauri::command]
pub async fn export_liked_songs_folder(
    dest_dir: String,
    db: State<'_, crate::db::Database>,
) -> Result<serde_json::Value, String> {
    let parent_dir = PathBuf::from(dest_dir);
    if !parent_dir.exists() || !parent_dir.is_dir() {
        return Err("Invalid destination folder".to_string());
    }

    let conn_arc = db.conn.clone();

    let summary = tokio::task::spawn_blocking(move || {
        let entries = {
            let conn = conn_arc.lock().map_err(|e| e.to_string())?;
            load_liked_entries(&conn)?
        };
        write_folder("Liked Songs", entries, &parent_dir)
    })
    .await
    .map_err(|e| format!("Export task panicked: {e}"))??;

    Ok(serde_json::json!({
        "destDir": summary.dest_dir.to_string_lossy(),
        "trackCount": summary.track_count,
        "skippedCount": summary.skipped_count,
    }))
}

#[tauri::command]
pub async fn export_playlist_folder(
    playlist_id: i64,
    dest_dir: String,
    db: State<'_, crate::db::Database>,
) -> Result<serde_json::Value, String> {
    let parent_dir = PathBuf::from(dest_dir);
    if !parent_dir.exists() || !parent_dir.is_dir() {
        return Err("Invalid destination folder".to_string());
    }

    let conn_arc = db.conn.clone();

    let summary = tokio::task::spawn_blocking(move || {
        let (playlist_name, entries) = {
            let conn = conn_arc.lock().map_err(|e| e.to_string())?;
            load_entries(&conn, playlist_id)?
        };
        // lock released before any file I/O begins
        write_folder(&playlist_name, entries, &parent_dir)
    })
    .await
    .map_err(|e| format!("Export task panicked: {e}"))??;

    Ok(serde_json::json!({
        "destDir": summary.dest_dir.to_string_lossy(),
        "trackCount": summary.track_count,
        "skippedCount": summary.skipped_count,
    }))
}
