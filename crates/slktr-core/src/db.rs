//! SQLite persistence for the Unified Library (`library.db`, WAL mode).
//!
//! The in-memory [`LibraryState`], deck [`CrateList`]s and [`TrackAnalysisCache`] stay the source
//! of truth for the running app. This module loads them once and then writes only what changed:
//! either through the targeted methods below (CLI / MCP callers) or through [`LibraryDb::sync`],
//! which compares two snapshots and touches only the differing rows. Rows another process changed
//! are therefore left alone unless this process changed the same rows.
//!
//! Every method blocks on disk. Never call them from the audio render thread.

use crate::crate_list::{
    CrateEntry, CrateList, DURATION_TOLERANCE, MediaKind, VirtualCrate, duration_changed,
};
use crate::importers::TrackMove;
use crate::library::{CustomCrate, LibraryState};
use crate::smart_crate::{MatchMode, SmartCrate, SmartCrateRule};
use crate::track_meta::{
    AnalysisSource, BeatGrid, BpmMultiplier, CachedTrackAnalysis, FileFingerprint, HotCue,
    ImportSource, MusicalKey, TrackAnalysis, TrackAnalysisCache, path_cache_key,
};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `PRAGMA user_version` written by this build. Newer files are rejected untouched.
pub const SCHEMA_VERSION: i64 = 3;

const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);

/// `tracks` holds every referenced path. `in_library = 1` marks the collection itself; other rows
/// exist only because a crate, deck or cached analysis (e.g. of an imported track) needs them.
/// Collection order is `rowid` order. `bpm` is the measured tempo and `musical_key` is Camelot
/// notation. `analysis_json` is NULL when no analysis is cached; it never repeats a value that has
/// its own column. Only [`LibraryDb::record_plays`] writes `last_played_at` and `play_count`.
/// Upserts must leave them and `album` alone.
///
/// `scope` is `library`, `excluded`, `deck_a` or `deck_b`; imported crates never use `excluded`.
const SCHEMA_V1: &str = "
CREATE TABLE tracks (
    path_key       TEXT PRIMARY KEY NOT NULL,
    path           TEXT NOT NULL,
    in_library     INTEGER NOT NULL DEFAULT 0,
    title          TEXT NOT NULL,
    artist         TEXT,
    album          TEXT,
    format         TEXT NOT NULL DEFAULT '',
    media_kind     TEXT NOT NULL DEFAULT 'audio',
    duration_secs  REAL,
    bpm            REAL,
    musical_key    TEXT,
    genre          TEXT,
    riddim         TEXT,
    art_hash       TEXT,
    file_mtime     INTEGER,
    file_size      INTEGER,
    added_at       INTEGER NOT NULL DEFAULT (unixepoch()),
    last_played_at INTEGER,
    play_count     INTEGER NOT NULL DEFAULT 0,
    analysis_json  TEXT
) STRICT;
CREATE INDEX tracks_bpm ON tracks(bpm);
CREATE INDEX tracks_musical_key ON tracks(musical_key);
CREATE INDEX tracks_genre ON tracks(genre);
CREATE INDEX tracks_riddim ON tracks(riddim);

CREATE TABLE track_tags (
    path_key TEXT NOT NULL REFERENCES tracks(path_key) ON DELETE CASCADE,
    tag      TEXT NOT NULL,
    position INTEGER NOT NULL,
    PRIMARY KEY (path_key, tag)
) STRICT, WITHOUT ROWID;
CREATE INDEX track_tags_tag ON track_tags(tag);

CREATE TABLE crates (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    sort_order INTEGER NOT NULL
) STRICT;
CREATE TABLE crate_tracks (
    crate_id INTEGER NOT NULL REFERENCES crates(id) ON DELETE CASCADE,
    path_key TEXT NOT NULL REFERENCES tracks(path_key) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (crate_id, path_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX crate_tracks_path_key ON crate_tracks(path_key);

CREATE TABLE prepare_tracks (
    path_key TEXT PRIMARY KEY NOT NULL REFERENCES tracks(path_key) ON DELETE CASCADE,
    position INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE smart_crates (
    id         TEXT PRIMARY KEY NOT NULL,
    name       TEXT NOT NULL,
    match_mode TEXT NOT NULL,
    rules_json TEXT NOT NULL,
    sort_order INTEGER NOT NULL
) STRICT;

CREATE TABLE library_roots (
    scope      TEXT NOT NULL,
    path_key   TEXT NOT NULL,
    path       TEXT NOT NULL,
    sort_order INTEGER NOT NULL,
    PRIMARY KEY (scope, path_key)
) STRICT, WITHOUT ROWID;

CREATE TABLE imported_crates (
    scope          TEXT NOT NULL,
    id             TEXT NOT NULL,
    name           TEXT NOT NULL,
    source         TEXT NOT NULL,
    origin         TEXT,
    playlists_json TEXT NOT NULL,
    sort_order     INTEGER NOT NULL,
    PRIMARY KEY (scope, id)
) STRICT;

CREATE TABLE decks (
    deck         INTEGER PRIMARY KEY CHECK (deck IN (0, 1)),
    selected_key TEXT,
    loaded_key   TEXT,
    auto_next    INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE deck_tracks (
    deck     INTEGER NOT NULL,
    path_key TEXT NOT NULL REFERENCES tracks(path_key) ON DELETE CASCADE,
    PRIMARY KEY (deck, path_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX deck_tracks_path_key ON deck_tracks(path_key);
";

/// Used for both fresh creation and migration so column types and constraints stay in sync.
/// Track colors are packed RGB integers. Source timestamps are Unix milliseconds, and importers
/// supply `path_cache_key(source_path)` alongside the original source path.
const SCHEMA_V2_ADDITIONS: &str = "
ALTER TABLE tracks ADD COLUMN saved_loops_json TEXT;
ALTER TABLE tracks ADD COLUMN rating INTEGER CHECK (rating BETWEEN 0 AND 5);
ALTER TABLE tracks ADD COLUMN track_color INTEGER;
ALTER TABLE tracks ADD COLUMN comments TEXT;
ALTER TABLE tracks ADD COLUMN deep_audit_version INTEGER;
ALTER TABLE tracks ADD COLUMN deep_audit_json TEXT;

CREATE TABLE import_sources (
    id                    INTEGER PRIMARY KEY,
    format                TEXT NOT NULL,
    source_path           TEXT NOT NULL,
    source_path_key       TEXT NOT NULL,
    last_mtime            INTEGER,
    last_size             INTEGER CHECK (last_size >= 0),
    last_sync_at          INTEGER,
    mode                  TEXT NOT NULL,
    vendor_identity       TEXT,
    vendor_schema_version TEXT,
    UNIQUE (format, source_path_key)
) STRICT;
";

/// Which source brought in each track and playlist membership, so that a Mirror import removes
/// only what that source owns.
///
/// `import_tracks` maps a source's own track (`source_key`, the path key of its location) to the
/// library row it became. `created = 1` means that this import added the track to the collection.
/// Anything else that takes it out or puts it back makes it the user's, which the trigger records.
/// `source_json` is the track as the source last gave it: the base for telling user edits from
/// source edits, and the only home of data that SLKTR has no place for.
///
/// `playlist_key` names a playlist by its path inside the source. Its members refer to the tree in
/// `imported_crates`, not to `tracks`, because that tree also outlives a removed track.
const SCHEMA_V3_ADDITIONS: &str = "
CREATE TABLE import_tracks (
    source_id   INTEGER NOT NULL REFERENCES import_sources(id) ON DELETE CASCADE,
    source_key  TEXT NOT NULL,
    external_id TEXT,
    path_key    TEXT NOT NULL REFERENCES tracks(path_key) ON DELETE CASCADE ON UPDATE CASCADE,
    created     INTEGER NOT NULL DEFAULT 0 CHECK (created IN (0, 1)),
    source_json TEXT NOT NULL,
    PRIMARY KEY (source_id, source_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX import_tracks_path_key ON import_tracks(path_key);

CREATE TABLE import_playlists (
    source_id    INTEGER NOT NULL REFERENCES import_sources(id) ON DELETE CASCADE,
    playlist_key TEXT NOT NULL,
    PRIMARY KEY (source_id, playlist_key)
) STRICT, WITHOUT ROWID;
CREATE TABLE import_playlist_tracks (
    source_id    INTEGER NOT NULL,
    playlist_key TEXT NOT NULL,
    path_key     TEXT NOT NULL,
    PRIMARY KEY (source_id, playlist_key, path_key),
    FOREIGN KEY (source_id, playlist_key)
        REFERENCES import_playlists(source_id, playlist_key) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX import_playlist_tracks_path_key ON import_playlist_tracks(path_key);

CREATE TRIGGER import_tracks_release AFTER UPDATE OF in_library ON tracks
WHEN OLD.in_library != NEW.in_library
BEGIN
    UPDATE import_tracks SET created = 0 WHERE path_key = NEW.path_key;
END;
";

/// The statements that take a library from version `n` to `n + 1`, for `n` from 0.
const SCHEMA_STEPS: [&str; SCHEMA_VERSION as usize] =
    [SCHEMA_V1, SCHEMA_V2_ADDITIONS, SCHEMA_V3_ADDITIONS];

/// Everything that survives a restart. Runtime-only fields inside are ignored when writing and
/// start fresh after a load.
#[derive(Clone, Debug, Default)]
pub struct LibrarySnapshot {
    pub library: LibraryState,
    pub decks: [CrateList; 2],
    pub analysis: TrackAnalysisCache,
}

/// The user-editable classification of one track.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrackTags {
    pub genre: Option<String>,
    pub riddim: Option<String>,
    pub tags: Vec<String>,
}

pub struct LibraryDb {
    pub(crate) conn: Connection,
}

pub(crate) type R<T> = Result<T, String>;

trait Ctx<T> {
    fn ctx(self, what: &str) -> R<T>;
}

impl<T, E: Display> Ctx<T> for Result<T, E> {
    fn ctx(self, what: &str) -> R<T> {
        self.map_err(|error| format!("library.db: {what}: {error}"))
    }
}

impl LibraryDb {
    /// `library.db` in the user's config directory.
    pub fn default_path() -> PathBuf {
        crate::preset::config_dir().join("library.db")
    }

    /// Opens or creates a database file, creating its parent directory when needed.
    /// Before converting an older library, saves a verified standalone copy in a sibling
    /// `<filename>.pre-v2[-N]/library.db` (from v1) or `<filename>.pre-v3[-N]/library.db` (from v2).
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).ctx(&format!("create {}", parent.display()))?;
        }
        let conn = Connection::open(path).ctx(&format!("open {}", path.display()))?;
        Self::init(conn, Some(path))
    }

    /// Whether another connection has this database open, in this program or another one.
    pub fn is_open_elsewhere(path: &Path) -> Result<bool, String> {
        let conn = Connection::open(path).ctx(&format!("open {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_millis(250))
            .ctx("busy_timeout")?;
        check_version(user_version(&conn)?)?;
        // SQLite only leaves WAL mode for the last connection.
        let left = conn.query_row("PRAGMA journal_mode = DELETE", [], |row| {
            row.get::<_, String>(0)
        });
        match left {
            Ok(mode) if mode.eq_ignore_ascii_case("delete") => enable_wal(&conn).map(|_| false),
            Ok(_) => Ok(true),
            Err(rusqlite::Error::SqliteFailure(error, _))
                if matches!(
                    error.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) =>
            {
                Ok(true)
            }
            Err(error) => Err(format!("library.db: check for other users: {error}")),
        }
    }

    /// Private database that disappears on drop. Used by tests and headless runs.
    pub fn open_in_memory() -> Result<Self, String> {
        Self::init(Connection::open_in_memory().ctx("open in-memory")?, None)
    }

    fn init(mut conn: Connection, path: Option<&Path>) -> R<Self> {
        // Order matters: wait for other writers first, and reject newer files before the first
        // write (even the journal mode switch) so an old build never touches a newer database.
        conn.busy_timeout(BUSY_TIMEOUT).ctx("busy_timeout")?;
        let version = user_version(&conn)?;
        check_version(version)?;
        let mode = enable_wal(&conn)?;
        if path.is_some() && !mode.eq_ignore_ascii_case("wal") {
            return Err(format!(
                "library.db: WAL unavailable (journal_mode is {mode})"
            ));
        }
        conn.pragma_update(None, "foreign_keys", "ON")
            .ctx("foreign_keys")?;
        conn.set_prepared_statement_cache_capacity(64);
        if version < SCHEMA_VERSION {
            conn.pragma_update(None, "synchronous", "FULL")
                .ctx("schema synchronous")?;
            upgrade_schema(&mut conn, path)?;
        }
        conn.pragma_update(None, "synchronous", "NORMAL")
            .ctx("synchronous")?;
        Ok(Self { conn })
    }

    /// Reads the whole library in one consistent read transaction.
    pub fn load(&self) -> Result<LibrarySnapshot, String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .ctx("begin read transaction")?;

        let mut members: [HashSet<String>; 2] = Default::default();
        for (deck, key) in query(&tx, "SELECT deck, path_key FROM deck_tracks", |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })? {
            if let Some(set) = usize::try_from(deck).ok().and_then(|d| members.get_mut(d)) {
                set.insert(key);
            }
        }
        let mut tags: HashMap<String, Vec<String>> = HashMap::new();
        for (key, tag) in query(
            &tx,
            "SELECT path_key, tag FROM track_tags ORDER BY path_key, position",
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )? {
            tags.entry(key).or_default().push(tag);
        }

        let mut library = LibraryState::new();
        let mut deck_entries: [Vec<CrateEntry>; 2] = Default::default();
        let mut analysis = TrackAnalysisCache::new();
        let tracks = query(
            &tx,
            "SELECT path_key, path, in_library, title, artist, format, media_kind, duration_secs,
                    art_hash, bpm, musical_key, genre, riddim, file_mtime, file_size, analysis_json
             FROM tracks ORDER BY rowid",
            |r| {
                Ok(RawTrack {
                    key: r.get(0)?,
                    path: r.get(1)?,
                    in_library: r.get::<_, i64>(2)? != 0,
                    title: r.get(3)?,
                    artist: r.get(4)?,
                    format: r.get(5)?,
                    kind: r.get(6)?,
                    duration: r.get(7)?,
                    art: r.get(8)?,
                    analysis: raw_analysis(r, 9)?,
                })
            },
        )?;
        for track in tracks {
            let path = PathBuf::from(&track.path);
            if let Some(raw) = track.analysis {
                let tags = tags.remove(&track.key).unwrap_or_default();
                let cached = build_cached(path.clone(), raw, tags);
                analysis.insert(cached.path, cached.fingerprint, cached.analysis);
            }
            let entry = CrateEntry {
                path,
                title: track.title,
                artist: track.artist,
                format: track.format,
                duration: track.duration,
                media_kind: enum_parse(&track.kind).unwrap_or_default(),
                thumb_hash: track.art,
            };
            for (deck, set) in members.iter().enumerate() {
                if set.contains(&track.key) {
                    deck_entries[deck].push(entry.clone());
                }
            }
            if track.in_library {
                library.entries.push(entry);
            }
        }

        let mut crate_ids = HashMap::new();
        for (id, name) in query(
            &tx,
            "SELECT id, name FROM crates ORDER BY sort_order, id",
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )? {
            crate_ids.insert(id, library.custom_crates.len());
            library.custom_crates.push(CustomCrate {
                name,
                tracks: Vec::new(),
            });
        }
        for (id, path) in query(
            &tx,
            "SELECT ct.crate_id, t.path FROM crate_tracks ct JOIN tracks t USING (path_key)
             ORDER BY ct.crate_id, ct.position",
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )? {
            if let Some(&index) = crate_ids.get(&id) {
                library.custom_crates[index]
                    .tracks
                    .push(PathBuf::from(path));
            }
        }
        library.prepare = query(
            &tx,
            "SELECT t.path FROM prepare_tracks p JOIN tracks t USING (path_key) ORDER BY p.position",
            |r| r.get::<_, String>(0),
        )?
        .into_iter()
        .map(PathBuf::from)
        .collect();
        for (id, name, mode, rules) in query(
            &tx,
            "SELECT id, name, match_mode, rules_json FROM smart_crates ORDER BY sort_order, id",
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )? {
            let rules = serde_json::from_str(&rules)
                .ctx(&format!("smart crate {id:?} rules_json is corrupt"))?;
            library.smart_crates.push(SmartCrate {
                id,
                name,
                match_mode: enum_parse::<MatchMode>(&mode).unwrap_or_default(),
                rules,
            });
        }

        let mut folders: [Vec<PathBuf>; 2] = Default::default();
        for (scope, path) in query(
            &tx,
            "SELECT scope, path FROM library_roots ORDER BY scope, sort_order",
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )? {
            let path = PathBuf::from(path);
            match scope.as_str() {
                "library" => library.folders.push(path),
                "excluded" => library.excluded_folders.push(path),
                "deck_a" => folders[0].push(path),
                "deck_b" => folders[1].push(path),
                _ => {}
            }
        }
        let mut virtual_crates: [Vec<VirtualCrate>; 2] = Default::default();
        for (scope, id, name, source, origin, playlists) in query(
            &tx,
            "SELECT scope, id, name, source, origin, playlists_json FROM imported_crates
             ORDER BY sort_order, rowid",
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                ))
            },
        )? {
            let playlists = serde_json::from_str(&playlists)
                .ctx(&format!("imported crate {id:?} playlists_json is corrupt"))?;
            let imported = VirtualCrate {
                id,
                name,
                source: enum_parse::<ImportSource>(&source).unwrap_or_default(),
                origin: origin.map(PathBuf::from),
                playlists,
            };
            match scope.as_str() {
                "library" => library.virtual_crates.push(imported),
                "deck_a" => virtual_crates[0].push(imported),
                "deck_b" => virtual_crates[1].push(imported),
                _ => {}
            }
        }

        let mut deck_rows: [(Option<String>, Option<String>, bool); 2] = Default::default();
        for (deck, selected, loaded, auto_next) in query(
            &tx,
            "SELECT deck, selected_key, loaded_key, auto_next FROM decks",
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, i64>(3)? != 0,
                ))
            },
        )? {
            if let Some(slot) = usize::try_from(deck)
                .ok()
                .and_then(|d| deck_rows.get_mut(d))
            {
                *slot = (selected, loaded, auto_next);
            }
        }
        let mut decks: [CrateList; 2] = Default::default();
        for (index, deck) in decks.iter_mut().enumerate() {
            let (selected, loaded, auto_next) = std::mem::take(&mut deck_rows[index]);
            let mut list = CrateList::from_parts_with_virtual_crates(
                std::mem::take(&mut deck_entries[index]),
                std::mem::take(&mut folders[index]),
                0,
                None,
                auto_next,
                std::mem::take(&mut virtual_crates[index]),
            );
            // Indices are only meaningful after from_parts sorted and filtered the entries.
            let find = |key: &Option<String>| {
                let key = key.as_deref()?;
                list.entries
                    .iter()
                    .position(|entry| path_cache_key(&entry.path) == key)
            };
            let (selected, loaded) = (find(&selected), find(&loaded));
            list.selected = selected.unwrap_or(0);
            list.loaded = loaded;
            list.sync_selection();
            *deck = list;
        }

        drop(tx);
        Ok(LibrarySnapshot {
            library,
            decks,
            analysis,
        })
    }

    /// Writes the difference between `previous` (what this process last loaded or saved) and
    /// `next` in one transaction. On error nothing is written, so retrying with the same
    /// `previous` is safe. Returns the number of changed rows; identical snapshots return 0.
    pub fn sync(
        &mut self,
        previous: &LibrarySnapshot,
        next: &LibrarySnapshot,
    ) -> Result<usize, String> {
        let (p, n) = (Flat::new(previous), Flat::new(next));
        if p == n {
            return Ok(0);
        }
        self.write(|tx| {
            Ok(sync_tracks(tx, &p, &n)?
                + sync_crates(tx, &p, &n)?
                + sync_prepare(tx, &p, &n)?
                + sync_roots(tx, &p, &n)?
                + sync_smart(tx, &p, &n)?
                + sync_imported(tx, &p, &n)?
                + sync_decks(tx, &p, &n)?)
        })
    }

    fn write<T>(&mut self, body: impl FnOnce(&Connection) -> R<T>) -> R<T> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .ctx("begin write transaction")?;
        let out = body(&tx)?;
        tx.commit().ctx("commit")?;
        Ok(out)
    }

    // ── Tracks ────────────────────────────────────────────────────────────────────────────

    /// Adds one track to the collection or refreshes its entry columns. A missing artist, duration
    /// or art hash keeps the stored value, so re-importing a bare file scan loses nothing.
    /// Analysis, tags and play history are untouched.
    pub fn upsert_track(&mut self, entry: &CrateEntry) -> Result<(), String> {
        self.write(|tx| put_entry(tx, entry).map(drop))
    }

    /// Single-transaction bulk [`Self::upsert_track`]. Returns how many tracks are new to the
    /// collection.
    pub fn import_tracks(&mut self, entries: &[CrateEntry]) -> Result<usize, String> {
        self.write(|tx| {
            let mut added = 0;
            for entry in entries {
                added += usize::from(put_entry(tx, entry)?);
            }
            Ok(added)
        })
    }

    /// Imports a folder scan in one transaction: adds `roots` to the scanned folders, lifts
    /// exclusions covering them, and imports `entries` like [`Self::import_tracks`]. Existing
    /// roots keep their place. Returns how many tracks are new to the collection.
    pub fn import_scan(
        &mut self,
        roots: &[PathBuf],
        entries: &[CrateEntry],
    ) -> Result<usize, String> {
        self.write(|tx| {
            let excluded = query(
                tx,
                "SELECT path_key, path FROM library_roots WHERE scope = 'excluded'",
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )?;
            for (key, path) in excluded {
                if roots.iter().any(|root| root.starts_with(&path)) {
                    exec(
                        tx,
                        "DELETE FROM library_roots WHERE scope = 'excluded' AND path_key = ?1",
                        [key],
                    )?;
                }
            }
            for (key, path) in dedupe(roots) {
                exec(
                    tx,
                    "INSERT INTO library_roots (scope, path_key, path, sort_order)
                     VALUES ('library', ?1, ?2, (SELECT COALESCE(MAX(sort_order), -1) + 1
                                                 FROM library_roots WHERE scope = 'library'))
                     ON CONFLICT (scope, path_key) DO NOTHING",
                    params![key, lossy(path)],
                )?;
            }
            let mut added = 0;
            for entry in entries {
                added += usize::from(put_entry(tx, entry)?);
            }
            Ok(added)
        })
    }

    /// Deletes the track everywhere: tags, crates, PREPARE and decks cascade.
    pub fn remove_track(&mut self, path: &Path) -> Result<bool, String> {
        let Some(key) = key_of(path) else {
            return Ok(false);
        };
        self.write(|tx| Ok(exec(tx, "DELETE FROM tracks WHERE path_key = ?1", [key])? > 0))
    }

    /// Moves local track rows to new paths in one transaction. The old row is updated in place,
    /// so `added_at`, `play_count`, `last_played_at`, analysis and rowid order survive. Tags,
    /// crates, PREPARE and decks follow the path. Moves whose old row is gone are skipped.
    /// A destination with metadata that would be lost requires an explicit merge.
    /// Returns how many moves were applied. On error nothing is written.
    pub fn move_tracks(&mut self, moves: &[TrackMove]) -> Result<usize, String> {
        self.write(|tx| {
            tx.execute_batch("PRAGMA defer_foreign_keys = ON")
                .ctx("defer foreign keys")?;
            let mut moved = 0;
            for track_move in moves {
                let (Some(old_key), Some(new_key)) =
                    (key_of(&track_move.old), key_of(&track_move.new))
                else {
                    continue;
                };
                let exists: Option<i64> = tx
                    .prepare_cached("SELECT 1 FROM tracks WHERE path_key = ?1")
                    .and_then(|mut s| s.query_row([old_key.as_str()], |row| row.get(0)).optional())
                    .ctx("read track")?;
                if exists.is_none() {
                    continue;
                }
                let mtime = track_move.fingerprint.modified_unix_ms.map(|ms| ms as i64);
                let size = track_move.fingerprint.size as i64;
                if old_key == new_key {
                    exec(
                        tx,
                        "UPDATE tracks SET path = ?2, file_mtime = ?3, file_size = ?4
                         WHERE path_key = ?1",
                        params![old_key, lossy(&track_move.new), mtime, size],
                    )?;
                    moved += 1;
                    continue;
                }
                let new_row = relink_destination(tx, &new_key)?;
                let mut keep_crates: Vec<(i64, i64)> = Vec::new();
                let mut keep_prepare: Option<i64> = None;
                let mut keep_decks: Vec<i64> = Vec::new();
                if let Some((has_metadata, blob)) = new_row {
                    if has_metadata
                        || blob.as_deref().is_some_and(|json| {
                            serde_json::from_str::<Blob>(json).map_or(true, |analysis| {
                                !analysis.hot_cues.is_empty()
                                    || analysis.bpm_multiplier != BpmMultiplier::Normal
                                    || analysis.beat_grid.is_some()
                                    || analysis.downbeat_offset != 0.0
                            })
                        })
                    {
                        return Err(format!(
                            "library.db: destination {} has metadata; explicit merge required",
                            track_move.new.display()
                        ));
                    }
                    keep_crates = query_params(
                        tx,
                        "SELECT ct.crate_id, ct.position FROM crate_tracks ct
                         WHERE ct.path_key = ?1
                           AND NOT EXISTS (SELECT 1 FROM crate_tracks o
                                           WHERE o.crate_id = ct.crate_id AND o.path_key = ?2)",
                        params![new_key.as_str(), old_key.as_str()],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )?;
                    keep_prepare = tx
                        .prepare_cached(
                            "SELECT p.position FROM prepare_tracks p
                             WHERE p.path_key = ?1
                               AND NOT EXISTS (SELECT 1 FROM prepare_tracks o
                                               WHERE o.path_key = ?2)",
                        )
                        .and_then(|mut s| {
                            s.query_row(params![new_key.as_str(), old_key.as_str()], |row| {
                                row.get(0)
                            })
                            .optional()
                        })
                        .ctx("read prepare")?;
                    keep_decks = query_params(
                        tx,
                        "SELECT d.deck FROM deck_tracks d
                         WHERE d.path_key = ?1
                           AND NOT EXISTS (SELECT 1 FROM deck_tracks o
                                           WHERE o.deck = d.deck AND o.path_key = ?2)",
                        params![new_key.as_str(), old_key.as_str()],
                        |row| row.get(0),
                    )?;
                    // Sources that list the file under its new path keep their claim on it. Two
                    // entries became one, so no single source may remove it later.
                    exec(
                        tx,
                        "UPDATE import_tracks SET created = 0, path_key = ?1
                         WHERE path_key IN (?1, ?2)",
                        params![old_key.as_str(), new_key.as_str()],
                    )?;
                    // The old row takes the new path; drop the duplicate row and its child rows
                    // first so the key updates below cannot collide.
                    exec(tx, "DELETE FROM tracks WHERE path_key = ?1", [&new_key])?;
                }
                for sql in [
                    "UPDATE track_tags SET path_key = ?2 WHERE path_key = ?1",
                    "UPDATE crate_tracks SET path_key = ?2 WHERE path_key = ?1",
                    "UPDATE prepare_tracks SET path_key = ?2 WHERE path_key = ?1",
                    "UPDATE deck_tracks SET path_key = ?2 WHERE path_key = ?1",
                ] {
                    exec(tx, sql, params![old_key.as_str(), new_key.as_str()])?;
                }
                repoint_import_members(tx, &old_key, &new_key)?;
                exec(
                    tx,
                    "UPDATE decks SET selected_key = ?2 WHERE selected_key = ?1",
                    params![old_key.as_str(), new_key.as_str()],
                )?;
                exec(
                    tx,
                    "UPDATE decks SET loaded_key = ?2 WHERE loaded_key = ?1",
                    params![old_key.as_str(), new_key.as_str()],
                )?;
                exec(
                    tx,
                    "UPDATE tracks SET path_key = ?2, path = ?3, file_mtime = ?4, file_size = ?5
                     WHERE path_key = ?1",
                    params![
                        old_key,
                        new_key.as_str(),
                        lossy(&track_move.new),
                        mtime,
                        size
                    ],
                )?;
                for (crate_id, position) in keep_crates {
                    exec(
                        tx,
                        "INSERT OR IGNORE INTO crate_tracks (crate_id, path_key, position)
                         VALUES (?1, ?2, ?3)",
                        params![crate_id, new_key.as_str(), position],
                    )?;
                }
                if let Some(position) = keep_prepare {
                    exec(
                        tx,
                        "INSERT OR REPLACE INTO prepare_tracks (path_key, position)
                         VALUES (?1, ?2)",
                        params![new_key.as_str(), position],
                    )?;
                }
                for deck in keep_decks {
                    exec(
                        tx,
                        "INSERT OR IGNORE INTO deck_tracks (deck, path_key) VALUES (?1, ?2)",
                        params![deck, new_key.as_str()],
                    )?;
                }
                moved += 1;
            }
            Ok(moved)
        })
    }

    /// Stores the length of an existing row and changes nothing else. Returns whether it changed.
    pub fn set_duration(&mut self, path: &Path, seconds: f64) -> Result<bool, String> {
        let Some(key) = key_of(path) else {
            return Ok(false);
        };
        if !duration_changed(None, seconds) {
            return Ok(false);
        }
        self.write(|tx| {
            let changed = exec(
                tx,
                "UPDATE tracks SET duration_secs = ?2 WHERE path_key = ?1
                    AND (duration_secs IS NULL OR abs(duration_secs - ?2) >= ?3)",
                params![key, seconds, DURATION_TOLERANCE],
            )?;
            Ok(changed > 0)
        })
    }

    /// Adds one play to each track, by `path_cache_key`. `at` is in Unix seconds. A track without a
    /// row was removed in the meantime and stays out.
    pub fn record_plays(&mut self, plays: &[(String, i64)]) -> Result<usize, String> {
        self.write(|tx| {
            let mut changed = 0;
            for (key, at) in plays {
                changed += exec(
                    tx,
                    "UPDATE tracks SET play_count = play_count + 1,
                        last_played_at = max(coalesce(last_played_at, ?2), ?2)
                     WHERE path_key = ?1",
                    params![key, at],
                )?;
            }
            Ok(changed)
        })
    }

    /// Stores a new analysis with the semantics of [`TrackAnalysisCache::merge_analysis`]:
    /// existing user-authored riddim, tags and saved cue slots always win.
    pub fn merge_analysis(
        &mut self,
        path: &Path,
        fingerprint: FileFingerprint,
        analysis: &TrackAnalysis,
    ) -> Result<(), String> {
        let key = key_of(path).ok_or("library.db: merge_analysis needs a path")?;
        self.write(|tx| {
            let mut cache = cache_with(tx, &key)?;
            let mut incoming = analysis.clone();
            if let Some(existing) = cache.get(path).filter(|entry| !entry.hot_cues.is_empty()) {
                let mut cues = existing.hot_cues.clone();
                for cue in incoming.hot_cues {
                    if !cues.iter().any(|saved| saved.index == cue.index) {
                        cues.push(cue);
                    }
                }
                incoming.hot_cues = cues;
            }
            cache.merge_analysis(path.to_path_buf(), fingerprint, incoming);
            store_cached(tx, &key, cache.get_entry(path))
        })
    }

    /// See [`TrackAnalysisCache::replace_fingerprint`].
    pub fn replace_fingerprint(
        &mut self,
        path: &Path,
        before: FileFingerprint,
        after: FileFingerprint,
    ) -> Result<bool, String> {
        let key = key_of(path).ok_or("library.db: replace_fingerprint needs a path")?;
        self.write(|tx| {
            let mut cache = cache_with(tx, &key)?;
            let replaced = cache.replace_fingerprint(path, before, after);
            if replaced {
                store_cached(tx, &key, cache.get_entry(path))?;
            }
            Ok(replaced)
        })
    }

    /// Replaces genre, riddim and tags, normalized like [`TrackAnalysisCache::set_track_tags`].
    /// Touches only the track row and its `track_tags` rows.
    pub fn set_track_tags(
        &mut self,
        path: &Path,
        genre: Option<&str>,
        riddim: Option<&str>,
        tags: &[String],
    ) -> Result<(), String> {
        let key = key_of(path).ok_or("library.db: set_track_tags needs a path")?;
        self.write(|tx| {
            let mut cache = cache_with(tx, &key)?;
            cache.set_track_tags(
                path,
                genre.map(str::to_owned),
                riddim.map(str::to_owned),
                tags.to_vec(),
            );
            store_cached(tx, &key, cache.get_entry(path))
        })
    }

    /// Reads, edits and stores a track's genre, riddim and tags in one transaction, so a change
    /// another process makes at the same time is never overwritten with stale values. Returns the
    /// normalized result, or `None` without calling `edit` when the database has no such track.
    pub fn edit_track_tags(
        &mut self,
        path: &Path,
        edit: impl FnOnce(&mut TrackTags),
    ) -> Result<Option<TrackTags>, String> {
        let key = key_of(path).ok_or("library.db: edit_track_tags needs a path")?;
        self.write(|tx| {
            let stored: Option<String> = tx
                .prepare_cached("SELECT path FROM tracks WHERE path_key = ?1")
                .and_then(|mut s| s.query_row([&key], |row| row.get(0)).optional())
                .ctx("read track")?;
            let Some(stored) = stored.map(PathBuf::from) else {
                return Ok(None);
            };
            let mut cache = cache_with(tx, &key)?;
            let tags_of = |cache: &TrackAnalysisCache| {
                cache
                    .get(&stored)
                    .map_or_else(TrackTags::default, |a| TrackTags {
                        genre: a.genre.clone(),
                        riddim: a.riddim.clone(),
                        tags: a.tags.clone(),
                    })
            };
            let mut edited = tags_of(&cache);
            edit(&mut edited);
            cache.set_track_tags(&stored, edited.genre, edited.riddim, edited.tags);
            store_cached(tx, &key, cache.get_entry(&stored))?;
            Ok(Some(tags_of(&cache)))
        })
    }

    // ── Crates, PREPARE and roots ─────────────────────────────────────────────────────────

    /// Creates or replaces a static crate's ordered tracks. New crates are appended last.
    pub fn set_crate_tracks(&mut self, name: &str, tracks: &[PathBuf]) -> Result<(), String> {
        self.write(|tx| {
            let members = dedupe(tracks);
            for (key, path) in &members {
                ensure_row(tx, key, path)?;
            }
            exec(
                tx,
                "INSERT INTO crates (name, sort_order)
                 VALUES (?1, (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM crates))
                 ON CONFLICT (name) DO NOTHING",
                [name],
            )?;
            let id = find_crate(tx, name)?.ok_or("library.db: crate vanished")?;
            replace_crate_members(tx, id, members.iter().map(|(key, _)| key.as_str()))
        })
    }

    pub fn rename_crate(&mut self, old_name: &str, new_name: &str) -> Result<bool, String> {
        self.write(|tx| {
            let Some(id) = find_crate(tx, old_name)? else {
                return Ok(false);
            };
            // A case-only rename finds itself; any other hit is a different crate.
            if find_crate(tx, new_name)?.is_some_and(|other| other != id) {
                return Ok(false);
            }
            exec(
                tx,
                "UPDATE crates SET name = ?1 WHERE id = ?2",
                params![new_name, id],
            )?;
            Ok(true)
        })
    }

    pub fn remove_crate(&mut self, name: &str) -> Result<bool, String> {
        self.write(|tx| Ok(exec(tx, "DELETE FROM crates WHERE name = ?1", [name])? > 0))
    }

    pub fn set_prepare(&mut self, tracks: &[PathBuf]) -> Result<(), String> {
        self.write(|tx| {
            let members = dedupe(tracks);
            for (key, path) in &members {
                ensure_row(tx, key, path)?;
            }
            replace_prepare(tx, members.iter().map(|(key, _)| key.as_str()))
        })
    }

    /// Replaces the scanned roots and the subfolders excluded beneath them.
    pub fn set_library_roots(
        &mut self,
        folders: &[PathBuf],
        excluded: &[PathBuf],
    ) -> Result<(), String> {
        self.write(|tx| {
            exec(
                tx,
                "DELETE FROM library_roots WHERE scope IN ('library', 'excluded')",
                [],
            )?;
            for (scope, paths) in [("library", folders), ("excluded", excluded)] {
                for (order, (key, path)) in dedupe(paths).into_iter().enumerate() {
                    exec(
                        tx,
                        UPSERT_ROOT,
                        params![scope, key, lossy(path), order as i64],
                    )?;
                }
            }
            Ok(())
        })
    }

    /// Creates or replaces a Smart Crate by ID. New Smart Crates are appended last.
    pub fn upsert_smart_crate(&mut self, smart_crate: &SmartCrate) -> Result<(), String> {
        self.write(|tx| put_smart_crate(tx, smart_crate))
    }

    /// Creates or updates a Smart Crate in one transaction and returns it with whether it is new.
    /// With `id` that crate is updated and may be renamed; otherwise an existing crate with the
    /// same name (ignoring case) is updated, or a new one is created with a generated ID.
    pub fn save_smart_crate(
        &mut self,
        id: Option<&str>,
        name: &str,
        match_mode: MatchMode,
        rules: Vec<SmartCrateRule>,
    ) -> Result<(SmartCrate, bool), String> {
        self.write(|tx| {
            // The in-memory library owns the naming and ID rules.
            let mut library = LibraryState::new();
            for (id, name) in query(
                tx,
                "SELECT id, name FROM smart_crates ORDER BY sort_order, id",
                |row| Ok((row.get(0)?, row.get(1)?)),
            )? {
                library.smart_crates.push(SmartCrate {
                    id,
                    name,
                    match_mode: MatchMode::default(),
                    rules: Vec::new(),
                });
            }
            let folded = name.trim().to_lowercase();
            let existing = match id {
                Some(id) => Some(id.trim().to_owned()),
                None => library
                    .smart_crates
                    .iter()
                    .find(|stored| stored.name.trim().to_lowercase() == folded)
                    .map(|stored| stored.id.clone()),
            };
            let created = existing.is_none();
            let draft = SmartCrate {
                id: existing.unwrap_or_default(),
                name: name.to_owned(),
                match_mode,
                rules,
            };
            let id = if created {
                library.add_smart_crate(draft)?
            } else {
                let id = draft.id.clone();
                library.update_smart_crate(draft)?;
                id
            };
            let saved = library
                .smart_crate(&id)
                .cloned()
                .ok_or("library.db: smart crate vanished")?;
            put_smart_crate(tx, &saved)?;
            Ok((saved, created))
        })
    }

    pub fn remove_smart_crate(&mut self, id: &str) -> Result<bool, String> {
        self.write(|tx| Ok(exec(tx, "DELETE FROM smart_crates WHERE id = ?1", [id])? > 0))
    }
}

// ── Plumbing ──────────────────────────────────────────────────────────────────────────────

fn user_version(conn: &Connection) -> R<i64> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
        .ctx("user_version")
}

fn relink_destination(conn: &Connection, key: &str) -> R<Option<(bool, Option<String>)>> {
    conn.prepare_cached(
        "SELECT album IS NOT NULL OR genre IS NOT NULL OR riddim IS NOT NULL
                OR last_played_at IS NOT NULL OR play_count != 0
                OR saved_loops_json IS NOT NULL OR rating IS NOT NULL
                OR track_color IS NOT NULL OR comments IS NOT NULL
                OR deep_audit_version IS NOT NULL OR deep_audit_json IS NOT NULL
                OR EXISTS (SELECT 1 FROM track_tags WHERE path_key = ?1),
                analysis_json
         FROM tracks WHERE path_key = ?1",
    )
    .and_then(|mut statement| {
        statement
            .query_row([key], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
    })
    .ctx("read relink destination")
}

/// Keeps a source's claim on its playlist entries when their track moves. `import_tracks` follows
/// by itself through its foreign key.
pub(crate) fn repoint_import_members(conn: &Connection, old_key: &str, new_key: &str) -> R<()> {
    for sql in [
        "UPDATE OR IGNORE import_playlist_tracks SET path_key = ?2 WHERE path_key = ?1",
        "DELETE FROM import_playlist_tracks WHERE path_key = ?1 AND ?1 != ?2",
    ] {
        exec(conn, sql, params![old_key, new_key])?;
    }
    Ok(())
}

fn upgrade_schema(conn: &mut Connection, path: Option<&Path>) -> R<()> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .ctx("begin schema")?;
    // Recheck under the write lock. A concurrent opener may already have upgraded.
    let current = user_version(&tx)?;
    check_version(current)?;
    let backup = match current {
        0 => None,
        SCHEMA_VERSION => return Ok(()),
        1..SCHEMA_VERSION => {
            let path = path.ok_or("library.db: a migration requires a file to back up")?;
            // The write lock freezes the committed state through backup and migration.
            // SQLite's backup API needs a separate reader while this connection holds it.
            Some(save_old_library(path, current)?)
        }
        _ => return Err(format!("library.db: unsupported schema version {current}")),
    };
    (|| {
        for (from, step) in SCHEMA_STEPS.iter().enumerate().skip(current as usize) {
            tx.execute_batch(step)
                .ctx(&format!("apply schema v{}", from + 1))?;
        }
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)
            .ctx("user_version")?;
        tx.commit().ctx("commit schema")
    })()
    .map_err(|error| match backup {
        Some(backup) => format!("{error}; v{current} backup at {}", backup.display()),
        None => error,
    })
}

/// An empty database with the tables of an older or current schema version.
pub(crate) fn reference_schema(version: i64) -> R<Connection> {
    let conn = Connection::open_in_memory().ctx("open in-memory")?;
    for step in SCHEMA_STEPS.iter().take(version.max(0) as usize) {
        conn.execute_batch(step).ctx("create reference schema")?;
    }
    Ok(conn)
}

fn save_old_library(path: &Path, version: i64) -> R<PathBuf> {
    let file_name = path
        .file_name()
        .ok_or("library.db: missing library filename")?;
    // Reserve a directory without replacing any snapshot from a previous attempt.
    let mut suffix = 0;
    let dir = loop {
        let mut name = file_name.to_os_string();
        name.push(format!(".pre-v{}", version + 1));
        if suffix != 0 {
            name.push(format!("-{suffix}"));
        }
        let dir = path.with_file_name(name);
        match std::fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => suffix += 1,
            Err(error) => return Err(format!("library.db: create {}: {error}", dir.display())),
        }
    };

    let staged = dir.join("library.db.partial");
    let published = dir.join("library.db");
    let result = copy_and_verify(path, &staged, version).and_then(|()| {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&staged)
            .and_then(|file| file.sync_all())
            .ctx("sync library backup")?;
        std::fs::rename(&staged, &published).ctx("publish library backup")
    });
    if let Err(error) = result {
        let _ = std::fs::remove_file(&staged);
        let _ = std::fs::remove_dir(&dir);
        return Err(format!("{error} (backup directory: {})", dir.display()));
    }
    Ok(published)
}

fn copy_and_verify(path: &Path, staged: &Path, version: i64) -> R<()> {
    let read_only = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    {
        let source = Connection::open_with_flags(path, read_only | OpenFlags::SQLITE_OPEN_URI)
            .ctx("open library backup source")?;
        let mut copy = Connection::open(staged).ctx("open library backup destination")?;
        let step = Backup::new(&source, &mut copy)
            .ctx("start library backup")?
            .step(-1)
            .ctx("copy library backup")?;
        if !matches!(step, StepResult::Done) {
            return Err(format!("library.db: incomplete library backup ({step:?})"));
        }
        let mode: String = copy
            .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
            .ctx("set library backup journal mode")?;
        if mode != "delete" {
            return Err(format!(
                "library.db: library backup has journal mode {mode}"
            ));
        }
        copy.close()
            .map_err(|(_, error)| error)
            .ctx("close library backup")?;
    }

    // SQLite ignores CHECK constraints on a read-only connection, and so does its integrity check.
    let copy = Connection::open_with_flags(
        staged,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ctx("reopen library backup")?;
    if user_version(&copy)? != version {
        return Err(format!(
            "library.db: backup does not have schema version {version}"
        ));
    }
    let integrity: String = copy
        .query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))
        .ctx("verify library backup")?;
    if integrity != "ok" {
        return Err(format!(
            "library.db: library backup failed integrity check: {integrity}"
        ));
    }
    let first_orphan: Option<String> = copy
        .query_row("PRAGMA foreign_key_check", [], |row| row.get(0))
        .optional()
        .ctx("check library backup foreign keys")?;
    if let Some(table) = first_orphan {
        return Err(format!(
            "library.db: library backup has a broken reference in {table}"
        ));
    }
    Ok(())
}

/// Switches to WAL and returns the resulting mode. SQLite skips the busy handler for this switch,
/// so two processes creating the same file would otherwise fail one of them immediately.
fn enable_wal(conn: &Connection) -> R<String> {
    let started = Instant::now();
    loop {
        match conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0)) {
            Err(error)
                if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && started.elapsed() < BUSY_TIMEOUT =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            result => return result.ctx("journal_mode"),
        }
    }
}

fn check_version(version: i64) -> R<()> {
    if version > SCHEMA_VERSION {
        return Err(format!(
            "library.db has schema version {version}, newer than this build supports ({SCHEMA_VERSION}); update SLKTR"
        ));
    }
    Ok(())
}

fn sql_error(sql: &str, error: impl Display) -> String {
    let label = sql.split_whitespace().take(5).collect::<Vec<_>>().join(" ");
    format!("library.db: `{label}`: {error}")
}

pub(crate) fn exec(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> R<usize> {
    conn.prepare_cached(sql)
        .and_then(|mut statement| statement.execute(params))
        .map_err(|error| sql_error(sql, error))
}

pub(crate) fn query<T>(
    conn: &Connection,
    sql: &str,
    map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> R<Vec<T>> {
    query_params(conn, sql, [], map)
}

pub(crate) fn query_params<T, P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
    map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> R<Vec<T>> {
    conn.prepare_cached(sql)
        .and_then(|mut statement| statement.query_map(params, map)?.collect())
        .map_err(|error| sql_error(sql, error))
}

pub(crate) fn enum_name<T: Serialize>(value: &T) -> R<String> {
    match serde_json::to_value(value).ctx("encode enum")? {
        serde_json::Value::String(name) => Ok(name),
        other => Err(format!("library.db: unexpected enum encoding {other}")),
    }
}

fn enum_parse<T: DeserializeOwned>(name: &str) -> R<T> {
    serde_json::from_value(serde_json::Value::String(name.to_owned()))
        .ctx(&format!("unknown value {name:?}"))
}

fn lossy(path: &Path) -> Cow<'_, str> {
    path.to_string_lossy()
}

pub(crate) fn key_of(path: &Path) -> Option<String> {
    (!path.as_os_str().is_empty()).then(|| path_cache_key(path))
}

/// Non-empty paths with their keys, first occurrence wins.
fn dedupe(paths: &[PathBuf]) -> Vec<(String, &Path)> {
    let mut seen = HashSet::new();
    paths
        .iter()
        .filter_map(|path| Some((key_of(path)?, path.as_path())))
        .filter(|(key, _)| seen.insert(key.clone()))
        .collect()
}

fn stub_title(path: &Path) -> Cow<'_, str> {
    path.file_stem()
        .map_or_else(|| lossy(path), |stem| stem.to_string_lossy())
}

// ── Track rows ────────────────────────────────────────────────────────────────────────────

/// Entry columns of a `tracks` row.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Cols<'a> {
    pub(crate) title: &'a str,
    pub(crate) artist: Option<&'a str>,
    pub(crate) format: &'a str,
    pub(crate) kind: MediaKind,
    pub(crate) duration: Option<f64>,
    pub(crate) art: Option<&'a str>,
}

impl<'a> Cols<'a> {
    pub(crate) fn of(entry: &'a CrateEntry) -> Self {
        Self {
            title: &entry.title,
            artist: entry.artist.as_deref(),
            format: &entry.format,
            kind: entry.media_kind,
            duration: entry.duration,
            art: entry.thumb_hash.as_deref(),
        }
    }

    fn fill_missing(&mut self, entry: &'a CrateEntry) {
        self.artist = self.artist.or(entry.artist.as_deref());
        self.duration = self.duration.or(entry.duration);
        self.art = self.art.or(entry.thumb_hash.as_deref());
    }
}

/// The analysis-derived columns plus the JSON blob for everything else.
pub(crate) struct AnaRow<'a> {
    cached: &'a CachedTrackAnalysis,
    key: Option<String>,
    json: String,
}

/// Fields that live in their own columns (or in `tracks.path_key`) are not repeated here.
#[derive(Serialize)]
struct BlobRef<'a> {
    bpm_confidence: f32,
    beat_grid: &'a Option<BeatGrid>,
    hot_cues: &'a [HotCue],
    key_confidence: f32,
    bpm_multiplier: BpmMultiplier,
    downbeat_offset: f64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    grid_edited: bool,
    source: AnalysisSource,
    artist: &'a Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Blob {
    bpm_confidence: f32,
    beat_grid: Option<BeatGrid>,
    hot_cues: Vec<HotCue>,
    key_confidence: f32,
    bpm_multiplier: BpmMultiplier,
    downbeat_offset: f64,
    grid_edited: bool,
    source: AnalysisSource,
    artist: Option<String>,
}

impl<'a> AnaRow<'a> {
    pub(crate) fn new(cached: &'a CachedTrackAnalysis) -> R<Self> {
        let a = &cached.analysis;
        let json = serde_json::to_string(&BlobRef {
            bpm_confidence: a.bpm_confidence,
            beat_grid: &a.beat_grid,
            hot_cues: &a.hot_cues,
            key_confidence: a.key_confidence,
            bpm_multiplier: a.bpm_multiplier,
            downbeat_offset: a.downbeat_offset,
            grid_edited: a.grid_edited,
            source: a.source,
            artist: &a.artist,
        })
        .ctx("encode analysis")?;
        Ok(Self {
            cached,
            key: a.key.map(|key| key.camelot()),
            json,
        })
    }
}

/// Bound values for the analysis columns; all `None` clears them.
struct AnaVals<'a> {
    bpm: Option<f64>,
    key: Option<&'a str>,
    genre: Option<&'a str>,
    riddim: Option<&'a str>,
    mtime: Option<i64>,
    size: Option<i64>,
    json: Option<&'a str>,
}

impl<'a> AnaVals<'a> {
    fn of(ana: Option<&'a AnaRow<'_>>) -> Self {
        let analysis = ana.map(|a| &a.cached.analysis);
        let fingerprint = ana.map(|a| a.cached.fingerprint);
        Self {
            bpm: analysis.and_then(|a| a.bpm),
            key: ana.and_then(|a| a.key.as_deref()),
            genre: analysis.and_then(|a| a.genre.as_deref()),
            riddim: analysis.and_then(|a| a.riddim.as_deref()),
            mtime: fingerprint
                .and_then(|f| f.modified_unix_ms)
                .map(|ms| ms as i64),
            size: fingerprint.map(|f| f.size as i64),
            json: ana.map(|a| a.json.as_str()),
        }
    }
}

/// Inserts a row unless it exists; returns whether it was inserted. Without `cols` it is a stub
/// (`in_library = 0`, title from the file stem).
pub(crate) fn insert_row(
    conn: &Connection,
    key: &str,
    path: &Path,
    in_library: bool,
    cols: Option<&Cols<'_>>,
    ana: Option<&AnaRow<'_>>,
) -> R<bool> {
    let (title, artist, format, kind, duration, art) = match cols {
        Some(c) => (
            Cow::Borrowed(c.title),
            c.artist,
            c.format,
            c.kind,
            c.duration,
            c.art,
        ),
        None => (stub_title(path), None, "", MediaKind::Audio, None, None),
    };
    let v = AnaVals::of(ana);
    exec(
        conn,
        "INSERT OR IGNORE INTO tracks (path_key, path, in_library, title, artist, format,
            media_kind, duration_secs, bpm, musical_key, genre, riddim, art_hash,
            file_mtime, file_size, analysis_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            key,
            lossy(path),
            in_library,
            title,
            artist,
            format,
            enum_name(&kind)?,
            duration,
            v.bpm,
            v.key,
            v.genre,
            v.riddim,
            art,
            v.mtime,
            v.size,
            v.json,
        ],
    )
    .map(|changed| changed > 0)
}

fn ensure_row(conn: &Connection, key: &str, path: &Path) -> R<()> {
    insert_row(conn, key, path, false, None, None).map(drop)
}

fn update_entry(
    conn: &Connection,
    key: &str,
    path: &Path,
    in_library: bool,
    cols: &Cols<'_>,
) -> R<()> {
    exec(
        conn,
        "UPDATE tracks SET path = ?2, in_library = ?3, title = ?4, artist = ?5, format = ?6,
            media_kind = ?7, duration_secs = COALESCE(?8, duration_secs), art_hash = ?9
         WHERE path_key = ?1",
        params![
            key,
            lossy(path),
            in_library,
            cols.title,
            cols.artist,
            cols.format,
            enum_name(&cols.kind)?,
            cols.duration,
            cols.art,
        ],
    )
    .map(drop)
}

fn update_analysis(conn: &Connection, key: &str, ana: Option<&AnaRow<'_>>) -> R<()> {
    let v = AnaVals::of(ana);
    exec(
        conn,
        "UPDATE tracks SET bpm = ?2, musical_key = ?3, genre = ?4, riddim = ?5,
            file_mtime = ?6, file_size = ?7, analysis_json = ?8
         WHERE path_key = ?1",
        params![
            key, v.bpm, v.key, v.genre, v.riddim, v.mtime, v.size, v.json
        ],
    )
    .map(drop)
}

/// Writes the ordered tags of a row. `replace` clears the old tags first and then also guards
/// against the track having been deleted by another process, which would fail the foreign key;
/// without it the caller has just inserted the row.
fn write_tags(conn: &Connection, key: &str, tags: &[String], replace: bool) -> R<()> {
    if replace {
        exec(conn, "DELETE FROM track_tags WHERE path_key = ?1", [key])?;
    }
    if tags.is_empty() {
        return Ok(());
    }
    // One statement per track; json_each numbers the array elements for `position`.
    let guard = if replace {
        "WHERE EXISTS (SELECT 1 FROM tracks WHERE path_key = ?1)"
    } else {
        ""
    };
    exec(
        conn,
        &format!(
            "INSERT OR REPLACE INTO track_tags (path_key, tag, position)
             SELECT ?1, value, key FROM json_each(?2) {guard}"
        ),
        params![key, serde_json::to_string(tags).ctx("encode tags")?],
    )
    .map(drop)
}

/// Adds or refreshes a collection entry. Returns true when the track was not in the collection.
fn put_entry(conn: &Connection, entry: &CrateEntry) -> R<bool> {
    let key = key_of(&entry.path).ok_or("library.db: track path is empty")?;
    let stored = conn
        .prepare_cached(
            "SELECT in_library, artist, duration_secs, art_hash FROM tracks WHERE path_key = ?1",
        )
        .and_then(|mut s| {
            s.query_row([&key], |row| {
                Ok((
                    row.get::<_, bool>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<f64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .optional()
        })
        .ctx("read track")?;
    let mut cols = Cols::of(entry);
    let Some((in_library, artist, duration, art)) = &stored else {
        return insert_row(conn, &key, &entry.path, true, Some(&cols), None);
    };
    cols.artist = cols.artist.or(artist.as_deref());
    cols.duration = cols.duration.or(*duration);
    cols.art = cols.art.or(art.as_deref());
    update_entry(conn, &key, &entry.path, true, &cols)?;
    // Someone added the file by hand or with a folder, so it no longer belongs to an import alone.
    exec(
        conn,
        "UPDATE import_tracks SET created = 0 WHERE path_key = ?1 AND created = 1",
        [&key],
    )?;
    Ok(!in_library)
}

struct RawAna {
    bpm: Option<f64>,
    key: Option<String>,
    genre: Option<String>,
    riddim: Option<String>,
    mtime: Option<i64>,
    size: Option<i64>,
    json: String,
}

struct RawTrack {
    key: String,
    path: String,
    in_library: bool,
    title: String,
    artist: Option<String>,
    format: String,
    kind: String,
    duration: Option<f64>,
    art: Option<String>,
    analysis: Option<RawAna>,
}

/// Reads the seven analysis columns starting at `offset`: bpm, musical_key, genre, riddim,
/// file_mtime, file_size, analysis_json. A cache entry exists iff `analysis_json` is set.
fn raw_analysis(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<Option<RawAna>> {
    let Some(json) = row.get::<_, Option<String>>(offset + 6)? else {
        return Ok(None);
    };
    Ok(Some(RawAna {
        bpm: row.get(offset)?,
        key: row.get(offset + 1)?,
        genre: row.get(offset + 2)?,
        riddim: row.get(offset + 3)?,
        mtime: row.get(offset + 4)?,
        size: row.get(offset + 5)?,
        json,
    }))
}

fn build_cached(path: PathBuf, raw: RawAna, tags: Vec<String>) -> CachedTrackAnalysis {
    // A damaged blob only loses what it holds; the column values still load.
    let blob: Blob = serde_json::from_str(&raw.json).unwrap_or_default();
    let fingerprint = FileFingerprint {
        size: raw.size.unwrap_or(0) as u64,
        modified_unix_ms: raw.mtime.map(|ms| ms as u64),
    };
    CachedTrackAnalysis {
        path,
        fingerprint,
        analysis: TrackAnalysis {
            bpm: raw.bpm,
            bpm_confidence: blob.bpm_confidence,
            beat_grid: blob.beat_grid,
            hot_cues: blob.hot_cues,
            key: raw.key.as_deref().and_then(MusicalKey::parse),
            key_confidence: blob.key_confidence,
            bpm_multiplier: blob.bpm_multiplier,
            downbeat_offset: blob.downbeat_offset,
            grid_edited: blob.grid_edited,
            fingerprint,
            source: blob.source,
            artist: blob.artist,
            genre: raw.genre,
            riddim: raw.riddim,
            tags,
        },
    }
}

/// A one-entry cache holding the stored analysis of `key`, so the cache's own merge and tag
/// rules can run on it.
pub(crate) fn cache_with(conn: &Connection, key: &str) -> R<TrackAnalysisCache> {
    let mut cache = TrackAnalysisCache::new();
    let found = conn
        .prepare_cached(
            "SELECT bpm, musical_key, genre, riddim, file_mtime, file_size, analysis_json, path
             FROM tracks WHERE path_key = ?1 AND analysis_json IS NOT NULL",
        )
        .and_then(|mut s| {
            s.query_row([key], |row| {
                Ok((raw_analysis(row, 0)?, row.get::<_, String>(7)?))
            })
            .optional()
        })
        .ctx("read analysis")?;
    if let Some((Some(raw), path)) = found {
        let tags = query_tags(conn, key)?;
        let cached = build_cached(PathBuf::from(path), raw, tags);
        cache.insert(cached.path, cached.fingerprint, cached.analysis);
    }
    Ok(cache)
}

fn query_tags(conn: &Connection, key: &str) -> R<Vec<String>> {
    conn.prepare_cached("SELECT tag FROM track_tags WHERE path_key = ?1 ORDER BY position")
        .and_then(|mut s| s.query_map([key], |row| row.get(0))?.collect())
        .ctx("read tags")
}

/// Writes a merged analysis back onto its row, creating a stub row when needed.
pub(crate) fn store_cached(
    conn: &Connection,
    key: &str,
    cached: Option<&CachedTrackAnalysis>,
) -> R<()> {
    let Some(cached) = cached else {
        return Ok(());
    };
    let ana = AnaRow::new(cached)?;
    let inserted = insert_row(conn, key, &cached.path, false, None, Some(&ana))?;
    if !inserted {
        update_analysis(conn, key, Some(&ana))?;
    }
    write_tags(conn, key, &cached.analysis.tags, !inserted)
}

// ── Crates and PREPARE writers ────────────────────────────────────────────────────────────

fn find_crate(conn: &Connection, name: &str) -> R<Option<i64>> {
    conn.prepare_cached("SELECT id FROM crates WHERE name = ?1")
        .and_then(|mut s| s.query_row([name], |row| row.get(0)).optional())
        .ctx("find crate")
}

/// Members whose track row vanished meanwhile are skipped instead of failing the foreign key.
fn replace_crate_members<'a>(
    conn: &Connection,
    id: i64,
    keys: impl Iterator<Item = &'a str>,
) -> R<()> {
    exec(conn, "DELETE FROM crate_tracks WHERE crate_id = ?1", [id])?;
    for (position, key) in keys.enumerate() {
        exec(
            conn,
            "INSERT OR REPLACE INTO crate_tracks (crate_id, path_key, position)
             SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM tracks WHERE path_key = ?2)",
            params![id, key, position as i64],
        )?;
    }
    Ok(())
}

fn put_smart_crate(conn: &Connection, smart_crate: &SmartCrate) -> R<()> {
    exec(
        conn,
        "INSERT INTO smart_crates (id, name, match_mode, rules_json, sort_order)
         VALUES (?1, ?2, ?3, ?4, (SELECT COALESCE(MAX(sort_order), -1) + 1 FROM smart_crates))
         ON CONFLICT (id) DO UPDATE SET
            name = excluded.name, match_mode = excluded.match_mode,
            rules_json = excluded.rules_json",
        params![
            smart_crate.id,
            smart_crate.name,
            enum_name(&smart_crate.match_mode)?,
            serde_json::to_string(&smart_crate.rules).ctx("encode rules")?
        ],
    )
    .map(drop)
}

fn replace_prepare<'a>(conn: &Connection, keys: impl Iterator<Item = &'a str>) -> R<()> {
    exec(conn, "DELETE FROM prepare_tracks", [])?;
    for (position, key) in keys.enumerate() {
        exec(
            conn,
            "INSERT OR REPLACE INTO prepare_tracks (path_key, position)
             SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM tracks WHERE path_key = ?1)",
            params![key, position as i64],
        )?;
    }
    Ok(())
}

const UPSERT_ROOT: &str = "INSERT INTO library_roots (scope, path_key, path, sort_order)
    VALUES (?1, ?2, ?3, ?4)
    ON CONFLICT (scope, path_key) DO UPDATE SET path = excluded.path, sort_order = excluded.sort_order";

// ── Snapshot flattening ───────────────────────────────────────────────────────────────────

const NOT_IN_LIBRARY: usize = usize::MAX;

/// One `tracks` row as the snapshot implies it. `lib_pos` is the collection position (the
/// insertion order of new rows) and is not part of equality.
struct Row<'a> {
    path: &'a Path,
    lib_pos: usize,
    cols: Option<Cols<'a>>,
    analysis: Option<&'a CachedTrackAnalysis>,
}

impl Row<'_> {
    fn in_library(&self) -> bool {
        self.lib_pos != NOT_IN_LIBRARY
    }
}

/// Entries share their `Arc`ed storage across snapshot clones, so identity usually settles it.
fn same_analysis(a: Option<&CachedTrackAnalysis>, b: Option<&CachedTrackAnalysis>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => std::ptr::eq(a, b) || a == b,
        _ => false,
    }
}

impl PartialEq for Row<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.in_library() == other.in_library()
            && self.cols == other.cols
            && same_analysis(self.analysis, other.analysis)
    }
}

#[derive(Default, PartialEq)]
struct FlatDeck {
    selected: Option<String>,
    loaded: Option<String>,
    auto_next: bool,
    members: HashSet<String>,
}

/// A snapshot reduced to what the tables store, keyed for diffing. Positions are stored beside
/// values so a pure reorder shows up as a change of that item only.
#[derive(Default, PartialEq)]
struct Flat<'a> {
    rows: HashMap<String, Row<'a>>,
    crates: HashMap<&'a str, (usize, Vec<String>)>,
    prepare: Vec<String>,
    smart: HashMap<&'a str, (usize, &'a SmartCrate)>,
    roots: HashMap<(&'static str, String), (usize, &'a Path)>,
    imported: HashMap<(&'static str, &'a str), (usize, &'a VirtualCrate)>,
    decks: [FlatDeck; 2],
}

impl<'a> Flat<'a> {
    fn new(snapshot: &'a LibrarySnapshot) -> Self {
        let library = &snapshot.library;
        let mut flat = Self::default();

        for (pos, entry) in library.entries.iter().enumerate() {
            if let Some(key) = key_of(&entry.path) {
                flat.rows.entry(key).or_insert(Row {
                    path: &entry.path,
                    lib_pos: pos,
                    cols: Some(Cols::of(entry)),
                    analysis: None,
                });
            }
        }
        for (index, deck) in snapshot.decks.iter().enumerate() {
            for entry in &deck.entries {
                let Some(key) = key_of(&entry.path) else {
                    continue;
                };
                flat.decks[index].members.insert(key.clone());
                let row = flat.touch(key, &entry.path);
                match &mut row.cols {
                    Some(cols) => cols.fill_missing(entry),
                    None => row.cols = Some(Cols::of(entry)),
                }
            }
            let key_at = |i: Option<usize>| key_of(&deck.entries.get(i?)?.path);
            flat.decks[index].selected = key_at(Some(deck.selected));
            flat.decks[index].loaded = key_at(deck.loaded);
            flat.decks[index].auto_next = deck.auto_next;
        }
        for cached in snapshot.analysis.entries() {
            if let Some(key) = key_of(&cached.path) {
                flat.touch(key, &cached.path).analysis = Some(cached);
            }
        }

        let mut names = HashSet::new();
        for (order, custom) in library.custom_crates.iter().enumerate() {
            // The table's names are unique ignoring ASCII case; the first one wins.
            if !names.insert(custom.name.to_ascii_lowercase()) {
                continue;
            }
            let keys = flat.touch_all(&custom.tracks);
            flat.crates.insert(&custom.name, (order, keys));
        }
        flat.prepare = flat.touch_all(&library.prepare);

        for (order, smart) in library.smart_crates.iter().enumerate() {
            flat.smart.entry(&smart.id).or_insert((order, smart));
        }
        let scopes = [
            ("library", &library.folders),
            ("excluded", &library.excluded_folders),
            ("deck_a", &snapshot.decks[0].folders),
            ("deck_b", &snapshot.decks[1].folders),
        ];
        for (scope, folders) in scopes {
            for (order, folder) in folders.iter().enumerate() {
                if let Some(key) = key_of(folder) {
                    flat.roots.entry((scope, key)).or_insert((order, folder));
                }
            }
        }
        let imports = [
            ("library", &library.virtual_crates),
            ("deck_a", &snapshot.decks[0].virtual_crates),
            ("deck_b", &snapshot.decks[1].virtual_crates),
        ];
        for (scope, crates) in imports {
            for (order, imported) in crates.iter().enumerate() {
                flat.imported
                    .entry((scope, imported.id.as_str()))
                    .or_insert((order, imported));
            }
        }
        flat
    }

    /// The row for `key`, created as a stub when only a crate, deck or analysis refers to it.
    fn touch(&mut self, key: String, path: &'a Path) -> &mut Row<'a> {
        self.rows.entry(key).or_insert(Row {
            path,
            lib_pos: NOT_IN_LIBRARY,
            cols: None,
            analysis: None,
        })
    }

    fn touch_all(&mut self, paths: &'a [PathBuf]) -> Vec<String> {
        dedupe(paths)
            .into_iter()
            .map(|(key, path)| {
                self.touch(key.clone(), path);
                key
            })
            .collect()
    }
}

// ── Diff writers ──────────────────────────────────────────────────────────────────────────

type Gone<'m, K> = Vec<&'m K>;
type Changed<'m, K, V> = Vec<(&'m K, &'m V)>;

fn diff<'m, K: std::hash::Hash + Eq, V: PartialEq>(
    previous: &'m HashMap<K, V>,
    next: &'m HashMap<K, V>,
) -> (Gone<'m, K>, Changed<'m, K, V>) {
    let gone = previous
        .keys()
        .filter(|key| !next.contains_key(*key))
        .collect();
    let changed = next
        .iter()
        .filter(|(key, value)| previous.get(*key) != Some(*value))
        .collect();
    (gone, changed)
}

fn sync_tracks(conn: &Connection, p: &Flat<'_>, n: &Flat<'_>) -> R<usize> {
    let mut count = 0;
    for key in p.rows.keys().filter(|key| !n.rows.contains_key(*key)) {
        exec(conn, "DELETE FROM tracks WHERE path_key = ?1", [key])?;
        count += 1;
    }
    let mut todo: Vec<_> = n
        .rows
        .iter()
        .filter(|(key, row)| p.rows.get(*key) != Some(*row))
        .collect();
    // New collection rows must get ascending rowids in collection order.
    todo.sort_unstable_by_key(|(key, row)| (row.lib_pos, *key));
    for (key, row) in todo {
        write_track(conn, key, row, p.rows.get(key))?;
        count += 1;
    }
    Ok(count)
}

fn write_track(conn: &Connection, key: &str, next: &Row<'_>, prev: Option<&Row<'_>>) -> R<()> {
    let ana_changed = prev.is_none_or(|p| !same_analysis(p.analysis, next.analysis));
    let cols_changed = prev.is_none_or(|p| {
        p.path != next.path || p.cols != next.cols || p.in_library() != next.in_library()
    });
    let mut ana = match next.analysis {
        Some(cached) if ana_changed => Some(AnaRow::new(cached)?),
        _ => None,
    };
    let inserted = insert_row(
        conn,
        key,
        next.path,
        next.in_library(),
        next.cols.as_ref(),
        ana.as_ref(),
    )?;
    if inserted {
        // A row another process deleted comes back whole, analysis included.
        if ana.is_none()
            && let Some(cached) = next.analysis
        {
            let rebuilt = AnaRow::new(cached)?;
            update_analysis(conn, key, Some(&rebuilt))?;
            ana = Some(rebuilt);
        }
        if let Some(ana) = ana {
            write_tags(conn, key, &ana.cached.analysis.tags, false)?;
        }
        return Ok(());
    }
    if cols_changed {
        match &next.cols {
            Some(cols) => {
                let mut cols = *cols;
                // An unchanged length is not written back over one another process stored.
                if prev
                    .and_then(|p| p.cols.as_ref())
                    .is_some_and(|p| p.duration == cols.duration)
                {
                    cols.duration = None;
                }
                update_entry(conn, key, next.path, next.in_library(), &cols)?;
            }
            None if prev.is_some_and(Row::in_library) => {
                exec(
                    conn,
                    "UPDATE tracks SET in_library = 0 WHERE path_key = ?1",
                    [key],
                )?;
            }
            None => {}
        }
    }
    if ana_changed {
        update_analysis(conn, key, ana.as_ref())?;
        let (old, new) = (tags_of(prev), tags_of(Some(next)));
        if old != new {
            write_tags(conn, key, new.map_or(&[][..], Vec::as_slice), true)?;
        }
    }
    Ok(())
}

fn tags_of<'a>(row: Option<&Row<'a>>) -> Option<&'a Vec<String>> {
    Some(&row?.analysis?.analysis.tags)
}

fn sync_crates(conn: &Connection, p: &Flat<'_>, n: &Flat<'_>) -> R<usize> {
    let (gone, changed) = diff(&p.crates, &n.crates);
    // Deletes first: a case-only rename removes one name and adds another that collides
    // with it under the table's NOCASE uniqueness.
    for name in &gone {
        exec(conn, "DELETE FROM crates WHERE name = ?1", [**name])?;
    }
    for (name, (order, keys)) in &changed {
        exec(
            conn,
            "INSERT INTO crates (name, sort_order) VALUES (?1, ?2)
             ON CONFLICT (name) DO UPDATE SET sort_order = excluded.sort_order",
            params![name, *order as i64],
        )?;
        if p.crates.get(*name).is_none_or(|(_, old)| old != keys) {
            let id = find_crate(conn, name)?.ok_or("library.db: crate vanished")?;
            replace_crate_members(conn, id, keys.iter().map(String::as_str))?;
        }
    }
    Ok(gone.len() + changed.len())
}

fn sync_prepare(conn: &Connection, p: &Flat<'_>, n: &Flat<'_>) -> R<usize> {
    if p.prepare == n.prepare {
        return Ok(0);
    }
    replace_prepare(conn, n.prepare.iter().map(String::as_str))?;
    Ok(1)
}

fn sync_roots(conn: &Connection, p: &Flat<'_>, n: &Flat<'_>) -> R<usize> {
    let (gone, changed) = diff(&p.roots, &n.roots);
    for (scope, key) in &gone {
        exec(
            conn,
            "DELETE FROM library_roots WHERE scope = ?1 AND path_key = ?2",
            params![scope, key],
        )?;
    }
    for ((scope, key), (order, path)) in &changed {
        exec(
            conn,
            UPSERT_ROOT,
            params![scope, key, lossy(path), *order as i64],
        )?;
    }
    Ok(gone.len() + changed.len())
}

fn sync_smart(conn: &Connection, p: &Flat<'_>, n: &Flat<'_>) -> R<usize> {
    let (gone, changed) = diff(&p.smart, &n.smart);
    for id in &gone {
        exec(conn, "DELETE FROM smart_crates WHERE id = ?1", [**id])?;
    }
    for (id, (order, smart)) in &changed {
        exec(
            conn,
            "INSERT INTO smart_crates (id, name, match_mode, rules_json, sort_order)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name,
                match_mode = excluded.match_mode, rules_json = excluded.rules_json,
                sort_order = excluded.sort_order",
            params![
                id,
                smart.name,
                enum_name(&smart.match_mode)?,
                serde_json::to_string(&smart.rules).ctx("encode rules")?,
                *order as i64
            ],
        )?;
    }
    Ok(gone.len() + changed.len())
}

fn sync_imported(conn: &Connection, p: &Flat<'_>, n: &Flat<'_>) -> R<usize> {
    let (gone, changed) = diff(&p.imported, &n.imported);
    for (scope, id) in &gone {
        exec(
            conn,
            "DELETE FROM imported_crates WHERE scope = ?1 AND id = ?2",
            params![scope, id],
        )?;
    }
    for ((scope, id), (order, imported)) in &changed {
        exec(
            conn,
            "INSERT INTO imported_crates (scope, id, name, source, origin, playlists_json, sort_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (scope, id) DO UPDATE SET name = excluded.name,
                source = excluded.source, origin = excluded.origin,
                playlists_json = excluded.playlists_json, sort_order = excluded.sort_order",
            params![
                scope,
                id,
                imported.name,
                enum_name(&imported.source)?,
                imported.origin.as_deref().map(lossy),
                serde_json::to_string(&imported.playlists).ctx("encode playlists")?,
                *order as i64
            ],
        )?;
    }
    Ok(gone.len() + changed.len())
}

fn sync_decks(conn: &Connection, p: &Flat<'_>, n: &Flat<'_>) -> R<usize> {
    let mut count = 0;
    for (deck, (old, new)) in p.decks.iter().zip(&n.decks).enumerate() {
        let deck = deck as i64;
        if (&old.selected, &old.loaded, old.auto_next)
            != (&new.selected, &new.loaded, new.auto_next)
        {
            exec(
                conn,
                "INSERT INTO decks (deck, selected_key, loaded_key, auto_next) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (deck) DO UPDATE SET selected_key = excluded.selected_key,
                    loaded_key = excluded.loaded_key, auto_next = excluded.auto_next",
                params![deck, new.selected, new.loaded, new.auto_next],
            )?;
            count += 1;
        }
        for key in old.members.difference(&new.members) {
            exec(
                conn,
                "DELETE FROM deck_tracks WHERE deck = ?1 AND path_key = ?2",
                params![deck, key],
            )?;
            count += 1;
        }
        for key in new.members.difference(&old.members) {
            exec(
                conn,
                "INSERT OR IGNORE INTO deck_tracks (deck, path_key)
                 SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM tracks WHERE path_key = ?2)",
                params![deck, key],
            )?;
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod schema_tests {
    use super::*;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct V1Fixture {
        dir: PathBuf,
        path: PathBuf,
    }

    impl V1Fixture {
        fn new() -> (Self, Connection) {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = loop {
                let dir = std::env::temp_dir().join(format!(
                    "slktr-schema-test-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match std::fs::create_dir(&dir) {
                    Ok(()) => break dir,
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("create fixture: {error}"),
                }
            };
            let fixture = Self {
                path: dir.join("library.db"),
                dir,
            };
            let conn = Connection::open(&fixture.path).unwrap();
            conn.execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA wal_autocheckpoint = 0;
                 PRAGMA foreign_keys = ON;",
            )
            .unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute_batch("PRAGMA user_version = 1; PRAGMA wal_checkpoint(TRUNCATE);")
                .unwrap();
            (fixture, conn)
        }

        fn backup(&self) -> PathBuf {
            self.dir.join("library.db.pre-v2").join("library.db")
        }
    }

    impl Drop for V1Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn assert_v1(conn: &Connection) {
        assert_eq!(user_version(conn).unwrap(), 1);
        assert!(conn.prepare("SELECT saved_loops_json FROM tracks").is_err());
    }

    #[test]
    fn concurrent_v1_opens_preserve_wal_data_in_one_standalone_snapshot() {
        let (fixture, writer) = V1Fixture::new();
        writer
            .execute_batch(
                "INSERT INTO tracks (rowid, path_key, path, in_library, title, file_size, analysis_json)
                    VALUES (42, 'track', 'track', 1, 'From the WAL', 7000000000, '{}');
                 INSERT INTO crates (id, name, sort_order) VALUES (9, 'Crate', 0);
                 INSERT INTO crate_tracks (crate_id, path_key, position) VALUES (9, 'track', 3);
                 INSERT INTO track_tags (path_key, tag, position) VALUES ('track', 'tag', 0);
                 INSERT INTO prepare_tracks (path_key, position) VALUES ('track', 2);
                 INSERT INTO deck_tracks (deck, path_key) VALUES (0, 'track');",
            )
            .unwrap();
        assert!(fixture.dir.join("library.db-wal").metadata().unwrap().len() > 32);

        let barrier = Barrier::new(2);
        let open = || {
            barrier.wait();
            let db = LibraryDb::open(&fixture.path).unwrap();
            assert_eq!(user_version(&db.conn).unwrap(), SCHEMA_VERSION);
        };
        std::thread::scope(|scope| {
            let other = scope.spawn(open);
            open();
            other.join().unwrap();
        });
        assert!(!fixture.dir.join("library.db.pre-v2-1").exists());

        let detached = fixture.dir.join("detached.db");
        std::fs::copy(fixture.backup(), &detached).unwrap();
        let backup =
            Connection::open_with_flags(detached, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_v1(&backup);
        for conn in [&writer, &backup] {
            let row = conn
                .query_row(
                    "SELECT rowid, title, file_size, analysis_json FROM tracks",
                    [],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)?,
                            row.get::<_, String>(3)?,
                        ))
                    },
                )
                .unwrap();
            assert_eq!(row, (42, "From the WAL".into(), 7_000_000_000, "{}".into()));
            let position: i64 = conn
                .query_row(
                    "SELECT ct.position FROM crate_tracks ct
                     JOIN track_tags t USING (path_key)
                     JOIN prepare_tracks p USING (path_key)
                     JOIN deck_tracks d USING (path_key)
                     WHERE ct.crate_id = 9 AND t.tag = 'tag' AND p.position = 2 AND d.deck = 0",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(position, 3);
        }
        let notes: Option<String> = writer
            .query_row("SELECT comments FROM tracks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(notes, None);
    }

    #[test]
    fn a_v2_library_gains_ownership_tables_and_keeps_its_data() {
        let (fixture, writer) = V1Fixture::new();
        writer.execute_batch(SCHEMA_V2_ADDITIONS).unwrap();
        writer
            .execute_batch(
                "PRAGMA user_version = 2;
                 INSERT INTO tracks (path_key, path, in_library, title, rating, comments)
                    VALUES ('track', 'track', 1, 'Kept', 4, 'note');
                 INSERT INTO import_sources (id, format, source_path, source_path_key, mode)
                    VALUES (7, 'rekordbox_xml', 'a.xml', 'a.xml', 'merge');
                 INSERT INTO imported_crates (scope, id, name, source, origin, playlists_json, sort_order)
                    VALUES ('library', 'rekordbox:a.xml', 'a', 'rekordbox', 'a.xml', '[]', 0);",
            )
            .unwrap();
        let db = LibraryDb::open(&fixture.path).unwrap();
        assert_eq!(user_version(&db.conn).unwrap(), 3);
        let row: (String, i64, String, i64, i64) = db
            .conn
            .query_row(
                "SELECT title, rating, comments, (SELECT id FROM import_sources),
                    (SELECT COUNT(*) FROM import_tracks) FROM tracks",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .unwrap();
        // Nobody recorded who brought in older tracks, so no source owns them.
        assert_eq!(row, ("Kept".into(), 4, "note".into(), 7, 0));
        assert_eq!(db.load().unwrap().library.entries.len(), 1);
        let saved = fixture.dir.join("library.db.pre-v3").join("library.db");
        let saved = Connection::open_with_flags(saved, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(user_version(&saved).unwrap(), 2);
        let kept: String = saved
            .query_row("SELECT comments FROM tracks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, "note");
    }

    #[test]
    fn backup_verification_failure_leaves_v1_in_place() {
        let (fixture, conn) = V1Fixture::new();
        conn.execute_batch(
            "PRAGMA ignore_check_constraints = ON;
             INSERT INTO decks (deck) VALUES (2);
             PRAGMA ignore_check_constraints = OFF;",
        )
        .unwrap();

        let error = LibraryDb::open(&fixture.path).err().unwrap();
        assert!(error.contains("backup failed integrity check"), "{error}");
        assert_v1(&conn);
        assert!(!fixture.backup().exists());
        let deck: i64 = conn
            .query_row("SELECT deck FROM decks", [], |row| row.get(0))
            .unwrap();
        assert_eq!(deck, 2);
    }

    #[test]
    fn schema_failure_rolls_back_and_retains_v1_snapshot_for_retry() {
        let (fixture, conn) = V1Fixture::new();
        conn.execute_batch("CREATE TABLE import_sources (marker TEXT);")
            .unwrap();

        let error = LibraryDb::open(&fixture.path).err().unwrap();
        assert!(error.contains("apply schema v2"), "{error}");
        assert_v1(&conn);
        let first_backup = std::fs::read(fixture.backup()).unwrap();

        conn.execute_batch("DROP TABLE import_sources;").unwrap();
        let db = LibraryDb::open(&fixture.path).unwrap();
        assert_eq!(user_version(&db.conn).unwrap(), SCHEMA_VERSION);
        assert_eq!(std::fs::read(fixture.backup()).unwrap(), first_backup);
        assert!(fixture.dir.join("library.db.pre-v2-1/library.db").is_file());
    }
}
