//! Reviewable library repairs. These operations block on disk and belong on a worker.
//! Apply through the same open database used to create the preview, then reload app state.

mod merge;
mod paths;
#[cfg(test)]
mod tests;

pub use merge::{
    CueSlotMove, DuplicateGroup, DuplicateMergePreview, DuplicateScan, MergeConflict,
    apply_duplicate_merge, detect_duplicates, preview_duplicate_merge,
};
pub use paths::{
    RelinkCandidate, RelinkIssue, RelinkPreview, RelinkRow, RootRelocation, apply_relink,
    preview_prefix_relocation, preview_smart_relink,
};
pub(crate) use paths::{TrackPathMove, move_track_paths};

use crate::track_meta::{FileFingerprint, normalize_path_key};
use rusqlite::{Connection, params};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs::{File, Metadata};
use std::path::Path;

type Result<T> = std::result::Result<T, String>;

/// Tells whether the library is still the one a preview was made from.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Revision {
    db_path: Option<String>,
    data_version: i64,
    total_changes: u64,
}

impl Revision {
    pub(crate) fn read(conn: &Connection) -> Result<Self> {
        Ok(Self {
            db_path: conn.path().map(str::to_owned),
            data_version: conn
                .pragma_query_value(None, "data_version", |row| row.get(0))
                .map_err(sql_error)?,
            total_changes: conn.total_changes(),
        })
    }

    pub(crate) fn check(&self, conn: &Connection) -> Result<()> {
        if *self == Self::read(conn)? {
            Ok(())
        } else {
            Err("The library changed. Create a new preview before applying.".into())
        }
    }
}

fn sql_error(error: rusqlite::Error) -> String {
    format!("library repair: {error}")
}

fn file_metadata(path: &Path) -> Result<Metadata> {
    let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if metadata.is_file() && metadata.len() > 0 {
        Ok(metadata)
    } else {
        Err(format!("Expected a nonempty file at {}", path.display()))
    }
}

fn fingerprint_values(fingerprint: FileFingerprint) -> Result<(Option<i64>, i64)> {
    let mtime = fingerprint
        .modified_unix_ms
        .map(i64::try_from)
        .transpose()
        .map_err(|error| error.to_string())?;
    let size = i64::try_from(fingerprint.size).map_err(|error| error.to_string())?;
    Ok((mtime, size))
}

fn for_each_imported(
    conn: &Connection,
    mut visit: impl FnMut(&mut Map<String, Value>) -> Result<bool>,
) -> Result<()> {
    let stored = {
        let mut statement = conn
            .prepare("SELECT scope, id, playlists_json FROM imported_crates ORDER BY scope, id")
            .map_err(sql_error)?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(sql_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sql_error)?
    };
    for (scope, id, json) in stored {
        let mut playlists =
            serde_json::from_str(&json).map_err(|error| format!("Imported crate {id}: {error}"))?;
        if visit_playlists(&mut playlists, &mut visit)? {
            conn.execute(
                "UPDATE imported_crates SET playlists_json = ?3 WHERE scope = ?1 AND id = ?2",
                params![scope, id, playlists.to_string()],
            )
            .map_err(sql_error)?;
        }
    }
    Ok(())
}

fn visit_playlists(
    playlists: &mut Value,
    visit: &mut impl FnMut(&mut Map<String, Value>) -> Result<bool>,
) -> Result<bool> {
    let invalid = || "Invalid imported playlist data".to_owned();
    let mut changed = false;
    for playlist in playlists.as_array_mut().ok_or_else(invalid)? {
        let playlist = playlist.as_object_mut().ok_or_else(invalid)?;
        if let Some(tracks) = playlist.get_mut("tracks") {
            for track in tracks.as_array_mut().ok_or_else(invalid)? {
                changed |= visit(track.as_object_mut().ok_or_else(invalid)?)?;
            }
        }
        if let Some(children) = playlist.get_mut("children") {
            changed |= visit_playlists(children, visit)?;
        }
    }
    Ok(changed)
}

/// Without a fingerprint, only the path changes.
fn rewrite_imported(
    conn: &Connection,
    replacements: &BTreeMap<&str, (&str, Option<FileFingerprint>)>,
) -> Result<()> {
    if replacements.is_empty() {
        return Ok(());
    }
    for_each_imported(conn, |track| {
        let Some(path) = track.get("path").and_then(Value::as_str) else {
            return Ok(false);
        };
        let Some((new_path, fingerprint)) = replacements.get(normalize_path_key(path).as_str())
        else {
            return Ok(false);
        };
        track.insert("path".into(), Value::from(*new_path));
        let Some(fingerprint) = fingerprint else {
            return Ok(true);
        };
        track.insert("missing".into(), Value::from(false));
        if let Some(analysis) = track.get_mut("analysis").and_then(Value::as_object_mut) {
            analysis.insert("fingerprint".into(), serde_json::json!(fingerprint));
        }
        Ok(true)
    })
}

fn repoint_decks(conn: &Connection, old_key: &str, new_key: &str) -> Result<()> {
    for sql in [
        "UPDATE decks SET selected_key = ?2 WHERE selected_key = ?1",
        "UPDATE decks SET loaded_key = ?2 WHERE loaded_key = ?1",
    ] {
        conn.execute(sql, params![old_key, new_key])
            .map_err(sql_error)?;
    }
    Ok(())
}
