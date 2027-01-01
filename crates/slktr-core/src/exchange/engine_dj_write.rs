//! Writes a new `Engine Library/Database2/m.db` for Engine DJ. It never changes an existing one.
//!
//! The database has schema version 2.18.0, the oldest of version 2: newer players upgrade an old
//! database, and old ones refuse a new one. Table, column, trigger and view names are those of
//! databases that Engine DJ made. The reader is [`super::engine_dj`].
//!
//! Paths start at the `Engine Library` folder, so a file of the drive is `../` and its path there.
//! Playlists are chains: each one names the next, and 0 ends the chain. Cues, loops and the grid
//! are packed values that count in samples.

use super::location::parse_entry;
use super::model::{CueKind, ExchangeTrack, LibraryExchange, TempoMarker};
use super::sqlite::CANCELLED;
use super::warning::{WarningKind, Warnings};
use super::xml::label;
use crate::track_meta::{MusicalKey, is_valid_bpm};
use flate2::Compression;
use flate2::write::ZlibEncoder;
use rusqlite::{Connection, OpenFlags, params};
use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const VERSION: (i64, i64, i64) = (2, 18, 0);
/// Engine DJ has 8 hot cues and 8 loops.
const SLOTS: usize = 8;
/// The reader accepts no other sample rates.
const RATES: std::ops::RangeInclusive<u32> = 8_000..=768_000;
/// Nothing in a track is further than this from its start, in seconds.
const MAX_SECONDS: f64 = 1.0e6;
/// The most markers of one grid.
const MAX_MARKERS: usize = 100_000;
/// Pad colors for marks that have none. A color of 0 would leave the pad dark.
const PAD_COLORS: [u32; SLOTS] = [
    0xE8_C5_1E, 0xF0_8A_1E, 0x1E_9E_F0, 0xC0_3A_E0, 0x3C_C8_4A, 0xE8_3C_3C, 0x1E_C8_C0, 0x8A_5A_F0,
];
const MAIN_CUE: &str = "Main cue";

/// What is known about the audio of a file. Cues, loops and the grid count in its samples.
pub(crate) struct Audio {
    pub sample_rate: u32,
    pub samples: u64,
    /// Kilobits for each second.
    pub bitrate: Option<u32>,
}

pub(crate) struct Written {
    pub uuid: String,
    pub tracks: usize,
    pub playlists: usize,
    pub warnings: Warnings,
}

const SCHEMA: &str = "
CREATE TABLE Information (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    uuid TEXT,
    schemaVersionMajor INTEGER,
    schemaVersionMinor INTEGER,
    schemaVersionPatch INTEGER,
    currentPlayedIndiciator INTEGER,
    lastRekordBoxLibraryImportReadCounter INTEGER
);
CREATE TABLE Track (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    playOrder INTEGER,
    length INTEGER,
    bpm INTEGER,
    year INTEGER,
    path TEXT,
    filename TEXT,
    bitrate INTEGER,
    bpmAnalyzed REAL,
    albumArtId INTEGER,
    fileBytes INTEGER,
    title TEXT,
    artist TEXT,
    album TEXT,
    genre TEXT,
    comment TEXT,
    label TEXT,
    composer TEXT,
    remixer TEXT,
    key INTEGER,
    rating INTEGER,
    albumArt TEXT,
    timeLastPlayed DATETIME,
    isPlayed BOOLEAN,
    fileType TEXT,
    isAnalyzed BOOLEAN,
    dateCreated DATETIME,
    dateAdded DATETIME,
    isAvailable BOOLEAN,
    isMetadataOfPackedTrackChanged BOOLEAN,
    isPerfomanceDataOfPackedTrackChanged BOOLEAN,
    playedIndicator INTEGER,
    isMetadataImported BOOLEAN,
    pdbImportKey INTEGER,
    streamingSource TEXT,
    uri TEXT,
    isBeatGridLocked BOOLEAN,
    originDatabaseUuid TEXT,
    originTrackId INTEGER,
    trackData BLOB,
    overviewWaveFormData BLOB,
    beatData BLOB,
    quickCues BLOB,
    loops BLOB,
    thirdPartySourceId INTEGER,
    streamingFlags INTEGER,
    explicitLyrics BOOLEAN,
    CONSTRAINT C_originDatabaseUuid_originTrackId UNIQUE (originDatabaseUuid, originTrackId),
    CONSTRAINT C_path UNIQUE (path),
    FOREIGN KEY (albumArtId) REFERENCES AlbumArt (id) ON DELETE RESTRICT
);
CREATE TABLE ChangeLog (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    trackId INTEGER,
    FOREIGN KEY (trackId) REFERENCES Track (id) ON DELETE SET NULL
);
CREATE TABLE AlbumArt (id INTEGER PRIMARY KEY AUTOINCREMENT, hash TEXT, albumArt BLOB);
CREATE TABLE Pack (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    packId TEXT,
    changeLogDatabaseUuid TEXT,
    changeLogId INTEGER
);
CREATE TABLE PlaylistEntity (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    listId INTEGER,
    trackId INTEGER,
    databaseUuid TEXT,
    nextEntityId INTEGER,
    membershipReference INTEGER,
    CONSTRAINT C_NAME_UNIQUE_FOR_LIST UNIQUE (listId, databaseUuid, trackId),
    FOREIGN KEY (listId) REFERENCES Playlist (id) ON DELETE CASCADE
);
CREATE TABLE Playlist (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT,
    parentListId INTEGER,
    isPersisted BOOLEAN,
    nextListId INTEGER,
    lastEditTime DATETIME,
    isExplicitlyExported BOOLEAN,
    CONSTRAINT C_NAME_UNIQUE_FOR_PARENT UNIQUE (title, parentListId),
    CONSTRAINT C_NEXT_LIST_ID_UNIQUE_FOR_PARENT UNIQUE (parentListId, nextListId)
);
CREATE TABLE PreparelistEntity (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    trackId INTEGER,
    trackNumber INTEGER,
    FOREIGN KEY (trackId) REFERENCES Track (id) ON DELETE CASCADE
);

CREATE INDEX index_Track_filename ON Track (filename);
CREATE INDEX index_Track_albumArtId ON Track (albumArtId);
CREATE INDEX index_Track_uri ON Track (uri);
CREATE INDEX index_AlbumArt_hash ON AlbumArt (hash);
CREATE INDEX index_PreparelistEntity_trackId ON PreparelistEntity (trackId);

CREATE TRIGGER trigger_after_insert_Track_check_id AFTER INSERT ON Track
WHEN NEW.id <= (SELECT seq FROM sqlite_sequence WHERE name = 'Track')
BEGIN
    SELECT RAISE(ABORT, 'Recycling deleted track id''s are not allowed');
END;
CREATE TRIGGER trigger_after_update_Track_check_Id BEFORE UPDATE ON Track
WHEN NEW.id <> OLD.id
BEGIN
    SELECT RAISE(ABORT, 'Changing track id''s are not allowed');
END;
CREATE TRIGGER trigger_after_insert_Track_fix_origin AFTER INSERT ON Track
WHEN IFNULL(NEW.originTrackId, 0) = 0 OR IFNULL(NEW.originDatabaseUuid, '') = ''
BEGIN
    UPDATE Track SET originTrackId = NEW.id,
        originDatabaseUuid = (SELECT uuid FROM Information)
    WHERE Track.id = NEW.id;
END;
CREATE TRIGGER trigger_after_update_Track_fix_origin AFTER UPDATE ON Track
WHEN IFNULL(NEW.originTrackId, 0) = 0 OR IFNULL(NEW.originDatabaseUuid, '') = ''
BEGIN
    UPDATE Track SET originTrackId = NEW.id,
        originDatabaseUuid = (SELECT uuid FROM Information)
    WHERE Track.id = NEW.id;
END;
CREATE TRIGGER trigger_after_update_Track AFTER UPDATE ON Track FOR EACH ROW
BEGIN
    INSERT INTO ChangeLog (trackId) VALUES (NEW.id);
END;

CREATE TRIGGER trigger_before_insert_List BEFORE INSERT ON Playlist FOR EACH ROW
BEGIN
    UPDATE Playlist SET nextListId = -(1 + nextListId)
    WHERE nextListId = NEW.nextListId AND parentListId = NEW.parentListId;
END;
CREATE TRIGGER trigger_after_insert_List AFTER INSERT ON Playlist FOR EACH ROW
BEGIN
    UPDATE Playlist SET nextListId = NEW.id
    WHERE nextListId = -(1 + NEW.nextListId) AND parentListId = NEW.parentListId;
END;
CREATE TRIGGER trigger_after_delete_List AFTER DELETE ON Playlist FOR EACH ROW
BEGIN
    UPDATE Playlist SET nextListId = OLD.nextListId WHERE nextListId = OLD.id;
    DELETE FROM Playlist WHERE parentListId = OLD.id;
END;
CREATE TRIGGER trigger_after_update_isPersistParent AFTER UPDATE ON Playlist
WHEN (old.isPersisted = 0 AND new.isPersisted = 1)
    OR (old.parentListId != new.parentListId AND new.isPersisted = 1)
BEGIN
    UPDATE Playlist SET isPersisted = 1
    WHERE id IN (SELECT parentListId FROM PlaylistAllParent WHERE id = new.id);
END;
CREATE TRIGGER trigger_after_update_isPersistChild AFTER UPDATE ON Playlist
WHEN old.isPersisted = 1 AND new.isPersisted = 0
BEGIN
    UPDATE Playlist SET isPersisted = 0
    WHERE id IN (SELECT childListId FROM PlaylistAllChildren WHERE id = new.id);
END;
CREATE TRIGGER trigger_after_insert_isPersist AFTER INSERT ON Playlist
WHEN new.isPersisted = 1
BEGIN
    UPDATE Playlist SET isPersisted = 1
    WHERE id IN (SELECT parentListId FROM PlaylistAllParent WHERE id = new.id);
END;
CREATE TRIGGER trigger_before_delete_PlaylistEntity BEFORE DELETE ON PlaylistEntity
WHEN OLD.trackId > 0
BEGIN
    UPDATE PlaylistEntity SET nextEntityId = OLD.nextEntityId
    WHERE nextEntityId = OLD.id AND listId = OLD.listId;
END;

CREATE VIEW PlaylistPath AS
WITH RECURSIVE
    step AS (
        SELECT id AS leaf, parentListId AS up, title AS part, 1 AS level FROM Playlist
        UNION ALL
        SELECT s.leaf, p.parentListId, p.title, s.level + 1
        FROM Playlist p JOIN step s ON s.up = p.id
        ORDER BY level DESC
    ),
    from_end AS (
        SELECT id, nextListId, 1 AS place FROM Playlist WHERE nextListId = 0
        UNION ALL
        SELECT p.id, p.nextListId, e.place + 1
        FROM Playlist p INNER JOIN from_end e ON p.nextListId = e.id
    ),
    joined AS (
        SELECT leaf AS id, GROUP_CONCAT(part, ';') || ';' AS path
        FROM (SELECT leaf, part FROM step ORDER BY level DESC)
        GROUP BY leaf
    )
SELECT id, path,
    ROW_NUMBER() OVER (
        ORDER BY (SELECT COUNT(*) FROM step WHERE leaf = list.id) DESC,
            (SELECT place FROM from_end e WHERE e.id = list.id) ASC
    ) AS position
FROM Playlist list LEFT JOIN joined USING (id);
CREATE VIEW PlaylistAllParent AS
WITH above AS (
    SELECT id, parentListId FROM Playlist
    UNION ALL
    SELECT a.id, p.parentListId FROM Playlist p INNER JOIN above a ON a.parentListId = p.id
)
SELECT * FROM above;
CREATE VIEW PlaylistAllChildren AS
WITH below AS (
    SELECT id, id AS childListId FROM Playlist
    UNION ALL
    SELECT b.id, p.id FROM Playlist p INNER JOIN below b ON b.childListId = p.parentListId
)
SELECT * FROM below WHERE id <> childListId;

CREATE VIEW PerformanceData AS
SELECT id AS trackId, isAnalyzed, trackData, overviewWaveFormData, beatData, quickCues, loops,
    thirdPartySourceId
FROM Track;
CREATE TRIGGER trigger_instead_insert_PerformanceData
INSTEAD OF INSERT ON PerformanceData FOR EACH ROW
BEGIN
    UPDATE Track SET isAnalyzed = NEW.isAnalyzed, trackData = NEW.trackData,
        overviewWaveFormData = NEW.overviewWaveFormData, beatData = NEW.beatData,
        quickCues = NEW.quickCues, loops = NEW.loops,
        thirdPartySourceId = NEW.thirdPartySourceId
    WHERE Track.id = NEW.trackId;
END;
CREATE TRIGGER trigger_instead_delete_PerformanceData
INSTEAD OF DELETE ON PerformanceData FOR EACH ROW
BEGIN
    UPDATE Track SET isAnalyzed = NULL, trackData = NULL, overviewWaveFormData = NULL,
        beatData = NULL, quickCues = NULL, loops = NULL, thirdPartySourceId = NULL
    WHERE Track.id = OLD.trackId;
END;
";

/// The columns of `PerformanceData` that each have a trigger of their own.
const PERFORMANCE: [&str; 7] = [
    "isAnalyzed",
    "trackData",
    "overviewWaveFormData",
    "beatData",
    "quickCues",
    "loops",
    "thirdPartySourceId",
];

fn schema() -> String {
    let mut sql = SCHEMA.to_owned();
    for column in PERFORMANCE {
        sql += &format!(
            "CREATE TRIGGER trigger_instead_update_{column}_PerformanceData
             INSTEAD OF UPDATE OF {column} ON PerformanceData FOR EACH ROW
             BEGIN
                 UPDATE Track SET {column} = NEW.{column} WHERE Track.id = NEW.trackId;
             END;\n"
        );
    }
    sql
}

/// `tracks[i]` is the path of `exchange.tracks[i]` on the drive, relative to the root of the drive,
/// with `/`, or `None` for a track that is left out, with its playlist entries. `sizes[i]` is its
/// size in bytes and `audio[i]` what is known about its audio.
///
/// Creates `file`, which must not exist yet. A failure or a cancel removes it.
pub(crate) fn write(
    exchange: &LibraryExchange,
    tracks: &[Option<String>],
    sizes: &[u64],
    audio: &[Option<Audio>],
    file: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<Written, String> {
    let count = exchange.tracks.len();
    if [tracks.len(), sizes.len(), audio.len()] != [count; 3] {
        return Err("The lists for the Engine DJ export do not fit together.".into());
    }
    if cancelled() {
        return Err(CANCELLED.into());
    }
    // SQLite would take a journal that lies there for its own.
    for suffix in ["-journal", "-wal", "-shm"] {
        let mut name = file.as_os_str().to_owned();
        name.push(suffix);
        if Path::new(&name).exists() {
            return Err("There is already an Engine DJ database in this place.".into());
        }
    }
    std::fs::File::create_new(file)
        .map_err(|error| format!("Could not make the Engine DJ database: {error}"))?;
    let written = fill(exchange, tracks, sizes, audio, file, cancelled);
    if written.is_err() {
        // The connection is closed by now.
        let _ = std::fs::remove_file(file);
        let mut journal = file.as_os_str().to_owned();
        journal.push("-journal");
        let _ = std::fs::remove_file(journal);
    }
    written
}

fn failed(error: rusqlite::Error) -> String {
    format!("Could not write the Engine DJ database: {error}")
}

fn fill(
    exchange: &LibraryExchange,
    tracks: &[Option<String>],
    sizes: &[u64],
    audio: &[Option<Audio>],
    file: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<Written, String> {
    let stop = || {
        if cancelled() {
            Err(CANCELLED.to_owned())
        } else {
            Ok(())
        }
    };
    let mut warnings = Warnings::default();
    let layout = lay_out(exchange, tracks, &mut warnings);
    let uuid = new_uuid();
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(file, flags).map_err(failed)?;
    connection
        .execute_batch("PRAGMA journal_mode = DELETE; BEGIN;")
        .map_err(failed)?;
    connection.execute_batch(&schema()).map_err(failed)?;
    let (major, minor, patch) = VERSION;
    connection
        .execute(
            "INSERT INTO Information (uuid, schemaVersionMajor, schemaVersionMinor,
                 schemaVersionPatch, currentPlayedIndiciator) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![uuid, major, minor, patch, random() as i64],
        )
        .map_err(failed)?;
    // The row that tracks without a picture point to.
    connection
        .execute("INSERT INTO AlbumArt VALUES (1, NULL, NULL)", [])
        .map_err(failed)?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64);
    let mut insert = connection
        .prepare(
            "INSERT INTO Track (id, length, bpm, path, filename, bitrate, bpmAnalyzed, albumArtId,
                 fileBytes, title, artist, album, genre, comment, key, rating, isPlayed, fileType,
                 isAnalyzed, dateAdded, isAvailable, isMetadataOfPackedTrackChanged,
                 isPerfomanceDataOfPackedTrackChanged, isMetadataImported, pdbImportKey,
                 isBeatGridLocked, originDatabaseUuid, originTrackId, trackData, beatData,
                 quickCues, loops, streamingFlags, explicitLyrics)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 0, ?16,
                 ?17, ?18, 1, 0, 0, 1, 0, 0, ?19, ?1, ?20, ?21, ?22, ?23, 0, 0)",
        )
        .map_err(failed)?;
    for (row, (index, path)) in layout.rows.iter().enumerate() {
        stop()?;
        let track = &exchange.tracks[*index];
        let audio = audio[*index].as_ref().filter(|audio| usable_audio(audio));
        track.warn_slktr_only(&mut warnings);
        let mut text = |value: &Option<String>| {
            let value = value.as_deref()?;
            let (clean, removed) = clean(value);
            if removed {
                warnings.add(WarningKind::RemovedCharacters, clean.clone());
            }
            Some(clean).filter(|clean| !clean.is_empty())
        };
        let [title, artist, album, genre, comment] = [
            &track.title,
            &track.artist,
            &track.album,
            &track.genre,
            &track.comments,
        ]
        .map(&mut text);
        let bpm = tempo(track, &mut warnings);
        let rating = match track.rating {
            Some(stars @ 0..=5) => i64::from(stars) * 20,
            None => 0,
            Some(_) => {
                warnings.add(WarningKind::InvalidRating, label(track));
                0
            }
        };
        if track.color.is_some() {
            warnings.add(WarningKind::NotInFormat, "color");
        }
        let key = track.key.map(key_number);
        let packed = match audio {
            Some(audio) => {
                let rate = f64::from(audio.sample_rate);
                let marks = marks(track, audio, &mut warnings);
                let points = grid(track, audio, &mut warnings);
                Some((
                    track_data(audio, key.unwrap_or(0)),
                    beat_data(audio, &points),
                    quick_cues(&marks, rate),
                    loops(&marks, rate),
                    !points.is_empty(),
                ))
            }
            None => {
                // Without the sample rate, no time can be written.
                for (lost, name) in [
                    (!track.cues.is_empty(), "cues"),
                    (!track.loops.is_empty(), "loops"),
                    (!track.tempo.is_empty(), "beat grid"),
                ] {
                    if lost {
                        warnings.add(WarningKind::NotInFormat, name);
                    }
                }
                None
            }
        };
        let filename = path.rsplit('/').next().unwrap_or_default();
        let extension = filename
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase());
        insert
            .execute(params![
                row as i64 + 1,
                length(track, audio),
                bpm.map(|bpm| bpm.round() as i64),
                path,
                filename,
                audio.and_then(|audio| audio.bitrate),
                bpm,
                i64::try_from(sizes[*index]).unwrap_or(i64::MAX),
                title,
                artist,
                album,
                genre,
                comment,
                key,
                rating,
                extension,
                // Only a grid from here keeps a player from making its own.
                packed.as_ref().is_some_and(|packed| packed.4),
                now,
                uuid,
                packed.as_ref().map(|packed| &packed.0),
                packed.as_ref().map(|packed| &packed.1),
                packed.as_ref().map(|packed| &packed.2),
                packed.as_ref().map(|packed| &packed.3),
            ])
            .map_err(failed)?;
    }
    drop(insert);

    // Siblings are added in their order, each as the last one. The triggers link them.
    let mut list_insert = connection
        .prepare(
            "INSERT INTO Playlist (id, title, parentListId, isPersisted, nextListId, lastEditTime,
                 isExplicitlyExported) VALUES (?1, ?2, ?3, 1, 0, datetime('now'), 1)",
        )
        .map_err(failed)?;
    let mut entry_insert = connection
        .prepare(
            "INSERT INTO PlaylistEntity (id, listId, trackId, databaseUuid, nextEntityId,
                 membershipReference) VALUES (?1, ?2, ?3, ?4, ?5, 0)",
        )
        .map_err(failed)?;
    let mut entry = 0i64;
    for (index, list) in layout.lists.iter().enumerate() {
        stop()?;
        let id = index as i64 + 1;
        let parent = list.parent.map_or(0, |parent| parent as i64 + 1);
        list_insert
            .execute(params![id, list.title, parent])
            .map_err(failed)?;
        for (at, row) in list.rows.iter().enumerate() {
            if at % 256 == 255 {
                stop()?;
            }
            entry += 1;
            let next = if at + 1 < list.rows.len() {
                entry + 1
            } else {
                0
            };
            entry_insert
                .execute(params![entry, id, *row as i64 + 1, uuid, next])
                .map_err(failed)?;
        }
    }
    drop(list_insert);
    drop(entry_insert);
    stop()?;
    connection.execute_batch("COMMIT;").map_err(failed)?;
    let sound: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(failed)?;
    if sound != "ok" {
        return Err(format!("The new Engine DJ database is damaged: {sound}"));
    }
    connection.close().map_err(|(_, error)| failed(error))?;
    Ok(Written {
        uuid,
        tracks: layout.rows.len(),
        playlists: layout.lists.len(),
        warnings,
    })
}

// ── What goes where ───────────────────────────────────────────────────────────────────────

/// What the database is meant to hold, the same for writing and checking.
struct Layout {
    /// The position in the exchange and the stored path of each track, in the order of their IDs.
    rows: Vec<(usize, String)>,
    /// Each folder comes before what is in it.
    lists: Vec<List>,
}

struct List {
    depth: usize,
    /// A position in [`Layout::lists`]. `None` is at the top.
    parent: Option<usize>,
    title: String,
    /// Positions in [`Layout::rows`].
    rows: Vec<usize>,
}

fn lay_out(
    exchange: &LibraryExchange,
    tracks: &[Option<String>],
    warnings: &mut Warnings,
) -> Layout {
    let mut rows = Vec::new();
    let mut by_path: HashMap<&str, usize> = HashMap::new();
    let row_of: Vec<Option<usize>> = tracks
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let path = path.as_deref()?;
            if !usable_path(path) {
                warnings.add(WarningKind::UnwritablePath, label(&exchange.tracks[index]));
                return None;
            }
            // One file is one track.
            Some(*by_path.entry(path).or_insert_with(|| {
                rows.push((index, format!("../{path}")));
                rows.len() - 1
            }))
        })
        .collect();

    let mut lists: Vec<List> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut taken: HashSet<(Option<usize>, String)> = HashSet::new();
    for (depth, playlist) in exchange.walk_playlists() {
        open.truncate(depth);
        let parent = open.last().copied();
        let (name, removed) = clean(&playlist.name);
        if removed {
            warnings.add(WarningKind::RemovedCharacters, name.clone());
        }
        // Engine DJ joins the names of a path with `;`.
        let wanted = match name.replace(';', ",") {
            empty if empty.is_empty() => "Untitled".to_owned(),
            wanted => wanted,
        };
        let mut title = wanted.clone();
        let mut number = 1;
        while !taken.insert((parent, title.clone())) {
            number += 1;
            title = format!("{wanted} ({number})");
        }
        if title != playlist.name {
            warnings.add(WarningKind::RenamedPlaylist, title.clone());
        }
        let mut members = Vec::new();
        let mut seen = HashSet::new();
        for row in playlist
            .tracks
            .iter()
            .filter_map(|&index| row_of.get(index).copied().flatten())
        {
            // A list holds a track once.
            if seen.insert(row) {
                members.push(row);
            } else {
                warnings.add(WarningKind::NotInFormat, "repeated playlist tracks");
            }
        }
        open.push(lists.len());
        lists.push(List {
            depth,
            parent,
            title,
            rows: members,
        });
    }
    Layout { rows, lists }
}

fn usable_path(path: &str) -> bool {
    !path
        .chars()
        .any(|c| c.is_control() || "\\:*?\"<>|".contains(c))
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// Without control characters, and whether there were any.
fn clean(text: &str) -> (String, bool) {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    let removed = clean.len() != text.len();
    (clean, removed)
}

fn usable_audio(audio: &Audio) -> bool {
    RATES.contains(&audio.sample_rate)
        && audio.samples > 0
        && audio.samples as f64 / f64::from(audio.sample_rate) <= MAX_SECONDS
}

/// Whole seconds.
fn length(track: &ExchangeTrack, audio: Option<&Audio>) -> Option<i64> {
    track
        .duration
        .filter(|seconds| *seconds > 0.0 && *seconds <= MAX_SECONDS)
        .or_else(|| audio.map(|audio| audio.samples as f64 / f64::from(audio.sample_rate)))
        .map(|seconds| seconds.round() as i64)
}

fn tempo(track: &ExchangeTrack, warnings: &mut Warnings) -> Option<f64> {
    match track.bpm {
        Some(bpm) if is_valid_bpm(bpm) => Some(bpm),
        Some(bpm) => {
            warnings.add(WarningKind::InvalidBpm, bpm.to_string());
            None
        }
        None => track
            .tempo
            .iter()
            .map(|marker| marker.bpm)
            .find(|bpm| is_valid_bpm(*bpm)),
    }
}

/// Engine DJ goes around the circle of fifths from C, each major key with its relative minor.
fn key_number(key: MusicalKey) -> i32 {
    // Seven semitones are one fifth, and doing it twice gives the start again.
    let major = if key.is_minor() {
        key.tonic() + 3
    } else {
        key.tonic()
    };
    i32::from(major % 12 * 7 % 12) * 2 + i32::from(key.is_minor())
}

// ── Marks and grid ────────────────────────────────────────────────────────────────────────

/// A hot cue or loop in its pad. Times are seconds.
struct Mark {
    start: f64,
    /// Only for a loop.
    end: f64,
    label: String,
    color: Option<u32>,
}

#[derive(Default)]
struct Marks {
    cues: [Option<Mark>; SLOTS],
    loops: [Option<Mark>; SLOTS],
    main: Option<f64>,
}

/// The label of a mark, short enough for its length byte.
fn mark_label(label: Option<&str>, warnings: &mut Warnings) -> String {
    let (mut text, removed) = clean(label.unwrap_or_default());
    if removed {
        warnings.add(WarningKind::RemovedCharacters, text.clone());
    }
    let mut end = text.len().min(usize::from(u8::MAX));
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.trim().to_owned()
}

/// Gives each mark a pad: its own one if it can, else a free one. A mark that gets none is counted.
fn place(
    pads: &mut [Option<Mark>; SLOTS],
    marks: Vec<(Option<u8>, Mark)>,
    track: &ExchangeTrack,
    warnings: &mut Warnings,
) {
    let mut moved = Vec::new();
    for (slot, mark) in marks {
        match slot.map(usize::from) {
            Some(slot) if slot < SLOTS && pads[slot].is_none() => pads[slot] = Some(mark),
            _ => moved.push((slot, mark)),
        }
    }
    for (slot, mark) in moved {
        match pads.iter_mut().find(|pad| pad.is_none()) {
            Some(pad) => {
                *pad = Some(mark);
                if slot.is_some() {
                    warnings.add(WarningKind::MovedSlot, label(track));
                }
            }
            None => warnings.add(WarningKind::MovedToMemory, label(track)),
        }
    }
}

fn marks(track: &ExchangeTrack, audio: &Audio, warnings: &mut Warnings) -> Marks {
    let end = audio.samples as f64 / f64::from(audio.sample_rate);
    let inside = |time: f64| (0.0..=end).contains(&time);
    let mut marks = Marks::default();
    let mut cues = Vec::new();
    for cue in &track.cues {
        if !inside(cue.position) {
            warnings.add(WarningKind::InvalidCue, label(track));
        } else if cue.kind != CueKind::Cue {
            warnings.add(WarningKind::CueType, label(track));
        } else if cue.slot.is_none()
            && marks.main.is_none()
            && cue.label.as_deref() == Some(MAIN_CUE)
        {
            marks.main = Some(cue.position);
        } else {
            let mark = Mark {
                start: cue.position,
                end: 0.0,
                label: mark_label(cue.label.as_deref(), warnings),
                color: cue.color,
            };
            cues.push((cue.slot, mark));
        }
    }
    place(&mut marks.cues, cues, track, warnings);
    let mut loops = Vec::new();
    for saved in &track.loops {
        // A length that was rounded to whole seconds can end a loop just after the last sample.
        let stop = saved.end.min(end);
        if !inside(saved.start) || !(saved.end <= end + 1.0 && stop > saved.start) {
            warnings.add(WarningKind::InvalidLoop, label(track));
            continue;
        }
        let mark = Mark {
            start: saved.start,
            end: stop,
            label: mark_label(saved.label.as_deref(), warnings),
            color: saved.color,
        };
        loops.push((saved.slot, mark));
    }
    place(&mut marks.loops, loops, track, warnings);
    marks
}

/// The grid as Engine DJ keeps it: a sample and a beat number for the first beat of a bar before
/// the track, for each change of tempo, and for a beat after the end.
fn grid(track: &ExchangeTrack, audio: &Audio, warnings: &mut Warnings) -> Vec<(f64, i64)> {
    let rate = f64::from(audio.sample_rate);
    let end = audio.samples as f64 / rate;
    let mut markers: Vec<&TempoMarker> = Vec::new();
    for marker in &track.tempo {
        let later = markers.last().is_none_or(|last| marker.start > last.start);
        if (0.0..=end).contains(&marker.start)
            && is_valid_bpm(marker.bpm)
            && later
            && markers.len() < MAX_MARKERS
        {
            markers.push(marker);
        } else {
            warnings.add(WarningKind::InvalidTempo, label(track));
        }
    }
    let Some((first, rest)) = markers.split_first() else {
        return Vec::new();
    };
    let interval = 60.0 / first.bpm;
    let into_bar = f64::from(first.beat_in_bar.clamp(1, 4) - 1);
    let bar_start = (first.start - into_bar * interval).rem_euclid(4.0 * interval);
    // Beat 0 starts a bar. Beat -4 is at or before the start of the track.
    let mut points = vec![(bar_start - 4.0 * interval, -4i64)];
    let (mut time, mut beat, mut interval) = (bar_start - 4.0 * interval, -4i64, interval);
    let mut exact = first.beats_per_bar == 4;
    for marker in rest {
        let beats = (marker.start - time) / interval;
        let whole = beats.round().max(1.0);
        if !is_valid_bpm(60.0 * whole / (marker.start - time)) {
            warnings.add(WarningKind::InvalidTempo, label(track));
            continue;
        }
        (time, beat, interval) = (marker.start, beat + whole as i64, 60.0 / marker.bpm);
        // Only whole beats fit between two points, and bars run on.
        exact &= (beats - whole).abs() < 0.01
            && marker.beats_per_bar == 4
            && beat.rem_euclid(4) + 1 == i64::from(marker.beat_in_bar);
        points.push((time, beat));
    }
    let left = ((end - time) / interval).floor().max(0.0) + 1.0;
    points.push((time + left * interval, beat + left as i64));
    if !exact {
        warnings.add(WarningKind::NotInFormat, "beat grid");
    }
    for point in &mut points {
        point.0 *= rate;
    }
    points
}

// ── Packed values ─────────────────────────────────────────────────────────────────────────

/// Four bytes with the size, then zlib data.
fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut packed = (bytes.len() as u32).to_be_bytes().to_vec();
    let mut encoder = ZlibEncoder::new(&mut packed, Compression::default());
    // Writing into memory cannot fail.
    let _ = encoder
        .write_all(bytes)
        .and_then(|()| encoder.finish().map(drop));
    packed
}

/// Sample rate, sample count, key and three loudness values, which are not known.
fn track_data(audio: &Audio, key: i32) -> Vec<u8> {
    let mut bytes = f64::from(audio.sample_rate).to_be_bytes().to_vec();
    bytes.extend((audio.samples as i64).to_be_bytes());
    bytes.extend(key.to_be_bytes());
    bytes.extend([0; 24]);
    pack(&bytes)
}

/// The grid of the analysis and the one that the DJ sees, here the same.
fn beat_data(audio: &Audio, points: &[(f64, i64)]) -> Vec<u8> {
    let mut bytes = f64::from(audio.sample_rate).to_be_bytes().to_vec();
    bytes.extend((audio.samples as f64).to_be_bytes());
    bytes.push(u8::from(!points.is_empty()));
    for _ in 0..2 {
        bytes.extend((points.len() as u64).to_be_bytes());
        for (at, (sample, beat)) in points.iter().enumerate() {
            let until = points.get(at + 1).map_or(0, |next| next.1 - beat);
            bytes.extend(sample.to_le_bytes());
            bytes.extend(beat.to_le_bytes());
            bytes.extend((until as i32).to_le_bytes());
            bytes.extend([0; 4]);
        }
    }
    // Databases from Engine DJ have these after the grids.
    bytes.extend([0; 9]);
    pack(&bytes)
}

fn push_name(bytes: &mut Vec<u8>, name: &str) {
    bytes.push(name.len() as u8);
    bytes.extend(name.as_bytes());
}

/// Opacity, red, green and blue. All 0 for a free pad.
fn color_of(mark: Option<&Mark>, pad: usize) -> [u8; 4] {
    mark.map_or([0; 4], |mark| {
        let color = mark.color.unwrap_or(PAD_COLORS[pad]);
        (0xFF00_0000 | color & 0xFF_FFFF).to_be_bytes()
    })
}

/// The hot cues and the main cue. A free pad is at -1.
fn quick_cues(marks: &Marks, rate: f64) -> Vec<u8> {
    let mut bytes = (SLOTS as u64).to_be_bytes().to_vec();
    for (pad, mark) in marks.cues.iter().enumerate() {
        let mark = mark.as_ref();
        push_name(&mut bytes, mark.map_or("", |mark| &mark.label));
        let sample = mark.map_or(-1.0, |mark| mark.start * rate);
        bytes.extend(sample.to_be_bytes());
        bytes.extend(color_of(mark, pad));
    }
    // The main cue, whether the DJ moved it, and where the analysis put it.
    let main = marks.main.map_or(0.0, |main| main * rate).to_be_bytes();
    bytes.extend(main);
    bytes.push(u8::from(marks.main.is_some()));
    bytes.extend(main);
    pack(&bytes)
}

/// Loops are the only value that is not compressed.
fn loops(marks: &Marks, rate: f64) -> Vec<u8> {
    let mut bytes = (SLOTS as u64).to_le_bytes().to_vec();
    for (pad, mark) in marks.loops.iter().enumerate() {
        let mark = mark.as_ref();
        push_name(&mut bytes, mark.map_or("", |mark| &mark.label));
        let [start, end] = mark.map_or([-1.0; 2], |mark| [mark.start * rate, mark.end * rate]);
        bytes.extend(start.to_le_bytes());
        bytes.extend(end.to_le_bytes());
        bytes.extend([u8::from(mark.is_some()); 2]);
        bytes.extend(color_of(mark, pad));
    }
    bytes
}

// ── Checking ──────────────────────────────────────────────────────────────────────────────

/// Reads `file` back through the reader and compares order and content with what was meant. `file`
/// must be at `<somewhere>/Engine Library/Database2/m.db`.
pub(crate) fn check(
    exchange: &LibraryExchange,
    tracks: &[Option<String>],
    file: &Path,
) -> Result<(), String> {
    let differs = |what: &str| {
        Err(format!(
            "The new Engine DJ database does not read back as written: {what}."
        ))
    };
    if tracks.len() != exchange.tracks.len() {
        return differs("number of tracks");
    }
    let layout = lay_out(exchange, tracks, &mut Warnings::default());
    let back = super::engine_dj::read(file, &|| false)?;
    if !back.complete || back.tracks.len() != layout.rows.len() {
        return differs("tracks");
    }
    let audio = stored_audio(file)?;
    let places: HashMap<&str, usize> = back
        .tracks
        .iter()
        .enumerate()
        .filter_map(|(place, track)| Some((track.external_id.as_deref()?, place)))
        .collect();
    let base = std::path::absolute(file).map_err(|error| error.to_string())?;
    let base = base
        .parent()
        .and_then(Path::parent)
        .ok_or("The Engine DJ database has no folder.")?;
    let mut place_of = Vec::with_capacity(layout.rows.len());
    for (row, (index, path)) in layout.rows.iter().enumerate() {
        let id = row as i64 + 1;
        let Some(&place) = places.get(id.to_string().as_str()) else {
            return differs("a track is missing");
        };
        place_of.push(place);
        let (found, meant) = (&back.tracks[place], &exchange.tracks[*index]);
        if parse_entry(path, base).ok().as_ref() != Some(&found.path) {
            return differs("path");
        }
        same_track(found, meant, audio.get(&id)).or_else(differs)?;
    }
    let found = back
        .walk_playlists()
        .into_iter()
        .map(|(depth, list)| (depth, list.name.as_str(), list.tracks.clone()));
    let meant = layout.lists.iter().map(|list| {
        let tracks = list.rows.iter().map(|&row| place_of[row]).collect();
        (list.depth, list.title.as_str(), tracks)
    });
    if !found.eq(meant) {
        return differs("playlists");
    }
    Ok(())
}

/// The audio that the database states for each track with packed values.
fn stored_audio(file: &Path) -> Result<HashMap<i64, Audio>, String> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(file, flags).map_err(failed)?;
    let mut statement = connection
        .prepare("SELECT id, trackData FROM Track WHERE trackData IS NOT NULL")
        .map_err(failed)?;
    let mut rows = statement.query([]).map_err(failed)?;
    let mut unpacker = super::engine_dj::Unpacker::default();
    let mut found = HashMap::new();
    while let Some(row) = rows.next().map_err(failed)? {
        let packed: Vec<u8> = row.get(1).map_err(failed)?;
        let bytes = unpacker.unpack(&packed, 4096).ok();
        let field = |at: usize| bytes.as_deref()?.get(at..at + 8)?.try_into().ok();
        let (Some(rate), Some(samples)) = (field(0), field(8)) else {
            return Err("The new Engine DJ database has a damaged value.".into());
        };
        let audio = Audio {
            sample_rate: f64::from_be_bytes(rate) as u32,
            samples: u64::from_be_bytes(samples),
            bitrate: None,
        };
        found.insert(row.get(0).map_err(failed)?, audio);
    }
    Ok(found)
}

/// What differs between a track that was read back and the one that was meant.
fn same_track(
    found: &ExchangeTrack,
    meant: &ExchangeTrack,
    audio: Option<&Audio>,
) -> Result<(), &'static str> {
    let text = |value: &Option<String>| {
        value
            .as_deref()
            .map(|value| clean(value).0)
            .filter(|value| !value.is_empty())
    };
    for (found, meant) in [
        (&found.title, &meant.title),
        (&found.artist, &meant.artist),
        (&found.album, &meant.album),
        (&found.genre, &meant.genre),
        (&found.comments, &meant.comments),
    ] {
        if *found != text(meant) {
            return Err("text");
        }
    }
    if found.key.map(key_number) != meant.key.map(key_number) {
        return Err("key");
    }
    if found.rating != meant.rating.filter(|stars| (1..=5).contains(stars)) {
        return Err("rating");
    }
    let mut ignored = Warnings::default();
    let close = |a: f64, b: f64| (a - b).abs() < 1.0e-6;
    match (found.bpm, tempo(meant, &mut ignored)) {
        (None, None) => {}
        (Some(a), Some(b)) if close(a, b) => {}
        _ => return Err("BPM"),
    }
    let Some(audio) = audio else {
        let empty = found.cues.is_empty() && found.loops.is_empty() && found.tempo.is_empty();
        return empty.then_some(()).ok_or("marks without audio");
    };
    let marks = marks(meant, audio, &mut ignored);
    let pads = |pads: &[Option<Mark>; SLOTS]| {
        pads.iter()
            .enumerate()
            .filter_map(|(pad, mark)| mark.as_ref().map(|mark| (pad, mark)))
            .map(|(pad, mark)| {
                let color = mark
                    .color
                    .map_or(PAD_COLORS[pad], |color| color & 0xFF_FFFF);
                let label = Some(mark.label.clone()).filter(|label| !label.is_empty());
                (Some(pad as u8), mark.start, mark.end, label, Some(color))
            })
            .collect::<Vec<_>>()
    };
    let mut cues = pads(&marks.cues);
    if let Some(main) = marks.main {
        cues.push((None, main, 0.0, Some(MAIN_CUE.into()), None));
    }
    let same_cues = cues.len() == found.cues.len()
        && cues.iter().zip(&found.cues).all(|(meant, cue)| {
            (cue.slot, &cue.label, cue.color) == (meant.0, &meant.3, meant.4)
                && close(cue.position, meant.1)
        });
    if !same_cues {
        return Err("cues");
    }
    let loops = pads(&marks.loops);
    let same_loops = loops.len() == found.loops.len()
        && loops.iter().zip(&found.loops).all(|(meant, saved)| {
            (saved.slot, &saved.label, saved.color) == (meant.0, &meant.3, meant.4)
                && close(saved.start, meant.1)
                && close(saved.end, meant.2)
        });
    if !same_loops {
        return Err("loops");
    }
    // The tempo between two points, without the changes that the reader does not see.
    let rate = f64::from(audio.sample_rate);
    let points = grid(meant, audio, &mut ignored);
    let mut tempos: Vec<f64> = points
        .windows(2)
        .map(|pair| 60.0 * rate * (pair[1].1 - pair[0].1) as f64 / (pair[1].0 - pair[0].0))
        .collect();
    tempos.dedup_by(|next, last| (*next - *last).abs() < 0.0005);
    if tempos.len() != found.tempo.len()
        || !tempos
            .iter()
            .zip(&found.tempo)
            .all(|(a, b)| close(*a, b.bpm))
    {
        return Err("beat grid");
    }
    if let (Some(point), Some(marker)) = (points.first(), found.tempo.first()) {
        let beats = (marker.start - point.0 / rate) * marker.bpm / 60.0;
        if (beats - beats.round()).abs() > 1.0e-6 {
            return Err("start of the beat grid");
        }
    }
    Ok(())
}

// ── Identity ──────────────────────────────────────────────────────────────────────────────

/// A number that differs each time. The seed of the standard hasher is random.
fn random() -> u64 {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    if let Ok(time) = SystemTime::now().duration_since(UNIX_EPOCH) {
        hasher.write_u128(time.as_nanos());
    }
    hasher.finish()
}

/// A random (version 4) UUID.
fn new_uuid() -> String {
    let mut value = u128::from(random()) << 64 | u128::from(random());
    value = value & !(0xF << 76) | 0x4 << 76;
    value = value & !(0x3 << 62) | 0x2 << 62;
    let hex = format!("{value:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}
