//! Library diagnostics for background workers.

mod audit;

pub use audit::{DeepAuditOutcome, DeepAuditResult, audit_track};

use crate::art_cache::{ArtFormat, MAX_ART_BYTES};
use crate::db::LibraryDb;
use crate::exchange::collect_keys;
use crate::track_meta::ImportedPlaylist;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use symphonia::core::{io::MediaSourceStream, meta::Limit, probe::Hint};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HealthReport {
    pub tracks_checked: usize,
    /// Local date and time when the scan started.
    pub scanned_at: String,
    pub issues: Vec<HealthIssue>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HealthIssue {
    MissingFile(PathBuf),
    EmptyFile(PathBuf),
    UnreadableHeader(PathBuf),
    OrphanedReference {
        table: String,
        path_key: String,
        owner: Option<i64>,
    },
    DeadArtEntry(PathBuf),
}

/// Checks persisted track paths, database references and existing art cache entries.
/// Audio headers are probed without decoding PCM. Art cache eviction is expected and a
/// missing thumbnail alone is not reported. The scan makes no changes to the library or cache.
pub fn scan_library(
    db: &LibraryDb,
    art_cache_root: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<HealthReport, String> {
    let (tracks, orphans) = read_library(db).map_err(|error| error.to_string())?;
    let mut report = HealthReport {
        tracks_checked: tracks.len(),
        scanned_at: db
            .conn
            .query_row(
                "SELECT strftime('%Y-%m-%d %H:%M', 'now', 'localtime')",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?,
        ..HealthReport::default()
    };
    for (path, kind) in tracks {
        if cancelled() {
            return Err("Library scan cancelled".into());
        }
        report.issues.extend(check_track(path, &kind));
    }
    report.issues.extend(orphans);
    report.issues.extend(
        dead_art_entries(art_cache_root)
            .map_err(|error| format!("Read art cache at {}: {error}", art_cache_root.display()))?
            .into_iter()
            .map(HealthIssue::DeadArtEntry),
    );
    Ok(report)
}

type TrackPaths = Vec<(PathBuf, String)>;

fn read_library(db: &LibraryDb) -> rusqlite::Result<(TrackPaths, Vec<HealthIssue>)> {
    let tx = db.conn.unchecked_transaction()?;
    // Tracks of older imports are in a playlist tree only. A damaged tree could name any track.
    let mut listed = Some(HashSet::new());
    for json in tx
        .prepare("SELECT playlists_json FROM imported_crates")?
        .query_map([], |row| row.get::<_, String>(0))?
    {
        match (
            serde_json::from_str::<Vec<ImportedPlaylist>>(&json?),
            &mut listed,
        ) {
            (Ok(playlists), Some(keys)) => collect_keys(&playlists, keys),
            _ => listed = None,
        }
    }
    let tracks = {
        // A row that nothing shows only keeps the analysis of a track that left the library.
        let mut query = tx.prepare(
            "SELECT path, media_kind, path_key,
                in_library = 1
                OR EXISTS (SELECT 1 FROM crate_tracks c WHERE c.path_key = t.path_key)
                OR EXISTS (SELECT 1 FROM prepare_tracks p WHERE p.path_key = t.path_key)
                OR EXISTS (SELECT 1 FROM deck_tracks d WHERE d.path_key = t.path_key)
             FROM tracks t ORDER BY path_key",
        )?;
        let mut rows = query.query([])?;
        let mut tracks = Vec::new();
        while let Some(row) = rows.next()? {
            let key: String = row.get(2)?;
            if row.get(3)? || listed.as_ref().is_none_or(|keys| keys.contains(&key)) {
                tracks.push((PathBuf::from(row.get::<_, String>(0)?), row.get(1)?));
            }
        }
        tracks
    };
    let orphans = {
        let mut query = tx.prepare(
            "SELECT 'track_tags' AS table_name, tag.path_key, NULL AS owner
             FROM track_tags tag LEFT JOIN tracks t USING (path_key)
             WHERE t.path_key IS NULL
             GROUP BY tag.path_key
             UNION ALL
             SELECT 'crate_tracks', ct.path_key, ct.crate_id
             FROM crate_tracks ct LEFT JOIN tracks t USING (path_key)
             LEFT JOIN crates c ON c.id = ct.crate_id
             WHERE t.path_key IS NULL OR c.id IS NULL
             UNION ALL
             SELECT 'prepare_tracks', p.path_key, NULL
             FROM prepare_tracks p LEFT JOIN tracks t USING (path_key)
             WHERE t.path_key IS NULL
             UNION ALL
             SELECT 'deck_tracks', dt.path_key, dt.deck
             FROM deck_tracks dt LEFT JOIN tracks t USING (path_key)
             WHERE t.path_key IS NULL OR dt.deck NOT IN (0, 1)
             UNION ALL
             SELECT 'decks.selected_key', d.selected_key, d.deck
             FROM decks d LEFT JOIN deck_tracks dt
               ON dt.deck = d.deck AND dt.path_key = d.selected_key
             WHERE d.selected_key IS NOT NULL AND dt.path_key IS NULL
             UNION ALL
             SELECT 'decks.loaded_key', d.loaded_key, d.deck
             FROM decks d LEFT JOIN deck_tracks dt
               ON dt.deck = d.deck AND dt.path_key = d.loaded_key
             WHERE d.loaded_key IS NOT NULL AND dt.path_key IS NULL
             ORDER BY table_name, path_key, owner",
        )?;
        query
            .query_map([], |row| {
                Ok(HealthIssue::OrphanedReference {
                    table: row.get(0)?,
                    path_key: row.get(1)?,
                    owner: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?
    };
    tx.commit()?;
    Ok((tracks, orphans))
}

fn check_track(path: PathBuf, kind: &str) -> Option<HealthIssue> {
    match fs::metadata(&path).and_then(|metadata| {
        if !metadata.is_file() {
            return Ok(Some(HealthIssue::UnreadableHeader(path.clone())));
        }
        let file = File::open(&path)?;
        if file.metadata()?.len() == 0 {
            return Ok(Some(HealthIssue::EmptyFile(path.clone())));
        }
        let readable = if kind == "video" {
            // Video can use containers outside the audio demuxer's support.
            let mut prefix = [0; 1];
            (&file).read_exact(&mut prefix).is_ok()
        } else {
            probe_audio(file, &path)
        };
        Ok((!readable).then(|| HealthIssue::UnreadableHeader(path.clone())))
    }) {
        Ok(issue) => issue,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Some(HealthIssue::MissingFile(path))
        }
        Err(_) => Some(HealthIssue::UnreadableHeader(path)),
    }
}

fn probe_audio(file: File, path: &Path) -> bool {
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        hint.with_extension(extension);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let metadata = symphonia::core::meta::MetadataOptions {
        limit_metadata_bytes: Limit::Maximum(0),
        limit_visual_bytes: Limit::Maximum(0),
    };
    symphonia::default::get_probe()
        .format(&hint, stream, &Default::default(), &metadata)
        .is_ok_and(|probed| !probed.format.tracks().is_empty())
}

fn dead_art_entries(root: &Path) -> io::Result<Vec<PathBuf>> {
    let shards = match fs::read_dir(root) {
        Ok(shards) => shards,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut dead = Vec::new();
    for shard in shards {
        let shard = shard?;
        let shard_name = shard.file_name();
        let Some(shard_name) = shard_name.to_str().filter(|name| name.len() <= 2) else {
            continue;
        };
        if !valid_art_key(shard_name) || !shard.file_type()?.is_dir() {
            continue;
        }
        let entries = match fs::read_dir(shard.path()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some((key, extension)) = name.to_str().and_then(|name| name.rsplit_once('.'))
            else {
                continue;
            };
            if !valid_art_key(key)
                || &key[..key.len().min(2)] != shard_name
                || !entry.file_type()?.is_file()
                || !["jpg", "png", "gif", "webp", "bmp"]
                    .iter()
                    .any(|ext| extension.eq_ignore_ascii_case(ext))
            {
                continue;
            }
            let path = entry.path();
            match art_header_matches(&path, extension) {
                Ok(true) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Ok(false) | Err(_) => dead.push(path),
            }
        }
    }
    dead.sort_unstable();
    Ok(dead)
}

fn valid_art_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn art_header_matches(path: &Path, extension: &str) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size == 0 || size > MAX_ART_BYTES as u64 {
        return Ok(false);
    }
    let mut header = [0; 12];
    let header = &mut header[..size.min(12) as usize];
    file.read_exact(header)?;
    Ok(ArtFormat::detect(header)
        .is_some_and(|format| extension.eq_ignore_ascii_case(format.extension())))
}

#[cfg(test)]
mod tests;
