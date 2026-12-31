//! What happens in the library when the drive of a source comes back with another letter.
//!
//! The tracks of such a source are on the drive too. Without this, every one of them would be
//! imported a second time, and the first would be missing with everything the DJ did to it.

use super::model::LibraryExchange;
use super::plan::tree_id;
use super::volume::{KEY, below};
use crate::db::{exec, query_params};
use crate::relink::{TrackPathMove, move_track_paths};
use crate::track_meta::{ImportedPlaylist, path_cache_key};
use rusqlite::backup::Backup;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(super) struct Moves {
    source_id: i64,
    tree: String,
    /// The path keys of the drive, then and now.
    old: String,
    new: String,
    new_root: PathBuf,
    /// Tracks that move with everything the library knows about them.
    tracks: Vec<TrackPathMove>,
    /// Tracks that this source had, but that belong to another known drive or to other files as well.
    /// They stay where they are, and the source gets its own.
    left: Vec<String>,
}

fn failed(error: impl std::fmt::Display) -> String {
    format!("Import: {error}")
}

/// A path key with the start `old` replaced, or `None` when it is elsewhere.
fn moved_key(key: &str, old: &str, new: &str) -> Option<String> {
    Some(format!(
        "{}/{}",
        new.trim_end_matches('/'),
        below(key, old)?
    ))
}

/// The same for the path itself, which keeps its capital letters.
fn moved_path(path: &Path, old: &str, new: &Path) -> Option<PathBuf> {
    let key = path_cache_key(path);
    let count = below(&key, old)?.split('/').count();
    let text = path.to_str()?.replace('\\', "/");
    let mut names: Vec<&str> = text
        .rsplit('/')
        .filter(|name| !name.is_empty())
        .take(count)
        .collect();
    names.reverse();
    let mut moved = new.to_owned();
    moved.extend(names);
    Some(moved)
}

impl Moves {
    /// `None` when the drive is where it was. This checks whether files are there.
    pub(super) fn plan(
        conn: &Connection,
        exchange: &LibraryExchange,
        source_id: i64,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Self>, String> {
        let Some(volume) = &exchange.source.volume else {
            return Ok(None);
        };
        let was: String = conn
            .query_row(
                "SELECT source_path FROM import_sources WHERE id = ?1",
                [source_id],
                |row| row.get(0),
            )
            .map_err(failed)?;
        let Ok(inside) = exchange.source.path.strip_prefix(&volume.root) else {
            return Ok(None);
        };
        let Some(old_root) = Path::new(&was).ancestors().nth(inside.components().count()) else {
            return Ok(None);
        };
        let (old, new) = (path_cache_key(old_root), path_cache_key(&volume.root));
        if old == new {
            return Ok(None);
        }
        let mut moves = Self {
            source_id,
            tree: tree_id(exchange),
            old,
            new,
            new_root: volume.root.clone(),
            tracks: Vec::new(),
            left: Vec::new(),
        };
        let rows = query_params(
            conn,
            "SELECT DISTINCT t.path_key, t.path,
                EXISTS (SELECT 1 FROM import_tracks o JOIN import_sources s ON s.id = o.source_id
                        WHERE o.path_key = t.path_key AND o.source_id != ?1
                            AND substr(s.source_path_key, 1, length(?2)) = ?2)
             FROM import_tracks i JOIN tracks t USING (path_key) WHERE i.source_id = ?1",
            params![source_id, KEY],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            },
        )?;
        // Sources without a drive of their own, such as another program on the same drive, find the
        // track again at its new place, as after RELINK.
        let no_access = |error: &std::io::Error| error.kind() == ErrorKind::PermissionDenied;
        // Nothing, an empty card reader or a lost network drive can have the old letter now.
        let letter_free = std::fs::read_dir(old_root).is_err_and(|error| !no_access(&error));
        let mut taken = BTreeSet::new();
        for (key, path, shared) in rows {
            if cancelled() {
                return Err("Import cancelled".into());
            }
            let old_path = PathBuf::from(path);
            let Some(to) = moved_path(&old_path, &moves.old, &moves.new_root) else {
                // RELINK put it somewhere else.
                continue;
            };
            let to_key = path_cache_key(&to);
            let occupied: bool = conn
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM tracks WHERE path_key = ?1)",
                    [&to_key],
                    |row| row.get(0),
                )
                .map_err(failed)?;
            // Another drive can have the old letter now, with a file of the same name.
            let gone = letter_free
                || std::fs::symlink_metadata(&old_path).is_err_and(|error| !no_access(&error));
            if shared || occupied || !gone || !taken.insert(to_key) {
                moves.left.push(key);
                continue;
            }
            moves.tracks.push(TrackPathMove {
                old: old_path,
                old_key: key,
                new: to,
            });
        }
        Ok(Some(moves))
    }

    /// The library after the move, in memory.
    pub(super) fn try_on_copy(&self, conn: &Connection) -> Result<Connection, String> {
        let mut copy = Connection::open_in_memory().map_err(failed)?;
        Backup::new(conn, &mut copy)
            .and_then(|backup| backup.run_to_completion(1024, std::time::Duration::ZERO, None))
            .map_err(failed)?;
        copy.execute_batch("PRAGMA foreign_keys = ON; BEGIN")
            .map_err(failed)?;
        self.apply(&copy)?;
        copy.execute_batch("COMMIT").map_err(failed)?;
        Ok(copy)
    }

    /// Runs inside a transaction.
    pub(super) fn apply(&self, conn: &Connection) -> Result<(), String> {
        move_track_paths(conn, &self.tracks)?;
        for key in &self.left {
            exec(
                conn,
                "DELETE FROM import_tracks WHERE source_id = ?1 AND path_key = ?2",
                params![self.source_id, key],
            )?;
        }
        self.rename(
            conn,
            "SELECT source_key FROM import_tracks WHERE source_id = ?1",
            "UPDATE OR REPLACE import_tracks SET source_key = ?3
             WHERE source_id = ?1 AND source_key = ?2",
        )?;
        self.rename(
            conn,
            "SELECT DISTINCT path_key FROM import_playlist_tracks WHERE source_id = ?1",
            "UPDATE OR REPLACE import_playlist_tracks SET path_key = ?3
             WHERE source_id = ?1 AND path_key = ?2",
        )?;
        self.rewrite_tree(conn)
    }

    fn rename(&self, conn: &Connection, keys: &str, update: &str) -> Result<(), String> {
        for key in query_params(conn, keys, [self.source_id], |row| row.get::<_, String>(0))? {
            if let Some(moved) = moved_key(&key, &self.old, &self.new) {
                exec(conn, update, params![self.source_id, key, moved])?;
            }
        }
        Ok(())
    }

    /// The playlists of this source, also for tracks that the library does not have.
    fn rewrite_tree(&self, conn: &Connection) -> Result<(), String> {
        let stored: Option<String> = conn
            .query_row(
                "SELECT playlists_json FROM imported_crates WHERE scope = 'library' AND id = ?1",
                [&self.tree],
                |row| row.get(0),
            )
            .optional()
            .map_err(failed)?;
        let Some(stored) = stored else {
            return Ok(());
        };
        let mut playlists: Vec<ImportedPlaylist> = serde_json::from_str(&stored).map_err(failed)?;
        self.rewrite(&mut playlists);
        let json = serde_json::to_string(&playlists).map_err(failed)?;
        exec(
            conn,
            "UPDATE imported_crates SET playlists_json = ?2 WHERE scope = 'library' AND id = ?1",
            params![self.tree, json],
        )
        .map(drop)
    }

    fn rewrite(&self, playlists: &mut [ImportedPlaylist]) {
        for playlist in playlists {
            for track in &mut playlist.tracks {
                if let Some(moved) = moved_path(&track.path, &self.old, &self.new_root) {
                    track.path = moved;
                }
            }
            self.rewrite(&mut playlist.children);
        }
    }
}
