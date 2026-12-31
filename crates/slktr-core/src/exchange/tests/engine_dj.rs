//! Made-up Engine DJ databases, cut down to the tables and columns that are read.

use super::super::engine_dj::{MAX_UNPACKED, Refused, Unpacker, read_in};
use super::super::*;
use super::import::Lab;
use super::{TempDir, contents, names, slashes};
use crate::track_meta::MusicalKey;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use rusqlite::{Connection, params};
use std::io::Write;
use std::path::PathBuf;

const RATE: f64 = 44_100.0;

const SCHEMA: &str = "
CREATE TABLE Information (id INTEGER PRIMARY KEY, uuid TEXT, schemaVersionMajor INTEGER,
    schemaVersionMinor INTEGER, schemaVersionPatch INTEGER);
CREATE TABLE Track (id INTEGER PRIMARY KEY, path TEXT, title TEXT, artist TEXT, album TEXT,
    genre TEXT, comment TEXT, bpm INTEGER, bpmAnalyzed REAL, key INTEGER, rating INTEGER,
    length INTEGER, uri TEXT, streamingSource TEXT, originDatabaseUuid TEXT,
    originTrackId INTEGER, composer TEXT, label TEXT, remixer TEXT, year INTEGER PACKED);
CREATE TABLE Playlist (id INTEGER PRIMARY KEY, title TEXT, parentListId INTEGER,
    nextListId INTEGER);
CREATE TABLE PlaylistEntity (id INTEGER PRIMARY KEY, listId INTEGER, trackId INTEGER,
    databaseUuid TEXT, nextEntityId INTEGER);
CREATE TABLE Smartlist (listUuid TEXT, title TEXT);
";

/// List 2 comes first, and its entries are not in the order of their IDs.
const DATA: &str = "
INSERT INTO Track (id, path, title, artist, album, genre, comment, bpm, bpmAnalyzed, key, rating,
    length, originDatabaseUuid, originTrackId, composer) VALUES
    (1, '../Music/Río #1.mp3', 'One', 'A', 'B', 'Dub', 'C', 140, 140.25, 1, 80, 245, 'own', 1,
        'Someone'),
    (2, 'Music/two.flac', 'Two', '', '', '', '', 0, NULL, NULL, 0, 0, 'pc', 77, ''),
    (3, '../Music/日本.aiff', 'Three', '', '', '', '', 999, NULL, 24, 55, NULL, 'own', 3, '');
INSERT INTO Track (id, title, uri, streamingSource) VALUES (4, 'Online', 'x', 'TIDAL');
INSERT INTO Playlist VALUES (1, 'Zulu', 0, 0), (2, 'Sets', 0, 1), (3, 'Warm up', 2, 0);
INSERT INTO PlaylistEntity VALUES (10, 1, 1, 'own', 0), (11, 1, 3, 'own', 10),
    (12, 3, 1, 'own', 15), (13, 3, 4, 'own', 14), (14, 3, 1, 'own', 0), (15, 3, 77, 'pc', 13);
INSERT INTO Smartlist VALUES ('s', 'Rules');
";

struct Library {
    source: TempDir,
    temp: TempDir,
    database: PathBuf,
}

impl Library {
    fn new(version: (i64, i64, i64), change: &str) -> Self {
        let source = TempDir::new();
        let database = source.write("Engine Library/Database2/m.db", "");
        let library = Self {
            source,
            temp: TempDir::new(),
            database,
        };
        let packed = "trackData BLOB, quickCues BLOB, loops BLOB, beatData BLOB";
        let schema = if version.0 == 2 {
            let view = "CREATE VIEW PerformanceData AS SELECT id AS trackId, trackData, quickCues,
                            loops, beatData FROM Track;";
            SCHEMA.replace(" PACKED", &format!(", {packed}")) + view
        } else {
            let table = format!("CREATE TABLE PerformanceData (trackId INTEGER, {packed});");
            SCHEMA.replace(" PACKED", "") + &table
        };
        let connection = library.connection();
        connection.execute_batch(&schema).unwrap();
        let (major, minor, patch) = version;
        connection
            .execute(
                "INSERT INTO Information VALUES (1, 'own', ?1, ?2, ?3)",
                params![major, minor, patch],
            )
            .unwrap();
        connection.execute_batch(DATA).unwrap();
        connection.execute_batch(change).unwrap();
        drop(connection);
        library
    }

    fn connection(&self) -> Connection {
        Connection::open(&self.database).unwrap()
    }

    /// Version 3.0.0 with these packed values for track 1.
    fn packed(values: [&[u8]; 4]) -> Self {
        let library = Self::new((3, 0, 0), "");
        library.pack(values);
        library
    }

    fn pack(&self, [data, cues, loops, grid]: [&[u8]; 4]) {
        let connection = self.connection();
        let is_table = connection
            .execute("DELETE FROM PerformanceData WHERE trackId = 1", [])
            .is_ok();
        let sql = if is_table {
            "INSERT INTO PerformanceData VALUES (1, ?1, ?2, ?3, ?4)"
        } else {
            "UPDATE Track SET trackData = ?1, quickCues = ?2, loops = ?3, beatData = ?4 WHERE id = 1"
        };
        connection
            .execute(sql, params![data, cues, loops, grid])
            .unwrap();
    }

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
}

// ── Packed values ─────────────────────────────────────────────────────────────────────────

fn zip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn pack_as(stated: usize, bytes: &[u8]) -> Vec<u8> {
    let mut packed = (stated as u32).to_be_bytes().to_vec();
    packed.extend(zip(bytes));
    packed
}

fn pack(bytes: &[u8]) -> Vec<u8> {
    pack_as(bytes.len(), bytes)
}

fn track_data() -> Vec<u8> {
    let mut bytes = RATE.to_be_bytes().to_vec();
    bytes.extend([0; 20]);
    pack(&bytes)
}

fn name(text: &str) -> Vec<u8> {
    let mut bytes = vec![text.len() as u8];
    bytes.extend(text.as_bytes());
    bytes
}

/// Eight pads. The main cue is at 2 seconds.
fn cues(set: &[(usize, f64, &str)], main_moved: bool) -> Vec<u8> {
    let mut bytes = 8u64.to_be_bytes().to_vec();
    for pad in 0..8 {
        let found = set.iter().find(|(at, _, _)| *at == pad);
        bytes.extend(name(found.map_or("", |(_, _, label)| label)));
        bytes.extend(found.map_or(-1.0, |(_, s, _)| s * RATE).to_be_bytes());
        bytes.extend(found.map_or([0; 4], |_| [0xFF, 0x11, 0x22, 0x33]));
    }
    bytes.extend((2.0 * RATE).to_be_bytes());
    bytes.push(main_moved.into());
    bytes.extend(0f64.to_be_bytes());
    bytes
}

fn loops(set: &[(usize, f64, f64)]) -> Vec<u8> {
    let mut bytes = 8u64.to_le_bytes().to_vec();
    for pad in 0..8 {
        let found = set.iter().find(|(at, _, _)| *at == pad);
        bytes.extend(name(found.map_or("", |_| "Loop")));
        for time in found.map_or([-1.0, -1.0], |(_, a, b)| [a * RATE, b * RATE]) {
            bytes.extend(time.to_le_bytes());
        }
        bytes.extend(found.map_or([0; 2], |_| [1; 2]));
        bytes.extend(found.map_or([0; 4], |_| [0xFF, 1, 2, 3]));
    }
    bytes
}

/// The analysis has another grid than the one that the DJ sees.
fn grid(points: &[(f64, i64)]) -> Vec<u8> {
    let mut bytes = RATE.to_be_bytes().to_vec();
    bytes.extend((300.0 * RATE).to_be_bytes());
    bytes.push(1);
    for points in [&[(0.0, 0), (60.0, 100)], points] {
        bytes.extend((points.len() as u64).to_be_bytes());
        for (seconds, beat) in points {
            bytes.extend((seconds * RATE).to_le_bytes());
            bytes.extend(beat.to_le_bytes());
            bytes.extend([0; 8]);
        }
    }
    bytes
}

/// 120 BPM with beat 0 at 0.25 s. The first marker is 4 beats earlier, before the track.
const STEADY: [(f64, i64); 2] = [(-1.75, -4), (300.25, 600)];

fn good() -> [Vec<u8>; 4] {
    [
        track_data(),
        pack(&cues(&[(0, 1.5, "Drop"), (7, 60.0, "")], true)),
        loops(&[(2, 8.0, 12.0)]),
        pack(&grid(&STEADY)),
    ]
}

fn slices(values: &[Vec<u8>; 4]) -> [&[u8]; 4] {
    values.each_ref().map(Vec::as_slice)
}

/// A grid with a start and no end.
fn grid_of_one() -> Vec<u8> {
    grid(&[(0.25, 0)])
}

// ── Tests ─────────────────────────────────────────────────────────────────────────────────

#[test]
fn versions_2_and_3_read_the_same() {
    for version in [(2, 18, 0), (2, 21, 2), (3, 0, 0), (3, 0, 2)] {
        let library = Library::new(version, "");
        library.pack(slices(&good()));
        let exchange = library.read().unwrap();
        assert!(exchange.complete, "{:?}", exchange.warnings);
        assert_eq!(exchange.format, ExchangeFormat::EngineDj);
        let text = format!("{}.{}.{}", version.0, version.1, version.2);
        assert_eq!(exchange.source.vendor_version, Some(text));

        let root = slashes(&library.source.0);
        let paths: Vec<String> = exchange.tracks.iter().map(|t| slashes(&t.path)).collect();
        assert_eq!(
            paths,
            [
                format!("{root}/Music/Río #1.mp3"),
                format!("{root}/Engine Library/Music/two.flac"),
                format!("{root}/Music/日本.aiff"),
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
            (one.bpm, one.duration, one.rating),
            (Some(140.25), Some(245.0), Some(4))
        );
        let found: Vec<_> = one
            .cues
            .iter()
            .map(|cue| (cue.slot, cue.position, cue.label.as_deref(), cue.color))
            .collect();
        assert_eq!(
            found,
            [
                (Some(0), 1.5, Some("Drop"), Some(0x11_22_33)),
                (Some(7), 60.0, None, Some(0x11_22_33)),
                (None, 2.0, Some("Main cue"), None),
            ]
        );
        assert_eq!(
            one.loops,
            [SavedLoop {
                start: 8.0,
                end: 12.0,
                slot: Some(2),
                label: Some("Loop".into()),
                color: Some(0x01_02_03),
            }]
        );
        let [marker] = one.tempo[..] else {
            panic!("{:?}", one.tempo)
        };
        assert!((marker.start - 0.25).abs() < 1e-9, "{marker:?}");
        assert!((marker.bpm - 120.0).abs() < 1e-9, "{marker:?}");
        assert_eq!(marker.beat_in_bar, 1);
        assert!(exchange.tracks[1].cues.is_empty());
        assert_eq!(
            exchange.tracks[1].marks_unread,
            version.0 == 3,
            "it has no row"
        );

        assert_eq!(
            names(&exchange),
            [
                (0, "Sets", true, vec![]),
                // The stream is left out, the copy is found by its origin and the repeat stays.
                (1, "Warm up", false, vec![0, 1, 0]),
                (0, "Zulu", false, vec![2, 0]),
            ]
        );
        for (kind, count) in [
            (WarningKind::Stream, 1),
            (WarningKind::SmartCrate, 1),
            (WarningKind::UnknownKey, 1),
            (WarningKind::InvalidBpm, 1),
            (WarningKind::InvalidRating, 1),
            (WarningKind::UnsupportedField, 1),
        ] {
            assert_eq!(exchange.warnings.count(kind), count, "{kind:?}");
        }
    }
}

#[test]
fn every_key_has_its_number() {
    let order = "C Am G Em D Bm A F#m E C#m B G#m F# D#m Db Bbm Ab Fm Eb Cm Bb Gm F Dm";
    let library = Library::new((3, 0, 0), "");
    for (number, name) in order.split(' ').enumerate() {
        let sql = format!("UPDATE Track SET key = {number} WHERE id = 1");
        library.connection().execute_batch(&sql).unwrap();
        let key = library.read().unwrap().tracks[0].key;
        assert!(key.is_some() && key == MusicalKey::parse(name), "{name}");
    }
}

#[test]
fn a_changing_tempo_keeps_its_markers() {
    let points = [(0.5, 0), (8.5, 16), (12.5, 26), (100.0, 26)];
    let mut values = good();
    values[3] = pack(&grid(&points));
    let exchange = Library::packed(slices(&values)).read().unwrap();
    let found: Vec<(f64, f64, u8)> = exchange.tracks[0]
        .tempo
        .iter()
        .map(|marker| (marker.start, marker.bpm.round(), marker.beat_in_bar))
        .collect();
    assert_eq!(found, [(0.5, 120.0, 1), (8.5, 150.0, 1)]);
    assert_eq!(exchange.warnings.count(WarningKind::VariableTempo), 1);
    assert_eq!(exchange.warnings.count(WarningKind::InvalidTempo), 1);
}

#[test]
fn unpacking_stops_at_its_limit_and_believes_no_size() {
    let mut unpacker = Unpacker::default();
    let data = [7u8; 1000];
    assert_eq!(unpacker.unpack(&pack(&data), 1000), Ok(data.to_vec()));
    assert_eq!(unpacker.unpack(&[], 1000), Ok(vec![]));
    assert_eq!(unpacker.unpack(&[0; 4], 1000), Ok(vec![]));
    // One byte too many is refused, not cut off, also when the size denies it.
    for stated in [999, 1000] {
        assert_eq!(unpacker.unpack(&pack_as(stated, &data), 999), Err(Refused));
    }
    for stated in [0, 1, 999, 1001, u32::MAX as usize] {
        let packed = pack_as(stated, &data);
        assert_eq!(unpacker.unpack(&packed, 2000), Err(Refused), "{stated}");
    }
    // Every way to cut it off, also inside the checksum at the end.
    let noise: Vec<u8> = (0..400u32).map(|i| (i * i / 7 % 251) as u8).collect();
    let whole = pack(&noise);
    for length in 1..whole.len() {
        let cut = &whole[..length];
        assert_eq!(unpacker.unpack(cut, 1000), Err(Refused), "{length}");
    }
    let mut wrong = whole.clone();
    *wrong.last_mut().unwrap() ^= 1;
    assert_eq!(unpacker.unpack(&wrong, 1000), Err(Refused));
    assert_eq!(unpacker.unpack(&whole, 1000), Ok(noise));
}

#[test]
fn a_bomb_costs_no_more_than_the_limit() {
    // 64 MB of zeros in 64 KB.
    let bomb = pack_as(1000, &vec![0; 64_000_000]);
    assert!(bomb.len() < 100_000);
    let mut unpacker = Unpacker::default();
    assert_eq!(unpacker.unpack(&bomb, 1000), Err(Refused));
    assert_eq!(unpacker.total, 1001, "nothing after the limit was unpacked");

    // All values of one import together have a limit too.
    let mut unpacker = Unpacker {
        total: MAX_UNPACKED - 10,
        ..Unpacker::default()
    };
    assert_eq!(unpacker.unpack(&pack(&[1; 6]), 1000), Ok(vec![1; 6]));
    assert_eq!(unpacker.unpack(&pack(&[1; 6]), 1000), Err(Refused));
    assert_eq!(unpacker.unpack(&pack(&[1; 6]), 1000), Err(Refused));
}

#[test]
fn a_refused_value_means_unread_and_keeps_the_rest() {
    let bomb = pack_as(1000, &vec![0; 8_000_000]);
    let good = good();
    let short_cues = pack(&cues(&[], false)[..50]);
    let many = pack(&u64::MAX.to_be_bytes());
    let mut endless = grid(&STEADY);
    endless[17..25].copy_from_slice(&u64::MAX.to_be_bytes());
    let endless = pack(&endless);
    let cut = &good[1][..good[1].len() - 6];
    let wrong_size = pack_as(5, &cues(&[], false));
    let huge_loops = vec![0; 70_000];
    for (part, bad) in [
        (0, &bomb[..]),
        (1, &bomb),
        (3, &bomb),
        (1, cut),
        (1, &wrong_size),
        (1, &short_cues),
        (1, &many),
        (2, &good[2][..30]),
        (2, &huge_loops),
        (3, &endless),
        (3, b"xyz"),
    ] {
        let mut values = slices(&good);
        values[part] = bad;
        let exchange = Library::packed(values).read().unwrap();
        let track = &exchange.tracks[0];
        assert!(track.marks_unread, "part {part}");
        assert!(!exchange.complete, "part {part}");
        assert_eq!(exchange.warnings.count(WarningKind::UnreadableMarks), 1);
        assert_eq!(track.cues.is_empty(), part == 1, "part {part}");
        assert_eq!(track.loops.is_empty(), part == 2, "part {part}");
        assert_eq!(track.tempo.is_empty(), part == 3, "part {part}");
        assert_eq!(track.grid_unread, part == 3, "part {part}");
    }
    // Text, and a value that is too large to load.
    for change in ["'text'", "zeroblob(5000000)"] {
        let library = Library::packed(slices(&good));
        let sql = format!("UPDATE PerformanceData SET quickCues = {change}");
        library.connection().execute_batch(&sql).unwrap();
        assert!(library.read().unwrap().tracks[0].marks_unread, "{change}");
    }
}

#[test]
fn a_refused_value_never_removes_the_cues_of_the_last_import() {
    let mut lab = Lab::new();
    let library = Library::new((3, 0, 0), "UPDATE Track SET path = '../../music/one.mp3'");
    library.pack(slices(&good()));
    let song = lab.song("one.mp3");
    let at = |mut exchange: LibraryExchange| {
        for track in &mut exchange.tracks {
            track.path = song.clone();
        }
        exchange
    };
    lab.merge(&at(library.read().unwrap()));
    let grid = |lab: &Lab| -> usize {
        let out = export_library(&lab.db, "x", &ExportSelection::Everything, &|| false).unwrap();
        out.tracks[0].tempo.len() + 10 * out.tracks[0].loops.len()
    };
    assert_eq!(grid(&lab), 11);
    let cues = |lab: &Lab| {
        lab.db
            .load()
            .unwrap()
            .analysis
            .get(&song)
            .unwrap()
            .hot_cues
            .len()
    };
    assert_eq!(cues(&lab), 2);

    let mut values = good();
    values[1].truncate(20);
    library.pack(slices(&values));
    let preview = lab.mirror(&at(library.read().unwrap()));
    assert_eq!(preview.summary().removed, 0);
    assert_eq!(cues(&lab), 2, "unread is not removed");
    // The BPM has a column of its own, so it comes without the grid.
    for (part, bad) in [
        (3, b"xyz".to_vec()),
        (2, vec![1]),
        (3, pack(&grid_of_one())),
    ] {
        let mut values = good();
        values[part] = bad;
        library.pack(slices(&values));
        for mode in [ImportMode::Merge, ImportMode::Mirror] {
            lab.import(&at(library.read().unwrap()), mode);
            assert_eq!(grid(&lab), 11, "part {part}");
        }
    }
    library
        .connection()
        .execute_batch("DELETE FROM PerformanceData")
        .unwrap();
    let read = library.read().unwrap();
    assert!(read.complete && read.tracks[0].marks_unread);
    lab.mirror(&at(read));
    assert_eq!(
        (cues(&lab), grid(&lab)),
        (2, 11),
        "no row is not an empty row"
    );

    // A whole value without cues is what the DJ wanted.
    values[1] = pack(&self::cues(&[], false));
    library.pack(slices(&values));
    lab.mirror(&at(library.read().unwrap()));
    assert_eq!(cues(&lab), 0);
    values[2] = loops(&[]);
    values[3] = Vec::new();
    library.pack(slices(&values));
    lab.mirror(&at(library.read().unwrap()));
    assert_eq!(grid(&lab), 0);
}

#[test]
fn anything_that_may_be_missing_makes_the_read_incomplete() {
    use WarningKind::*;
    for (change, kind, tracks) in [
        (
            "UPDATE Track SET path = NULL WHERE id = 2",
            UnsupportedLocation,
            2,
        ),
        ("UPDATE Track SET path = x'00' WHERE id = 2", DamagedText, 2),
        (
            "UPDATE Track SET title = CAST(x'ff' AS TEXT) WHERE id = 2",
            DamagedText,
            3,
        ),
        // An entry of a track that is nowhere, here or in another database.
        (
            "UPDATE PlaylistEntity SET trackId = 99 WHERE id = 10",
            UnknownPlaylistTrack,
            3,
        ),
        (
            "UPDATE PlaylistEntity SET databaseUuid = 'usb' WHERE id = 10",
            OtherDrive,
            3,
        ),
        // Chains: two starts, a circle, a link to nowhere, two links to one entry.
        (
            "UPDATE PlaylistEntity SET nextEntityId = 0 WHERE id = 11",
            DamagedRecord,
            3,
        ),
        (
            "UPDATE PlaylistEntity SET nextEntityId = 11 WHERE id = 10",
            DamagedRecord,
            3,
        ),
        (
            "UPDATE PlaylistEntity SET nextEntityId = 99 WHERE id = 10",
            DamagedRecord,
            3,
        ),
        (
            "INSERT INTO PlaylistEntity VALUES (20, 1, 1, 'own', 10)",
            DamagedRecord,
            3,
        ),
        (
            "INSERT INTO PlaylistEntity VALUES (20, 50, 1, 'own', 0)",
            DamagedRecord,
            3,
        ),
        // Lists: a circle of folders, and a folder that is gone.
        (
            "INSERT INTO Playlist VALUES (20, 'a', 21, 0), (21, 'b', 20, 0)",
            DamagedRecord,
            3,
        ),
        (
            "INSERT INTO Playlist VALUES (20, 'a', 50, 0)",
            DamagedRecord,
            3,
        ),
        (
            "UPDATE Playlist SET nextListId = 2 WHERE id = 1",
            DamagedRecord,
            3,
        ),
    ] {
        let exchange = Library::new((2, 21, 0), change).read().unwrap();
        assert!(!exchange.complete, "{change}");
        assert!(exchange.warnings.count(kind) > 0, "{change}");
        assert_eq!(exchange.tracks.len(), tracks, "{change}");
        let entries: usize = names(&exchange).iter().map(|list| list.3.len()).sum();
        assert!(entries >= 3, "{change}: what can be read stays");
    }
}

#[test]
fn versions_and_tables_that_are_not_known() {
    for version in [(2, 22, 0), (3, 1, 0), (3, 0, 9)] {
        let exchange = Library::new(version, "").read().unwrap();
        assert!(!exchange.complete);
        assert_eq!(exchange.warnings.count(WarningKind::UnknownVersion), 1);
        assert_eq!(exchange.tracks.len(), 3);
    }
    for (version, change, part) in [
        ((1, 18, 0), "", "version 1.18.0"),
        ((4, 0, 0), "", "version 4.0.0"),
        ((3, 0, 0), "DELETE FROM Information", "its version"),
        ((3, 0, 0), "DROP TABLE PerformanceData", "PerformanceData"),
        ((3, 0, 0), "ALTER TABLE Track DROP COLUMN uri", "Track.uri"),
        (
            (3, 0, 0),
            "DROP TABLE Playlist;
             CREATE VIEW Playlist AS WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i FROM n)
             SELECT i AS id, 'x' AS title, 0 AS parentListId, 0 AS nextListId FROM n",
            "Playlist",
        ),
    ] {
        let error = Library::new(version, change).read().unwrap_err();
        assert!(error.contains(part), "{change}: {error}");
    }
    // Versions before 2.20 have no smart lists.
    let library = Library::new((2, 18, 0), "DROP TABLE Smartlist");
    assert!(library.read().unwrap().complete);
}

#[test]
fn a_database_in_use_or_damaged_is_an_error() {
    let library = Library::new((3, 0, 0), "");
    for (suffix, bytes) in [("-wal", "x"), ("-journal", "x"), ("-shm", "")] {
        let name = format!("Engine Library/Database2/m.db{suffix}");
        let sidecar = library.source.write(&name, bytes);
        assert!(library.read().unwrap_err().contains("Close Engine DJ"));
        std::fs::remove_file(sidecar).unwrap();
    }
    let error = library.read_cancelled(&|| true).unwrap_err();
    assert!(error.contains("cancelled"));

    let whole = std::fs::read(&library.database).unwrap();
    for length in [0, 50, 4096, whole.len() - 4096] {
        std::fs::write(&library.database, &whole[..length]).unwrap();
        library.read().unwrap_err();
    }
    for start in (100..whole.len()).step_by(2048) {
        let mut broken = whole.clone();
        let end = (start + 200).min(broken.len());
        broken[start..end].fill(0xAB);
        std::fs::write(&library.database, broken).unwrap();
        let _ = library.read();
    }
    // Its paths start at the folder it is in, so a copy elsewhere would lead astray.
    let elsewhere = library.source.write("m.db", &whole);
    let error = read_in(&elsewhere, &library.temp.0, &|| false).unwrap_err();
    assert!(error.contains("Database2"), "{error}");
}
