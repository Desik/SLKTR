//! Made-up Mixxx databases, cut down to the tables and columns that are read.

use super::super::mixxx::{Refused, read_grid, read_in};
use super::super::*;
use super::import::Lab;
use super::{TempDir, contents, names, slashes};
use crate::track_meta::MusicalKey;
use rusqlite::{Connection, params};
use std::path::PathBuf;

const RATE: f64 = 44_100.0;

const SCHEMA: &str = "
CREATE TABLE settings (name TEXT UNIQUE NOT NULL, value TEXT);
CREATE TABLE track_locations (id INTEGER PRIMARY KEY, location TEXT UNIQUE, fs_deleted INTEGER);
CREATE TABLE library (id INTEGER PRIMARY KEY, artist TEXT, title TEXT, album TEXT, year TEXT,
    genre TEXT, location INTEGER, comment TEXT, duration FLOAT, samplerate INTEGER, bpm FLOAT,
    mixxx_deleted INTEGER, rating INTEGER DEFAULT 0, key TEXT DEFAULT '', key_id INTEGER DEFAULT 0,
    beats BLOB, beats_version TEXT, composer TEXT DEFAULT '', grouping TEXT DEFAULT '',
    album_artist TEXT DEFAULT '', color INTEGER);
CREATE TABLE cues (id INTEGER PRIMARY KEY, track_id INTEGER, type INTEGER, position INTEGER,
    length INTEGER, hotcue INTEGER, label TEXT DEFAULT '', color INTEGER DEFAULT 4294901760);
CREATE TABLE Playlists (id INTEGER PRIMARY KEY, name TEXT, hidden INTEGER DEFAULT 0);
CREATE TABLE PlaylistTracks (id INTEGER PRIMARY KEY, playlist_id INTEGER, track_id INTEGER,
    position INTEGER);
CREATE TABLE crates (id INTEGER PRIMARY KEY, name TEXT UNIQUE);
CREATE TABLE crate_tracks (crate_id INTEGER, track_id INTEGER, UNIQUE (crate_id, track_id));
";

/// Track 4 is hidden, and list 3 is the queue of Auto DJ.
const DATA: &str = "
INSERT INTO track_locations VALUES (11, 'C:/Music/Río #1.mp3', 0), (12, 'C:/Music/two.flac', 1),
    (13, 'C:/Music/日本.ogg', 0), (14, 'C:/Music/hidden.mp3', 0);
INSERT INTO library (id, location, title, artist, album, genre, comment, duration, samplerate, bpm,
    rating, key, key_id, color, year, composer) VALUES
    (1, 11, 'One', 'Zed', 'B', 'Dub', 'C', 245.5, 44100, 140.0, 4, 'whatever', 22, 1122867, '1999',
        'Someone'),
    (2, 12, 'Two', 'Abe', NULL, NULL, NULL, 0, 0, 0, 0, '8A', 0, NULL, '', ''),
    (3, 13, NULL, 'Mia', '', '', '', NULL, 48000, 999, 9, 'x', 0, 99999999, '', '');
INSERT INTO library (id, location, title, mixxx_deleted) VALUES (4, 14, 'Hidden', 1);
INSERT INTO Playlists VALUES (1, 'zulu', 0), (2, 'Alpha', 0), (3, 'Auto DJ', 1), (4, 'log', 2);
INSERT INTO PlaylistTracks (playlist_id, track_id, position) VALUES (1, 3, 2), (1, 1, 1), (1, 4, 3),
    (1, 1, 4), (3, 1, 1), (4, 2, 1);
INSERT INTO crates VALUES (1, 'Dub'), (2, 'Empty');
INSERT INTO crate_tracks VALUES (1, 1), (1, 3), (1, 2), (1, 4);
";

struct Library {
    source: TempDir,
    temp: TempDir,
    database: PathBuf,
}

impl Library {
    fn new(version: i64, change: &str) -> Self {
        let source = TempDir::new();
        let library = Self {
            database: source.0.join("mixxxdb.sqlite"),
            source,
            temp: TempDir::new(),
        };
        let connection = library.connection();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute(
                "INSERT INTO settings VALUES ('mixxx.schema.version', ?1)",
                [version.to_string()],
            )
            .unwrap();
        connection.execute_batch(DATA).unwrap();
        connection.execute_batch(change).unwrap();
        library
    }

    fn connection(&self) -> Connection {
        Connection::open(&self.database).unwrap()
    }

    fn grid(&self, version: &str, bytes: &[u8]) {
        self.connection()
            .execute(
                "UPDATE library SET beats = ?1, beats_version = ?2 WHERE id = 1",
                params![bytes, version],
            )
            .unwrap();
    }

    fn read(&self) -> Result<LibraryExchange, String> {
        let before = contents(&self.source.0);
        let result = read_in(&self.database, &self.temp.0, &|| false);
        assert_eq!(contents(&self.source.0), before, "the source changed");
        assert!(self.temp.names().is_empty(), "{:?}", self.temp.names());
        result
    }
}

/// `(type, seconds, length in seconds, pad, label, color)` for track 1.
fn cue(kind: i64, at: f64, length: f64, pad: i64, label: &str, color: i64) -> String {
    let samples = |seconds: f64| seconds * RATE * 2.0;
    format!(
        "INSERT INTO cues (track_id, type, position, length, hotcue, label, color)
         VALUES (1, {kind}, {:?}, {:?}, {pad}, '{label}', {color});",
        samples(at),
        samples(length)
    )
}

// ── The grid, in the form of Protocol Buffers ─────────────────────────────────────────────

fn number(mut value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    while value >= 0x80 {
        bytes.push(value as u8 | 0x80);
        value >>= 7;
    }
    bytes.push(value as u8);
    bytes
}

fn message(field: u8, inner: &[u8]) -> Vec<u8> {
    let mut bytes = vec![field << 3 | 2];
    bytes.extend(number(inner.len() as u64));
    bytes.extend(inner);
    bytes
}

fn beat(frame: i64) -> Vec<u8> {
    let mut bytes = vec![0x08];
    bytes.extend(number(frame as u64));
    // Enabled, and where it came from.
    bytes.extend([0x10, 1, 0x18, 0]);
    bytes
}

fn steady(bpm: f64, frame: i64) -> Vec<u8> {
    let mut inner = vec![0x09];
    inner.extend(bpm.to_le_bytes());
    let mut bytes = message(1, &inner);
    bytes.extend(message(2, &beat(frame)));
    bytes
}

fn map(seconds: &[f64]) -> Vec<u8> {
    let frames = seconds.iter().map(|at| (at * RATE).round() as i64);
    frames.flat_map(|frame| message(1, &beat(frame))).collect()
}

// ── Tests ─────────────────────────────────────────────────────────────────────────────────

#[test]
fn tracks_lists_and_crates_are_read() {
    for version in [32, 39, 40] {
        let exchange = Library::new(version, "").read().unwrap();
        assert!(exchange.complete, "{:?}", exchange.warnings);
        assert_eq!(exchange.source.vendor_version, Some(version.to_string()));
        let paths: Vec<_> = exchange.tracks.iter().map(|t| slashes(&t.path)).collect();
        assert_eq!(
            paths,
            [
                "C:/Music/Río #1.mp3",
                "C:/Music/two.flac",
                "C:/Music/日本.ogg"
            ]
        );
        #[cfg(windows)]
        assert_eq!(
            exchange.tracks[1].path.to_str(),
            Some(r"C:\Music\two.flac"),
            "written as everywhere else"
        );
        let one = &exchange.tracks[0];
        assert_eq!(
            (
                one.title.as_deref(),
                one.artist.as_deref(),
                one.album.as_deref()
            ),
            (Some("One"), Some("Zed"), Some("B"))
        );
        assert_eq!(
            (one.genre.as_deref(), one.comments.as_deref(), one.rating),
            (Some("Dub"), Some("C"), Some(4))
        );
        assert_eq!((one.duration, one.bpm), (Some(245.5), Some(140.0)));
        assert_eq!(one.color, Some(0x11_22_33));
        assert_eq!(one.key, MusicalKey::parse("Am"), "the number wins");
        let two = &exchange.tracks[1];
        assert_eq!(two.key, MusicalKey::parse("Am"), "from the text");
        assert_eq!((two.bpm, two.rating, two.duration), (None, None, None));
        assert!(!one.marks_unread && !one.grid_unread);

        assert_eq!(
            names(&exchange),
            [
                (0, "Alpha", false, vec![]),
                (0, "zulu", false, vec![0, 2, 0]),
                (0, "Crates", true, vec![]),
                // By artist.
                (1, "Dub", false, vec![1, 2, 0]),
                (1, "Empty", false, vec![]),
            ]
        );
        let count = |kind| exchange.warnings.count(kind);
        assert_eq!(count(WarningKind::HiddenTrack), 1);
        assert_eq!(count(WarningKind::UnorderedCrate), 1);
        assert_eq!(count(WarningKind::UnsupportedField), 2);
        assert_eq!(count(WarningKind::InvalidBpm), 1);
        assert_eq!(count(WarningKind::InvalidRating), 1);
        assert_eq!(count(WarningKind::InvalidColor), 1);
        assert_eq!(count(WarningKind::UnknownKey), 1);
        assert_eq!(count(WarningKind::UnknownPlaylistTrack), 0);
    }
}

#[test]
fn all_keys_have_their_place() {
    for (id, name) in [
        (1, "C"),
        (2, "Db"),
        (12, "B"),
        (13, "Cm"),
        (22, "Am"),
        (24, "Bm"),
    ] {
        let change = format!("UPDATE library SET key_id = {id} WHERE id = 1");
        let exchange = Library::new(40, &change).read().unwrap();
        assert_eq!(exchange.tracks[0].key, MusicalKey::parse(name), "{name}");
    }
}

#[test]
fn versions_that_are_not_known() {
    let error = Library::new(31, "").read().unwrap_err();
    assert!(error.contains("version 31"), "{error}");
    let newer = Library::new(41, "").read().unwrap();
    assert!(!newer.complete);
    assert_eq!(newer.warnings.count(WarningKind::UnknownVersion), 1);
    for change in [
        "DELETE FROM settings",
        "UPDATE settings SET value = 'x'",
        "ALTER TABLE cues RENAME COLUMN hotcue TO pad",
        "DROP TABLE crates; CREATE VIEW crates AS SELECT 1 AS id, 'x' AS name",
    ] {
        Library::new(40, change).read().unwrap_err();
    }
}

#[test]
fn cues_count_in_samples_of_two_channels() {
    let cues = [
        cue(1, 10.0, 0.0, 0, "Drop", 0xFF_80_00),
        cue(1, 0.5, 0.0, 7, "", 0),
        cue(4, 20.0, 4.0, 2, "Loop", 0x00_FF_00),
        cue(4, 30.0, 0.0, 3, "too short", 1),
        // The first sound, and a main cue that Mixxx put there.
        cue(8, 0.25, 200.0, -1, "", 0),
        cue(2, 0.25, 0.0, -1, "", 0),
        cue(6, 0.25, 8.0, -1, "", 0),
        cue(7, 200.0, 0.0, -1, "", 0),
        cue(5, 60.0, 10.0, 4, "", 0),
        // Left behind by an old version.
        cue(1, 0.0, 0.0, 5, "", 0),
        "INSERT INTO cues (track_id, type, position, length, hotcue) VALUES (1, 1, -1, 0, 6);"
            .into(),
    ]
    .concat();
    let exchange = Library::new(40, &cues).read().unwrap();
    let one = &exchange.tracks[0];
    let found: Vec<_> = one
        .cues
        .iter()
        .map(|cue| (cue.slot, cue.position, cue.label.as_deref(), cue.color))
        .collect();
    assert_eq!(
        found,
        [
            (Some(0), 10.0, Some("Drop"), Some(0xFF_80_00)),
            (Some(7), 0.5, None, Some(0)),
        ]
    );
    let [saved] = &one.loops[..] else { panic!() };
    assert_eq!((saved.start, saved.end, saved.slot), (20.0, 24.0, Some(2)));
    assert!(exchange.complete && !one.marks_unread);
    // The intro and the jump.
    assert_eq!(exchange.warnings.count(WarningKind::UnsupportedField), 4);

    // A main cue that the DJ moved is a memory cue.
    let moved = cue(8, 0.25, 200.0, -1, "", 0) + &cue(2, 3.0, 0.0, -1, "", 0);
    let exchange = Library::new(40, &moved).read().unwrap();
    let [main] = &exchange.tracks[0].cues[..] else {
        panic!()
    };
    assert_eq!((main.slot, main.position), (None, 3.0));
}

#[test]
fn a_cue_that_cannot_be_placed_is_not_a_missing_cue() {
    let hot = cue(1, 10.0, 0.0, 0, "", 1);
    for (change, warning) in [
        (
            hot.clone() + "UPDATE library SET samplerate = 0 WHERE id = 1",
            WarningKind::UnreadableMarks,
        ),
        (
            hot.clone() + "UPDATE library SET samplerate = NULL WHERE id = 1",
            WarningKind::UnreadableMarks,
        ),
        (cue(1, -5.0, 0.0, 0, "", 1), WarningKind::InvalidCue),
        (cue(4, 5.0, -2.0, 0, "", 1), WarningKind::InvalidLoop),
        (cue(77, 5.0, 0.0, 0, "", 1), WarningKind::InvalidCue),
        (
            hot.clone() + "UPDATE cues SET position = 'x'",
            WarningKind::InvalidCue,
        ),
    ] {
        let exchange = Library::new(40, &change).read().unwrap();
        assert!(exchange.tracks[0].marks_unread, "{change}");
        assert!(exchange.tracks[0].cues.is_empty());
        assert_eq!(exchange.warnings.count(warning), 1, "{change}");
    }
    let twice = hot.clone() + &cue(4, 20.0, 1.0, 0, "", 1);
    let exchange = Library::new(40, &twice).read().unwrap();
    assert_eq!(exchange.warnings.count(WarningKind::RepeatedCueSlot), 1);
    assert_eq!(exchange.tracks[0].loops[0].slot, None);
}

#[test]
fn each_kind_of_grid_is_read() {
    let mut old = 128.5f64.to_le_bytes().to_vec();
    old.extend((0.5 * RATE).to_le_bytes());
    for (version, bytes, bpm) in [
        ("BeatGrid-1.0", old, 128.5),
        ("BeatGrid-2.0", steady(140.0, (0.5 * RATE) as i64), 140.0),
    ] {
        let library = Library::new(40, "");
        library.grid(version, &bytes);
        let exchange = library.read().unwrap();
        assert!(exchange.complete);
        let [marker] = exchange.tracks[0].tempo[..] else {
            panic!("{version}")
        };
        assert_eq!(
            (marker.start, marker.bpm, marker.beat_in_bar),
            (0.5, bpm, 1)
        );
    }
    // A grid that starts before the track goes on inside it.
    let grid = read_grid("BeatGrid-2.0", &steady(120.0, -RATE as i64), RATE, 0).unwrap();
    assert!((grid[0].start - 0.0).abs() < 1e-9);
    assert_eq!(grid[0].beat_in_bar, 3);

    // 32 beats at 120 BPM, then 32 at 90 BPM.
    let mut beats: Vec<f64> = (0..=32).map(|n| 0.25 + f64::from(n) * 0.5).collect();
    let change = *beats.last().unwrap();
    beats.extend((1..=32).map(|n| change + f64::from(n) * 60.0 / 90.0));
    let library = Library::new(40, "");
    library.grid("BeatMap-1.0", &map(&beats));
    let exchange = library.read().unwrap();
    let tempo = &exchange.tracks[0].tempo;
    assert_eq!(tempo.len(), 2, "{tempo:?}");
    assert!((tempo[0].bpm - 120.0).abs() < 0.01 && (tempo[1].bpm - 90.0).abs() < 0.01);
    assert!((tempo[1].start - change).abs() < 0.002);
    assert_eq!(exchange.warnings.count(WarningKind::VariableTempo), 1);
    // Every beat of the source is where the grid has one.
    let grid = grid_from_markers(tempo, Some(change + 32.0 * 60.0 / 90.0 + 0.1)).unwrap();
    for (beat, made) in beats.iter().zip(&grid.beats) {
        assert!((beat - made).abs() < 0.0025, "{beat} {made}");
    }
    // A steady one stays one stretch, although every beat is rounded.
    let beats: Vec<f64> = (0..2000)
        .map(|n| 0.1 + f64::from(n) * 60.0 / 173.3)
        .collect();
    let grid = read_grid("BeatMap-1.0", &map(&beats), RATE, 0).unwrap();
    assert_eq!(grid.len(), 1);
    assert!((grid[0].bpm - 173.3).abs() < 0.0005);
}

#[test]
fn a_grid_that_makes_no_sense_is_refused() {
    let good = steady(140.0, 100);
    let mut bad: Vec<(&str, Vec<u8>)> = vec![
        ("BeatGrid-3.0", good.clone()),
        ("", good.clone()),
        ("BeatGrid-1.0", vec![0; 15]),
        ("BeatGrid-1.0", vec![0xFF; 16]),
        ("BeatGrid-2.0", steady(0.0, 0)),
        ("BeatGrid-2.0", steady(f64::NAN, 0)),
        ("BeatGrid-2.0", steady(140.0, i64::MAX)),
        ("BeatGrid-2.0", message(2, &beat(0))),
        // A length past the end, a number without an end, a group, and field 0.
        ("BeatGrid-2.0", vec![0x0A, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F]),
        ("BeatGrid-2.0", vec![0x80; 40]),
        ("BeatGrid-2.0", vec![0x0B, 0x0C]),
        ("BeatGrid-2.0", vec![0x02, 0x00]),
        ("BeatMap-1.0", map(&[1.0])),
        ("BeatMap-1.0", map(&[1.0, 1.0])),
        ("BeatMap-1.0", map(&[2.0, 1.0])),
        ("BeatMap-1.0", map(&[1.0, 1.0001, 1.0002])),
        ("BeatMap-1.0", map(&[1.0, 90.0])),
        ("BeatMap-1.0", message(1, &beat(1)).repeat(200_001)),
    ];
    bad.extend((1..good.len()).map(|end| ("BeatGrid-2.0", good[..end].to_vec())));
    for (version, bytes) in bad {
        let read = read_grid(version, &bytes, RATE, 0);
        assert_eq!(
            read,
            Err(Refused),
            "{version} {:?}",
            &bytes[..bytes.len().min(20)]
        );
    }
    let read = read_grid("BeatGrid-2.0", &good, RATE, 5_000_000);
    assert_eq!(read, Err(Refused), "all grids together have a limit");

    let library = Library::new(40, "");
    library.grid("BeatGrid-2.0", &good[..9]);
    let exchange = library.read().unwrap();
    let one = &exchange.tracks[0];
    assert!(one.grid_unread && !one.marks_unread && one.tempo.is_empty());
    assert!(!exchange.complete, "Mirror must not follow");
}

#[test]
fn a_database_in_use_or_damaged_is_an_error() {
    let library = Library::new(40, "");
    library.source.write("mixxxdb.sqlite-wal", "changes");
    let error = library.read().unwrap_err();
    assert!(error.contains("Close Mixxx"), "{error}");
    std::fs::remove_file(library.source.0.join("mixxxdb.sqlite-wal")).unwrap();
    let bytes = std::fs::read(&library.database).unwrap();
    std::fs::write(&library.database, &bytes[..bytes.len() - 100]).unwrap();
    library.read().unwrap_err();
    std::fs::write(&library.database, "hello").unwrap();
    library.read().unwrap_err();
}

#[test]
fn another_order_of_a_crate_is_not_a_change() {
    let mut lab = Lab::new();
    let mut exchange = lab.songs("mixxxdb.sqlite", &["a.mp3", "b.mp3", "c.mp3"]);
    exchange.format = ExchangeFormat::Mixxx;
    exchange.playlists[0].unordered = true;
    lab.merge(&exchange);
    exchange.playlists[0].tracks = vec![2, 0, 1];
    let preview = lab.preview(&exchange, ImportMode::Merge);
    assert_eq!(preview.summary().playlists_changed, 0);
    // A new track comes last, and the others stay where they were.
    let more = lab.songs("mixxxdb.sqlite", &["d.mp3", "c.mp3", "b.mp3", "a.mp3"]);
    exchange.tracks = more.tracks;
    exchange.playlists[0].tracks = vec![0, 1, 2, 3];
    let preview = lab.mirror(&exchange);
    assert_eq!(preview.summary().playlists_changed, 1);
    let order: Vec<_> = lab.tree()[0]
        .tracks
        .iter()
        .map(|track| track.path.file_name().unwrap().to_owned())
        .collect();
    assert_eq!(order, ["a.mp3", "b.mp3", "c.mp3", "d.mp3"]);
    // One that is gone is a change.
    exchange.playlists[0].tracks = vec![3, 2, 1];
    let preview = lab.preview(&exchange, ImportMode::Mirror);
    assert_eq!(preview.summary().entries_removed, 1);
    assert_eq!(preview.summary().playlists_changed, 1);
}
