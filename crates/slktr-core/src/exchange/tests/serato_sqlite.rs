//! Made-up Serato databases, cut down to the tables and columns that are read.

use super::super::serato_sqlite::read_in;
use super::super::*;
use super::{TempDir, slashes};
use crate::track_meta::MusicalKey;
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const SCHEMA: &str = "
CREATE TABLE space (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE container (id INTEGER PRIMARY KEY, parent_id INTEGER, name TEXT NOT NULL,
    type INTEGER, list_order INTEGER NOT NULL, space_id INTEGER);
CREATE TABLE smart_crate_rules (container_id INTEGER PRIMARY KEY, rules TEXT);
CREATE TABLE location (id INTEGER PRIMARY KEY, path TEXT);
CREATE TABLE connection (location_id INTEGER PRIMARY KEY, database_uri TEXT NOT NULL);
CREATE TABLE location_container (id INTEGER PRIMARY KEY, container_id INTEGER, location_id INTEGER);
CREATE TABLE container_asset (id INTEGER PRIMARY KEY, asset_id INTEGER,
    location_container_id INTEGER, list_order INTEGER);
CREATE TABLE space_asset (id INTEGER PRIMARY KEY, asset_id INTEGER, space_id INTEGER);
CREATE TABLE asset (id INTEGER PRIMARY KEY, location_id INTEGER, portable_id TEXT,
    name TEXT, artist TEXT, album TEXT, genre TEXT, comments TEXT, key TEXT, bpm REAL,
    length_ms INTEGER, length_sec INTEGER, rating REAL, color INTEGER, composer TEXT,
    grouping TEXT, remixer TEXT, label TEXT, year TEXT, track_number TEXT);
";

/// Space 1 is the library, space 2 the Prepare list and space 3 another program's.
const DATA: &str = r"
INSERT INTO space VALUES (1, 'Serato Library'), (2, 'Prepare'), (3, 'iTunes');
INSERT INTO location (id) VALUES (1), (2), (3), (4);
INSERT INTO connection VALUES
    (1, 'C:\Users\dj\AppData\Local\Serato\Library\root.sqlite'),
    (2, 'E:/_Serato_/Library/location.sqlite'),
    (3, '/Volumes/STICK/_Serato_/Library/location.sqlite'),
    (4, 'C:\Users\dj\AppData\Local\Serato\Library\spotify.sqlite');
INSERT INTO container VALUES
    (0, NULL, 'root', 0, 0, NULL),
    (1, 0, 'Serato Library root', 0, 0, 1),
    (2, 0, 'Prepare root', 0, 0, 2),
    (3, 2, 'Prepare', 1, 0, 2),
    (10, 1, 'Zulu', 1, 1, 1),
    (11, 1, 'Sets', 1, 2, 1),
    (12, 11, 'Warm up', 1, 1, 1),
    (13, 1, 'Rules', 1, 3, 1);
INSERT INTO smart_crate_rules VALUES (13, '{}');
INSERT INTO asset (id, location_id, portable_id, name, artist, album, genre, comments, key,
    bpm, length_ms, rating, color, composer) VALUES
    (1, 1, 'Users/dj/Music/Río #1.mp3', 'One', 'A', 'B', 'Dub', 'C', 'Am', 140.0, 245500,
        0.8, 255, 'Someone'),
    (2, 2, 'Sets/two.flac', 'Two', '', '', '', '', '', 0, NULL, 0, NULL, ''),
    (3, 3, 'Contents/日本.aiff', 'Three', '', '', '', '', 'nonsense', 999, NULL, 0.5, 0, ''),
    (4, 4, 'streaming://spotify/abc', 'Online', '', '', '', '', '', NULL, NULL, NULL, NULL, ''),
    (5, 1, 'Users/dj/Music/itunes only.mp3', 'Other', '', '', '', '', '', NULL, NULL, NULL,
        NULL, '');
INSERT INTO space_asset (asset_id, space_id) VALUES (1, 1), (2, 1), (3, 1), (4, 1), (5, 3),
    (1, 2);
INSERT INTO location_container VALUES (100, 10, 1), (101, 12, 1), (102, 12, 2), (103, 3, 1),
    (104, 13, 1);
INSERT INTO container_asset (asset_id, location_container_id, list_order) VALUES
    (3, 100, 1), (2, 102, 2), (1, 101, 1), (4, 101, 3), (1, 101, 3), (1, 103, 1), (1, 104, 1);
";

/// A database in its own folder, and another folder for the private copies.
struct Library {
    source: TempDir,
    temp: TempDir,
    database: PathBuf,
}

impl Library {
    fn new(version: u32, change: &str) -> Self {
        let source = TempDir::new();
        let database = source.0.join("master.sqlite");
        let connection = Connection::open(&database).unwrap();
        connection
            .execute_batch("PRAGMA journal_mode = WAL;")
            .unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection.execute_batch(DATA).unwrap();
        connection.execute_batch(change).unwrap();
        connection
            .pragma_update(None, "user_version", version)
            .unwrap();
        if version == 203 {
            // Serato 5 has indexes in an order that only Serato can compare. None of them is
            // built here: the schema is changed to name it.
            connection
                .execute_batch(
                    "CREATE INDEX asset__name ON asset (name COLLATE NOCASE);
                     CREATE INDEX container__name ON container (name COLLATE NOCASE);
                     PRAGMA writable_schema = ON;
                     UPDATE sqlite_master
                         SET sql = replace(sql, 'NOCASE', 'serato_asset_string_comparator')
                         WHERE type = 'index' AND sql IS NOT NULL;",
                )
                .unwrap();
        }
        drop(connection);
        assert_eq!(source.names(), ["master.sqlite"], "closed cleanly");
        Self {
            source,
            temp: TempDir::new(),
            database,
        }
    }

    /// Reads, and checks that the source folder is as before and that no copy stays.
    fn read_cancelled(&self, cancelled: &dyn Fn() -> bool) -> Result<LibraryExchange, String> {
        let before = contents(&self.source.0);
        let result = read_in(&self.database, &self.temp.0, cancelled);
        assert_eq!(contents(&self.source.0), before, "the source changed");
        assert!(self.temp.names().is_empty(), "{:?}", self.temp.names());
        result
    }

    fn read(&self) -> Result<LibraryExchange, String> {
        self.read_cancelled(&|| false)
    }

    fn error(&self) -> String {
        self.read().unwrap_err()
    }
}

fn contents(folder: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let modified = path.metadata().unwrap().modified().unwrap();
            let bytes = std::fs::read(&path).unwrap();
            (path, (bytes, modified))
        })
        .collect()
}

fn names(exchange: &LibraryExchange) -> Vec<(usize, &str, bool, Vec<usize>)> {
    exchange
        .walk_playlists()
        .into_iter()
        .map(|(depth, p)| (depth, p.name.as_str(), p.is_folder, p.tracks.clone()))
        .collect()
}

#[test]
fn serato_4_and_5_libraries_read_the_same() {
    for (version, program) in [(202, "4"), (203, "5")] {
        let library = Library::new(version, "");
        let exchange = library.read().unwrap();
        assert!(exchange.complete, "{:?}", exchange.warnings);
        assert_eq!(exchange.format, ExchangeFormat::SeratoSqlite);
        assert_eq!(exchange.source.vendor_version.as_deref(), Some(program));
        assert_eq!(exchange.tracks.len(), 3, "no stream and no other space");
        assert!(exchange.tracks.iter().all(|track| track.marks_unread));

        let boot = if cfg!(windows) {
            slashes(&library.database)[..2].to_owned()
        } else {
            String::new()
        };
        let paths: Vec<String> = exchange.tracks.iter().map(|t| slashes(&t.path)).collect();
        assert_eq!(
            paths,
            [
                format!("{boot}/Users/dj/Music/Río #1.mp3"),
                "E:/Sets/two.flac".into(),
                "/Volumes/STICK/Contents/日本.aiff".into(),
            ]
        );
        let one = &exchange.tracks[0];
        assert_eq!(one.external_id.as_deref(), Some("1"));
        assert_eq!(one.title.as_deref(), Some("One"));
        assert_eq!(one.artist.as_deref(), Some("A"));
        assert_eq!(one.album.as_deref(), Some("B"));
        assert_eq!(one.genre.as_deref(), Some("Dub"));
        assert_eq!(one.comments.as_deref(), Some("C"));
        assert_eq!(one.key, MusicalKey::parse("Am"));
        assert_eq!(
            (one.bpm, one.duration, one.rating, one.color),
            (Some(140.0), Some(245.5), Some(4), None)
        );
        let three = &exchange.tracks[2];
        assert_eq!((three.bpm, three.rating, three.key), (None, None, None));
        assert_eq!(exchange.tracks[1].artist, None);

        assert_eq!(
            names(&exchange),
            [
                (0, "Zulu", false, vec![2]),
                (0, "Sets", true, vec![]),
                // Two drives, one order. The stream is left out and the repeat stays.
                (1, "Warm up", false, vec![0, 1, 0]),
            ]
        );
        let warnings = &exchange.warnings;
        for (kind, count) in [
            (WarningKind::Stream, 1),
            (WarningKind::SmartCrate, 1),
            (WarningKind::UnknownKey, 1),
            (WarningKind::InvalidBpm, 1),
            (WarningKind::InvalidRating, 1),
            // The color and the composer.
            (WarningKind::UnsupportedField, 2),
        ] {
            assert_eq!(warnings.count(kind), count, "{kind:?}");
        }
    }
}

#[test]
fn a_mac_library_starts_at_the_root() {
    let library = Library::new(
        202,
        "UPDATE connection SET database_uri =
             '/Users/dj/Library/Application Support/Serato/Library/root.sqlite'
         WHERE location_id = 1;",
    );
    let exchange = library.read().unwrap();
    assert_eq!(
        slashes(&exchange.tracks[0].path),
        "/Users/dj/Music/Río #1.mp3"
    );
}

#[test]
fn anything_that_may_be_missing_makes_the_read_incomplete() {
    use WarningKind::*;
    for (change, kind, tracks) in [
        // A drive that no store is open for.
        (
            "DELETE FROM connection WHERE location_id = 2",
            DamagedRecord,
            2,
        ),
        (
            "UPDATE connection SET database_uri = 'D:/else.db' WHERE location_id = 2",
            UnsupportedLocation,
            2,
        ),
        (
            "UPDATE asset SET portable_id = '' WHERE id = 2",
            UnsupportedLocation,
            2,
        ),
        (
            "UPDATE asset SET portable_id = x'00' WHERE id = 2",
            DamagedText,
            2,
        ),
        (
            "UPDATE asset SET name = CAST(x'ff' AS TEXT) WHERE id = 2",
            DamagedText,
            3,
        ),
        (
            "INSERT INTO container_asset (asset_id, location_container_id, list_order)
             VALUES (99, 100, 9)",
            UnknownPlaylistTrack,
            3,
        ),
        (
            "INSERT INTO container_asset (asset_id, location_container_id, list_order)
             VALUES (1, 999, 9)",
            DamagedRecord,
            3,
        ),
        (
            "DELETE FROM space_asset WHERE asset_id = 2",
            DamagedRecord,
            3,
        ),
        // A circle, a missing parent and a parent that is gone for a crate without a space.
        (
            "INSERT INTO container VALUES (20, 21, 'a', 1, 1, 1), (21, 20, 'b', 1, 1, 1)",
            DamagedRecord,
            3,
        ),
        (
            "INSERT INTO container VALUES (20, 99, 'a', 1, 1, 1)",
            DamagedRecord,
            3,
        ),
        (
            "INSERT INTO container VALUES (20, 99, 'a', 1, 1, NULL)",
            DamagedRecord,
            3,
        ),
        (
            "UPDATE container SET type = 7 WHERE id = 10",
            UnsupportedField,
            3,
        ),
    ] {
        let exchange = Library::new(202, change).read().unwrap();
        assert!(!exchange.complete, "{change}");
        assert!(exchange.warnings.count(kind) > 0, "{change}");
        assert_eq!(exchange.tracks.len(), tracks, "{change}");
    }
}

#[test]
fn deep_folders_and_doubled_order_numbers_end() {
    let library = Library::new(
        202,
        "WITH RECURSIVE n(i) AS (SELECT 1000 UNION ALL SELECT i + 1 FROM n WHERE i < 3000)
         INSERT INTO container SELECT i, CASE i WHEN 1000 THEN 1 ELSE i - 1 END, i, 1, 0, 1
         FROM n;",
    );
    let exchange = library.read().unwrap();
    assert!(!exchange.complete);
    let depth = exchange.walk_playlists().iter().map(|p| p.0).max();
    assert_eq!(depth, Some(63));
}

#[test]
fn a_database_in_use_is_left_alone() {
    let library = Library::new(202, "");
    for (name, bytes) in [
        ("master.sqlite-wal", "x"),
        ("master.sqlite-journal", "x"),
        ("master.sqlite-shm", ""),
    ] {
        let sidecar = library.source.write(name, bytes);
        assert!(library.error().contains("Close Serato"), "{name}");
        std::fs::remove_file(sidecar).unwrap();
    }
    // What a clean close can leave behind.
    library.source.write("master.sqlite-wal", "");
    assert!(library.read().unwrap().complete);
}

#[test]
fn what_cannot_be_read_is_an_error() {
    for (version, change, part) in [
        (204, "", "version 204"),
        (0, "", "version 0"),
        (
            202,
            "ALTER TABLE asset DROP COLUMN rating",
            "asset.rating is missing",
        ),
        (202, "DROP TABLE connection", "table connection is missing"),
        (
            202,
            "ALTER TABLE space RENAME TO s;
             CREATE VIEW space AS WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i FROM n)
             SELECT i AS id, 'x' AS name FROM n",
            "table space is missing",
        ),
        (
            202,
            "DELETE FROM space WHERE id = 1",
            "no single Serato Library",
        ),
        (202, "DELETE FROM container WHERE id = 1", "no single root"),
    ] {
        let error = Library::new(version, change).error();
        assert!(error.contains(part), "{change}: {error}");
    }

    let library = Library::new(202, "");
    assert!(
        library
            .read_cancelled(&|| true)
            .unwrap_err()
            .contains("cancelled")
    );

    let whole = std::fs::read(&library.database).unwrap();
    let page = usize::from(u16::from_be_bytes([whole[16], whole[17]]));
    for length in [0, 50, 100, page, page + 1, whole.len() - page] {
        library.source.write("master.sqlite", &whole[..length]);
        library.error();
    }
    library
        .source
        .write("master.sqlite", "PK not a database ".repeat(500));
    assert!(library.error().contains("not a Serato database"));
    // Damage inside: an error or a read, never a panic.
    for start in (100..whole.len()).step_by(page / 2) {
        let mut broken = whole.clone();
        let end = (start + 200).min(broken.len());
        broken[start..end].fill(0xAB);
        library.source.write("master.sqlite", broken);
        let _ = library.read();
    }

    assert!(read_in(&library.source.0, &library.temp.0, &|| false).is_err());
    let missing = library.source.0.join("none.sqlite");
    assert!(read_in(&missing, &library.temp.0, &|| false).is_err());
    assert!(library.temp.names().is_empty());
}
