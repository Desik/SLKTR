//! Writes a reviewed import in one transaction. A failure leaves the library as it was.

use super::details::Field;
use super::model::SavedLoops;
use super::plan::{ImportPreview, ImportSummary, PlannedTrack, analysis_of, find_source, title_of};
use crate::crate_list::{CrateEntry, MediaKind};
use crate::db::{AnaRow, Cols, LibraryDb, cache_with, enum_name, exec, insert_row, store_cached};
use crate::track_meta::CachedTrackAnalysis;
use rusqlite::{Connection, TransactionBehavior, params};
use std::path::{Path, PathBuf};

/// Saves an automatic backup, then applies the import. Use this unless the caller has just made
/// that backup itself, as the app's library worker does before every change.
///
/// `keep` is the number of automatic backups to keep, as in
/// [`crate::backup::automatic_snapshot`]. Returns what was done and where the backup is.
pub fn import_with_backup(
    db: &mut LibraryDb,
    config_dir: &Path,
    keep: u32,
    preview: &ImportPreview,
) -> Result<(ImportSummary, PathBuf), String> {
    // Do not spend a backup on an import that cannot go ahead.
    confirmed(preview)?;
    preview.revision.check(&db.conn)?;
    let backup = crate::backup::automatic_snapshot(config_dir, keep)
        .map_err(|error| format!("Nothing was imported, because the backup failed: {error}"))?;
    apply_import(db, preview).map(|summary| (summary, backup))
}

fn confirmed(preview: &ImportPreview) -> Result<(), String> {
    let summary = preview.summary();
    if preview.large_removal() {
        return Err(format!(
            "This import would remove {} of {} tracks and {} of {} playlist entries that came from \
             this source. Confirm that first.",
            summary.removed, summary.owned_tracks, summary.entries_removed, summary.owned_entries
        ));
    }
    Ok(())
}

/// Applies a reviewed import, all or nothing. Refuses when the library changed since the preview.
///
/// This makes no backup. See [`import_with_backup`].
pub fn apply_import(db: &mut LibraryDb, preview: &ImportPreview) -> Result<ImportSummary, String> {
    confirmed(preview)?;
    let fail = |error: rusqlite::Error| format!("Import: {error}");
    let tx = db
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(fail)?;
    preview.revision.check(&tx)?;
    if let Some(moves) = &preview.moves {
        moves.apply(&tx)?;
    }
    let source = write_source(&tx, preview)?;
    for track in &preview.tracks {
        write_track(&tx, preview, source, track)?;
    }
    write_tree(&tx, preview, source)?;
    for key in &preview.released {
        exec(
            &tx,
            "DELETE FROM import_tracks WHERE source_id = ?1 AND source_key = ?2",
            params![source, key],
        )?;
    }
    for key in &preview.removals {
        exec(&tx, "DELETE FROM tracks WHERE path_key = ?1", [key])?;
    }
    tx.commit().map_err(fail)?;
    Ok(preview.summary.clone())
}

fn write_source(conn: &Connection, preview: &ImportPreview) -> Result<i64, String> {
    let exchange = &preview.exchange;
    let source = &exchange.source;
    exec(
        conn,
        "INSERT INTO import_sources (format, source_path, source_path_key, last_mtime, last_size,
            last_sync_at, mode, vendor_identity, vendor_schema_version)
         VALUES (?1, ?2, ?3, ?4, ?5, unixepoch() * 1000, ?6, ?7, ?8)
         ON CONFLICT (format, source_path_key) DO UPDATE SET source_path = excluded.source_path,
            last_mtime = excluded.last_mtime, last_size = excluded.last_size,
            last_sync_at = excluded.last_sync_at, mode = excluded.mode,
            vendor_identity = excluded.vendor_identity,
            vendor_schema_version = excluded.vendor_schema_version",
        params![
            exchange.format.id(),
            source.path.to_string_lossy(),
            source.key(),
            source
                .modified_unix_ms
                .and_then(|ms| i64::try_from(ms).ok()),
            source.size.and_then(|size| i64::try_from(size).ok()),
            preview.mode.id(),
            source.vendor,
            source.vendor_version,
        ],
    )?;
    find_source(conn, exchange)?.ok_or_else(|| "Import: the source was not saved".into())
}

fn write_track(
    conn: &Connection,
    preview: &ImportPreview,
    source: i64,
    track: &PlannedTrack,
) -> Result<(), String> {
    let given = &preview.exchange.tracks[track.source];
    let details = &track.details;
    let fingerprint = track.fingerprint.unwrap_or_default();
    let title = details.title.clone().unwrap_or_else(|| title_of(given));
    if track.insert {
        let format = track
            .path
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_uppercase())
            .unwrap_or_default();
        let entry = CrateEntry {
            path: track.path.clone(),
            title: title.clone(),
            artist: details.artist.clone(),
            format,
            duration: track.duration,
            media_kind: MediaKind::Audio,
            thumb_hash: None,
        };
        let cached = CachedTrackAnalysis {
            path: track.path.clone(),
            fingerprint,
            analysis: analysis_of(details, fingerprint),
        };
        let row = AnaRow::new(&cached)?;
        insert_row(
            conn,
            &track.key,
            &track.path,
            track.enters_library,
            Some(&Cols::of(&entry)),
            preview.exchange.format.describes_tracks().then_some(&row),
        )?;
        write_extras(conn, track)?;
    } else {
        if track.enters_library {
            exec(
                conn,
                "UPDATE tracks SET in_library = 1 WHERE path_key = ?1",
                [&track.key],
            )?;
        }
        exec(
            conn,
            "UPDATE tracks SET duration_secs = COALESCE(duration_secs, ?2) WHERE path_key = ?1",
            params![track.key, track.duration],
        )?;
        if !track.changed.is_empty() {
            update_track(conn, track, &title)?;
        }
    }
    let json = serde_json::to_string(given).map_err(|error| format!("Import: {error}"))?;
    // The `in_library` trigger has just cleared every claim on a track that joined the collection.
    // Only this import put it there.
    exec(
        conn,
        "INSERT INTO import_tracks (source_id, source_key, external_id, path_key, created, source_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (source_id, source_key) DO UPDATE SET external_id = excluded.external_id,
            path_key = excluded.path_key, created = max(created, excluded.created),
            source_json = excluded.source_json",
        params![
            source,
            track.source_key,
            given.external_id,
            track.key,
            track.enters_library,
            json
        ],
    )
    .map(drop)
}

fn update_track(conn: &Connection, track: &PlannedTrack, title: &str) -> Result<(), String> {
    let details = &track.details;
    let has = |field| track.changed.contains(&field);
    if has(Field::Title) {
        exec(
            conn,
            "UPDATE tracks SET title = ?2 WHERE path_key = ?1",
            params![track.key, title],
        )?;
    }
    if has(Field::Artist) {
        exec(
            conn,
            "UPDATE tracks SET artist = ?2 WHERE path_key = ?1",
            params![track.key, details.artist],
        )?;
    }
    write_extras(conn, track)?;
    let analysed = [
        Field::Artist,
        Field::Genre,
        Field::Tempo,
        Field::Key,
        Field::Cues,
    ];
    if !analysed.into_iter().any(has) {
        return Ok(());
    }
    let cache = cache_with(conn, &track.key)?;
    let new = analysis_of(details, track.fingerprint.unwrap_or_default());
    let mut cached = match cache.get_entry(&track.path) {
        Some(cached) => cached.clone(),
        None => CachedTrackAnalysis {
            path: track.path.clone(),
            fingerprint: new.fingerprint,
            analysis: crate::track_meta::TrackAnalysis {
                fingerprint: new.fingerprint,
                source: new.source,
                ..Default::default()
            },
        },
    };
    let stored = &mut cached.analysis;
    if has(Field::Artist) {
        stored.artist = new.artist;
    }
    if has(Field::Genre) {
        stored.genre = new.genre;
    }
    if has(Field::Tempo) {
        stored.bpm = new.bpm;
        stored.bpm_confidence = new.bpm_confidence;
        stored.beat_grid = new.beat_grid;
        stored.downbeat_offset = new.downbeat_offset;
        stored.grid_edited = false;
    }
    if has(Field::Key) {
        stored.key = new.key;
        stored.key_confidence = new.key_confidence;
    }
    if has(Field::Cues) {
        stored.hot_cues = new.hot_cues;
    }
    store_cached(conn, &track.key, Some(&cached))
}

/// The columns that only an exchange writes.
fn write_extras(conn: &Connection, track: &PlannedTrack) -> Result<(), String> {
    let details = &track.details;
    let all = track.insert;
    let has = |field| all || track.changed.contains(&field);
    if has(Field::Album) || has(Field::Comments) || has(Field::Rating) || has(Field::Color) {
        exec(
            conn,
            "UPDATE tracks SET album = ?2, comments = ?3, rating = ?4, track_color = ?5
             WHERE path_key = ?1",
            params![
                track.key,
                details.album,
                details.comments,
                details.rating,
                details.color
            ],
        )?;
    }
    if has(Field::Loops) {
        exec(
            conn,
            "UPDATE tracks SET saved_loops_json = ?2 WHERE path_key = ?1",
            params![track.key, SavedLoops::to_json(&details.loops)],
        )?;
    }
    Ok(())
}

fn write_tree(conn: &Connection, preview: &ImportPreview, source: i64) -> Result<(), String> {
    let exchange = &preview.exchange;
    let playlists = serde_json::to_string(&preview.tree.playlists)
        .map_err(|error| format!("Import: {error}"))?;
    exec(
        conn,
        "INSERT INTO imported_crates (scope, id, name, source, origin, playlists_json, sort_order)
         VALUES ('library', ?1, ?2, ?3, ?4, ?5, (SELECT COALESCE(MAX(sort_order), -1) + 1
                                                 FROM imported_crates WHERE scope = 'library'))
         ON CONFLICT (scope, id) DO UPDATE SET playlists_json = excluded.playlists_json,
            name = CASE WHEN ?6 THEN excluded.name ELSE name END,
            origin = CASE WHEN ?6 THEN excluded.origin ELSE origin END",
        params![
            preview.tree.id,
            exchange.name,
            enum_name(&exchange.format.import_source())?,
            exchange.source.path.to_string_lossy(),
            playlists,
            // Both have the letter of the drive.
            exchange.source.volume.is_some()
        ],
    )?;
    exec(
        conn,
        "DELETE FROM import_playlists WHERE source_id = ?1",
        [source],
    )?;
    for (playlist, tracks) in &preview.tree.owned {
        exec(
            conn,
            "INSERT INTO import_playlists (source_id, playlist_key) VALUES (?1, ?2)",
            params![source, playlist],
        )?;
        for track in tracks {
            exec(
                conn,
                "INSERT INTO import_playlist_tracks (source_id, playlist_key, path_key)
                 VALUES (?1, ?2, ?3)",
                params![source, playlist, track],
            )?;
        }
    }
    Ok(())
}
