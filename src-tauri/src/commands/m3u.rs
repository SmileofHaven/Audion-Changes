// playlist export/import as an Extended M3U8 file.
//
// unlike the ZIP format, M3U never bundles audio — it's just a list of paths
// (optionally preceded by #EXTINF duration/title metadata). export writes
// paths verbatim (absolute, since that's what's stored in the db); import
// resolves each path either as-is (absolute) or relative to the m3u file's
// own directory, matching against the library by content hash the same way
// zip import does.

use crate::db::{models::TrackInsert, queries, Database};
use rusqlite::{params, Connection};
use std::io::Write;
use std::path::{Path, PathBuf};
use tauri::State;
use rayon::prelude::*;
use super::pipeline::capped_thread_count;

// export ======================================================================

struct M3uEntry {
    path: String,
    title: Option<String>,
    artist: Option<String>,
    duration: Option<i32>,
}

fn load_m3u_entries(conn: &Connection, playlist_id: i64) -> Result<Vec<M3uEntry>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT t.path, t.local_src, t.title, t.artist, t.duration
             FROM playlist_tracks pt
             JOIN tracks t ON t.id = pt.track_id
             WHERE pt.playlist_id = ?1
             ORDER BY pt.position ASC, pt.rowid ASC",
        )
        .map_err(|e| e.to_string())?;

    let result: Result<Vec<M3uEntry>, String> = stmt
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
        .map(|row| {
            let (path, local_src, title, artist, duration) = row.map_err(|e| e.to_string())?;
            Ok(M3uEntry {
                path: local_src.unwrap_or(path),
                title,
                artist,
                duration,
            })
        })
        .collect();
    result
}

fn write_m3u(entries: &[M3uEntry], dest: &Path) -> Result<usize, String> {
    let tmp_dest = dest.with_extension("part");
    let _ = std::fs::remove_file(&tmp_dest);

    let result = (|| -> Result<usize, String> {
        let file = std::fs::File::create(&tmp_dest)
            .map_err(|e| format!("Cannot create {}: {e}", tmp_dest.display()))?;
        let mut w = std::io::BufWriter::new(file);

        writeln!(w, "#EXTM3U").map_err(|e| e.to_string())?;

        for entry in entries {
            let duration = entry.duration.unwrap_or(-1);
            let label = match (&entry.artist, &entry.title) {
                (Some(a), Some(t)) => format!("{a} - {t}"),
                (None, Some(t)) => t.clone(),
                (Some(a), None) => a.clone(),
                (None, None) => Path::new(&entry.path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Unknown".to_string()),
            };
            writeln!(w, "#EXTINF:{duration},{label}").map_err(|e| e.to_string())?;
            writeln!(w, "{}", entry.path).map_err(|e| e.to_string())?;
        }

        w.flush().map_err(|e| e.to_string())?;
        Ok(entries.len())
    })();

    match result {
        Ok(count) => {
            std::fs::rename(&tmp_dest, dest).map_err(|e| {
                format!("Export succeeded but failed to finalize {}: {e}", dest.display())
            })?;
            Ok(count)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp_dest);
            Err(e)
        }
    }
}

#[tauri::command]
pub async fn export_playlist_m3u(
    playlist_id: i64,
    dest_path: String,
    db: State<'_, Database>,
) -> Result<serde_json::Value, String> {
    let dest = PathBuf::from(dest_path);
    let conn_arc = db.conn.clone();

    let track_count = tokio::task::spawn_blocking(move || {
        let conn = conn_arc.lock().map_err(|e| e.to_string())?;
        let entries = load_m3u_entries(&conn, playlist_id)?;
        write_m3u(&entries, &dest)
    })
    .await
    .map_err(|e| format!("Export task panicked: {e}"))??;

    Ok(serde_json::json!({ "track_count": track_count }))
}

fn load_liked_m3u_entries(conn: &Connection) -> Result<Vec<M3uEntry>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT t.path, t.local_src, t.title, t.artist, t.duration
             FROM liked_tracks lt
             JOIN tracks t ON t.id = lt.track_id
             ORDER BY lt.liked_at DESC",
        )
        .map_err(|e| e.to_string())?;

    let result: Result<Vec<M3uEntry>, String> = stmt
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
            Ok(M3uEntry {
                path: local_src.unwrap_or(path),
                title,
                artist,
                duration,
            })
        })
        .collect();
    result
}

#[tauri::command]
pub async fn export_liked_songs_m3u(
    dest_path: String,
    db: State<'_, Database>,
) -> Result<serde_json::Value, String> {
    let dest = PathBuf::from(dest_path);
    let conn_arc = db.conn.clone();

    let track_count = tokio::task::spawn_blocking(move || {
        let conn = conn_arc.lock().map_err(|e| e.to_string())?;
        let entries = load_liked_m3u_entries(&conn)?;
        write_m3u(&entries, &dest)
    })
    .await
    .map_err(|e| format!("Export task panicked: {e}"))??;

    Ok(serde_json::json!({ "track_count": track_count }))
}

// import ======================================================================

pub struct M3uImportSummary {
    pub playlist_id: i64,
    pub track_count: usize,
    pub added_count: usize,
    pub matched_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
}

struct ParsedEntry {
    /// resolved absolute path on disk, None for URLs or unresolvable relative paths
    resolved_path: Option<PathBuf>,
}

fn parse_m3u(content: &str, base_dir: &Path) -> Vec<ParsedEntry> {
    // strip a leading UTF-8 BOM if present
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);

    let mut entries = Vec::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        // URLs / streams: nothing to resolve on disk
        if line.starts_with("http://") || line.starts_with("https://") {
            entries.push(ParsedEntry { resolved_path: None });
            continue;
        }

        let candidate = PathBuf::from(line);
        let resolved = if candidate.is_absolute() {
            candidate
        } else {
            base_dir.join(candidate)
        };

        let resolved_path = if resolved.exists() { Some(resolved) } else { None };
        entries.push(ParsedEntry { resolved_path });
    }

    entries
}

fn resolve_track_id(conn: &Connection, insert: &TrackInsert) -> Result<(i64, bool), String> {
    if let Some(ref hash) = insert.content_hash {
        let existing: Option<i64> = conn
            .query_row(
                "SELECT id FROM tracks WHERE content_hash = ?1",
                params![hash],
                |row| row.get(0),
            )
            .ok();
        if let Some(id) = existing {
            return Ok((id, false));
        }
    }

    let (track_id, _) =
        queries::insert_or_update_track(conn, insert).map_err(|e| e.to_string())?;
    if track_id == 0 {
        return Err("insert_failed".to_string());
    }
    Ok((track_id, true))
}

/// core import logic shared by `import_playlist_m3u` (direct .m3u/.m3u8 file)
/// and `import_playlist_folder` (a folder produced by export_playlist_folder,
/// containing audio files + a bundled .m3u8). runs entirely inside spawn_blocking.
///
/// `playlist_name` is the caller's choice: the m3u's own filename for a bare
/// .m3u import, or the containing folder's name for a folder import (since our
/// own folder export always names the bundled file literally "playlist.m3u8").
fn import_m3u_blocking(
    conn_arc: std::sync::Arc<std::sync::Mutex<Connection>>,
    m3u_path: PathBuf,
    base_dir: PathBuf,
    playlist_name: String,
) -> Result<M3uImportSummary, String> {
    let content = std::fs::read_to_string(&m3u_path)
        .map_err(|e| format!("Cannot read {}: {e}", m3u_path.display()))?;

    // phase 1: no lock — parse + resolve paths + read tags. tag parsing (and,
    // for tracks new to the library, content hashing) is real cpu work, so it
    // runs on a small capped pool rather than serially — same technique the
    // folder-scan pipeline uses for library imports, minus its channel-based
    // batching, since rayon's indexed par_iter().collect() preserves the
    // original (m3u) order for free, which matters here and doesn't there.
    let parsed = parse_m3u(&content, &base_dir);
    let track_count = parsed.len();

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(capped_thread_count(track_count))
        .build()
        .map_err(|e| e.to_string())?;

    let inserts: Vec<Option<TrackInsert>> = pool.install(|| {
        parsed
            .par_iter()
            .map(|e| {
                e.resolved_path
                    .as_ref()
                    .and_then(|p| crate::scanner::extract_metadata(&p.to_string_lossy()))
            })
            .collect()
    });

    // phase 2: lock only for db writes
    let conn = conn_arc.lock().map_err(|e| e.to_string())?;
    let playlist_id = queries::create_playlist(&conn, &playlist_name, None)
        .map_err(|e| e.to_string())?;

    let mut added_count = 0;
    let mut matched_count = 0;
    let mut skipped_count = 0;
    let mut failed_count = 0;

    for insert in inserts {
        let Some(insert) = insert else {
            skipped_count += 1;
            continue;
        };
        match resolve_track_id(&conn, &insert) {
            Ok((track_id, was_new)) => {
                if was_new { added_count += 1; } else { matched_count += 1; }
                let _ = queries::add_track_to_playlist(&conn, playlist_id, track_id);
            }
            Err(_) => failed_count += 1,
        }
    }

    Ok(M3uImportSummary {
        playlist_id,
        track_count,
        added_count,
        matched_count,
        skipped_count,
        failed_count,
    })
}

#[tauri::command]
pub async fn import_playlist_m3u(
    m3u_path: String,
    db: State<'_, Database>,
) -> Result<serde_json::Value, String> {
    let path = PathBuf::from(&m3u_path);
    if !path.exists() {
        return Err("file_not_found".to_string());
    }

    let base_dir = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let playlist_name = path
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported Playlist".to_string());

    let conn_arc = db.conn.clone();

    let summary = tokio::task::spawn_blocking(move || {
        import_m3u_blocking(conn_arc, path, base_dir, playlist_name)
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

/// import a folder that may have been produced by export_playlist_folder:
/// looks for a bundled .m3u/.m3u8 directly inside the folder (non-recursive —
/// our own export always writes exactly "playlist.m3u8" at the top level) and,
/// if found, imports via the same ordered/tagged m3u path as import_playlist_m3u,
/// naming the playlist after the folder itself (since "playlist.m3u8" has no
/// useful name of its own).
///
/// returns `{ "matched": false }` when no bundled m3u is found, signalling the
/// frontend to fall back to the existing recursive folder-scan import instead.
#[tauri::command]
pub async fn import_playlist_folder(
    folder_path: String,
    db: State<'_, Database>,
) -> Result<serde_json::Value, String> {
    let folder = PathBuf::from(&folder_path);
    if !folder.exists() || !folder.is_dir() {
        return Err("Invalid folder path".to_string());
    }

    let m3u_path = find_bundled_m3u(&folder)?;
    let Some(m3u_path) = m3u_path else {
        return Ok(serde_json::json!({ "matched": false }));
    };

    let playlist_name = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.clone())
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported Playlist".to_string());

    let conn_arc = db.conn.clone();
    let base_dir = folder.clone();

    let summary = tokio::task::spawn_blocking(move || {
        import_m3u_blocking(conn_arc, m3u_path, base_dir, playlist_name)
    })
    .await
    .map_err(|e| format!("Import task panicked: {e}"))??;

    Ok(serde_json::json!({
        "matched": true,
        "playlistId": summary.playlist_id,
        "trackCount": summary.track_count,
        "addedCount": summary.added_count,
        "matchedCount": summary.matched_count,
        "skippedCount": summary.skipped_count,
        "failedCount": summary.failed_count,
    }))
}

/// top-level (non-recursive) scan for a .m3u/.m3u8 file. prefers exactly
/// "playlist.m3u8" (our own export's filename) if present, otherwise takes
/// the first m3u file found.
fn find_bundled_m3u(folder: &Path) -> Result<Option<PathBuf>, String> {
    let entries = std::fs::read_dir(folder)
        .map_err(|e| format!("Cannot read {}: {e}", folder.display()))?;

    let mut first_found: Option<PathBuf> = None;

    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_m3u = path
            .extension()
            .map(|e| {
                let e = e.to_string_lossy().to_lowercase();
                e == "m3u" || e == "m3u8"
            })
            .unwrap_or(false);
        if !is_m3u {
            continue;
        }
        if path.file_name().map(|n| n == "playlist.m3u8").unwrap_or(false) {
            return Ok(Some(path));
        }
        if first_found.is_none() {
            first_found = Some(path);
        }
    }

    Ok(first_found)
}
