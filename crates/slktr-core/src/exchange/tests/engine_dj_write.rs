//! New Engine DJ databases, read back with the reader of this crate.

use super::super::engine_dj::{Unpacker, database_id, read};
use super::super::engine_dj_write::{Audio, Written, check, write};
use super::super::*;
use super::{TempDir, contents, names, slashes};
use crate::track_meta::MusicalKey;
use rusqlite::Connection;
use std::cell::Cell;
use std::path::PathBuf;

const RATE: f64 = 44_100.0;

struct Drive {
    root: TempDir,
    file: PathBuf,
}

impl Drive {
    fn new() -> Self {
        let root = TempDir::new();
        let folder = root.0.join("Engine Library/Database2");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("m.db");
        Self { root, file }
    }

    fn files(&self) -> Vec<String> {
        std::fs::read_dir(self.file.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn write(&self, exchange: &LibraryExchange, paths: &[Option<String>]) -> Written {
        let written = write(
            exchange,
            paths,
            &vec![1000; paths.len()],
            &audio(paths.len()),
            &self.file,
            &|| false,
        )
        .unwrap();
        check(exchange, paths, &self.file).unwrap();
        assert_eq!(self.files(), ["m.db"]);
        written
    }

    fn database(&self) -> Connection {
        Connection::open(&self.file).unwrap()
    }
}

/// Five minutes each.
fn audio(count: usize) -> Vec<Option<Audio>> {
    (0..count)
        .map(|_| {
            Some(Audio {
                sample_rate: 44_100,
                samples: 300 * 44_100,
                bitrate: Some(320),
            })
        })
        .collect()
}

fn exchange(tracks: Vec<ExchangeTrack>, playlists: Vec<ExchangePlaylist>) -> LibraryExchange {
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "Test");
    exchange.tracks = tracks;
    exchange.playlists = playlists;
    exchange
}

fn paths(paths: &[&str]) -> Vec<Option<String>> {
    paths.iter().map(|path| Some((*path).to_owned())).collect()
}

fn list(name: &str, tracks: &[usize]) -> ExchangePlaylist {
    ExchangePlaylist {
        tracks: tracks.to_vec(),
        ..ExchangePlaylist::new(name)
    }
}

fn cue(slot: Option<u8>, position: f64, label: &str) -> ExchangeCue {
    ExchangeCue {
        slot,
        position,
        label: Some(label.into()).filter(|label: &String| !label.is_empty()),
        color: Some(0x11_22_33),
        ..ExchangeCue::default()
    }
}

fn marker(start: f64, bpm: f64) -> TempoMarker {
    TempoMarker {
        start,
        bpm,
        beats_per_bar: 4,
        beat_in_bar: 1,
    }
}

#[test]
fn tracks_marks_and_playlists_come_back_in_order() {
    let mut first = ExchangeTrack {
        title: Some("Río 100% #1".into()),
        artist: Some("日本".into()),
        album: Some("B".into()),
        genre: Some("Dub".into()),
        comments: Some("C".into()),
        bpm: Some(120.0),
        rating: Some(4),
        key: MusicalKey::parse("Am"),
        // The second tempo starts 64 beats after the first marker.
        tempo: vec![marker(0.25, 120.0), marker(32.25, 128.0)],
        ..ExchangeTrack::default()
    };
    first.cues = (0..10)
        .map(|at| cue((at < 2).then_some(at * 7), f64::from(at), "Cue"))
        .collect();
    first.cues.push(cue(None, 2.5, "Main cue"));
    first.loops = vec![
        SavedLoop {
            start: 8.0,
            end: 12.0,
            slot: Some(3),
            label: Some("Out".into()),
            color: None,
        },
        SavedLoop {
            start: 20.0,
            end: 24.0,
            ..SavedLoop::default()
        },
    ];
    let tracks = vec![
        first,
        ExchangeTrack::default(),
        ExchangeTrack::default(),
        ExchangeTrack::default(),
    ];
    let playlists = vec![
        list("Zulu", &[2, 1, 0, 3, 2]),
        ExchangePlaylist::folder(
            "Sets",
            vec![
                list("Warm up", &[0, 2]),
                ExchangePlaylist::folder("Deep", vec![list("Late", &[2])]),
                list("Warm up", &[]),
            ],
        ),
        list("A;B", &[]),
    ];
    let exchange = exchange(tracks, playlists);
    let mut paths = paths(&[
        "Music/Río 100% #1.mp3",
        "Music/two.FLAC",
        "Music/日本.aiff",
        "",
    ]);
    paths[3] = None;

    let drive = Drive::new();
    let written = drive.write(&exchange, &paths);
    assert_eq!((written.tracks, written.playlists), (3, 7));
    assert_eq!(written.uuid.len(), 36);
    assert_eq!(&written.uuid[14..15], "4");
    // Ten cues for eight pads, one repeat in a list, and two names.
    assert_eq!(written.warnings.count(WarningKind::MovedToMemory), 2);
    assert_eq!(written.warnings.count(WarningKind::NotInFormat), 1);
    assert_eq!(written.warnings.count(WarningKind::RenamedPlaylist), 2);

    let back = read(&drive.file, &|| false).unwrap();
    assert!(back.complete, "{:?}", back.warnings);
    assert_eq!(
        names(&back),
        [
            (0, "Zulu", false, vec![2, 1, 0]),
            (0, "Sets", true, vec![]),
            (1, "Warm up", false, vec![0, 2]),
            (1, "Deep", true, vec![]),
            (2, "Late", false, vec![2]),
            (1, "Warm up (2)", false, vec![]),
            (0, "A,B", false, vec![]),
        ]
    );
    let root = slashes(&drive.root.0);
    assert_eq!(
        slashes(&back.tracks[0].path),
        format!("{root}/Music/Río 100% #1.mp3")
    );
    let one = &back.tracks[0];
    let slots: Vec<Option<u8>> = one.cues.iter().map(|cue| cue.slot).collect();
    assert_eq!(
        slots,
        [0, 1, 2, 3, 4, 5, 6, 7]
            .map(Some)
            .into_iter()
            .chain([None])
            .collect::<Vec<_>>()
    );
    assert_eq!(one.cues[7].position, 1.0, "its own pad");
    assert_eq!(one.cues[8].position, 2.5);
    assert_eq!((one.loops[0].slot, one.loops[1].slot), (Some(0), Some(3)));
    assert_eq!(one.loops[1].end, 12.0);
    let found: Vec<(f64, f64)> = one.tempo.iter().map(|m| (m.start, m.bpm)).collect();
    assert!((found[0].0 - 0.25).abs() < 1e-9 && (found[0].1 - 120.0).abs() < 1e-9);
    assert!((found[1].0 - 32.25).abs() < 1e-9 && (found[1].1 - 128.0).abs() < 1e-9);

    let database = drive.database();
    let text = |sql: &str| -> String { database.query_row(sql, [], |row| row.get(0)).unwrap() };
    assert_eq!(text("PRAGMA integrity_check"), "ok");
    assert_eq!(text("PRAGMA journal_mode"), "delete");
    assert_eq!(
        text("SELECT path FROM Track WHERE id = 2"),
        "../Music/two.FLAC"
    );
    assert_eq!(text("SELECT fileType FROM Track WHERE id = 2"), "flac");
    assert_eq!(
        text("SELECT path FROM PlaylistPath WHERE id = 5"),
        "Sets;Deep;Late;"
    );
    let number = |sql: &str| -> i64 { database.query_row(sql, [], |row| row.get(0)).unwrap() };
    assert_eq!(number("SELECT count(*) FROM ChangeLog"), 0);
    let count = "SELECT count(*) FROM sqlite_master WHERE type = ";
    assert_eq!(
        number(&format!("{count} 'table' AND name != 'sqlite_sequence'")),
        8
    );
    assert_eq!(number(&format!("{count} 'view'")), 4);
    assert_eq!(number(&format!("{count} 'trigger'")), 21);
    assert!(
        database
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query([])
            .unwrap()
            .next()
            .unwrap()
            .is_none()
    );
}

#[test]
fn every_key_has_its_number() {
    let order = "C Am G Em D Bm A F#m E C#m B G#m F# D#m Db Bbm Ab Fm Eb Cm Bb Gm F Dm";
    let tracks: Vec<ExchangeTrack> = order
        .split(' ')
        .map(|name| ExchangeTrack {
            key: MusicalKey::parse(name),
            ..ExchangeTrack::default()
        })
        .collect();
    let paths: Vec<Option<String>> = (0..24).map(|at| Some(format!("{at}.mp3"))).collect();
    let drive = Drive::new();
    drive.write(&exchange(tracks, Vec::new()), &paths);
    let database = drive.database();
    let mut statement = database
        .prepare("SELECT key FROM Track ORDER BY id")
        .unwrap();
    let keys: Vec<i64> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(keys, (0..24).collect::<Vec<i64>>());
}

#[test]
fn packed_values_have_the_layout_of_engine_dj() {
    let track = ExchangeTrack {
        key: MusicalKey::parse("G"),
        cues: vec![cue(Some(0), 1.0, "A")],
        loops: vec![SavedLoop {
            start: 2.0,
            end: 4.0,
            slot: Some(0),
            label: None,
            color: Some(0x01_02_03),
        }],
        tempo: vec![marker(0.25, 120.0)],
        ..ExchangeTrack::default()
    };
    let drive = Drive::new();
    drive.write(&exchange(vec![track], Vec::new()), &paths(&["a.mp3"]));
    let [data, grid, cues, loops]: [Vec<u8>; 4] = drive
        .database()
        .query_row(
            "SELECT trackData, beatData, quickCues, loops FROM Track",
            [],
            |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
        )
        .unwrap();
    let open = |packed: &[u8]| Unpacker::default().unpack(packed, 1 << 20).unwrap();
    let samples = 300 * 44_100u64;

    let mut wanted = RATE.to_be_bytes().to_vec();
    wanted.extend(samples.to_be_bytes());
    wanted.extend(2u32.to_be_bytes());
    wanted.extend([0; 24]);
    assert_eq!(open(&data), wanted);

    // Beat -4 is one bar before the beat at 0.25 s. 600 beats later is the first one past the end.
    let mut wanted = RATE.to_be_bytes().to_vec();
    wanted.extend((samples as f64).to_be_bytes());
    wanted.push(1);
    for _ in 0..2 {
        wanted.extend(2u64.to_be_bytes());
        for (seconds, beat, until) in [(-1.75, -4i64, 604i32), (300.25, 600, 0)] {
            wanted.extend((seconds * RATE).to_le_bytes());
            wanted.extend(beat.to_le_bytes());
            wanted.extend(until.to_le_bytes());
            wanted.extend([0; 4]);
        }
    }
    wanted.extend([0; 9]);
    assert_eq!(open(&grid), wanted);

    let mut wanted = 8u64.to_be_bytes().to_vec();
    wanted.extend([1, b'A']);
    wanted.extend(RATE.to_be_bytes());
    wanted.extend([0xFF, 0x11, 0x22, 0x33]);
    for _ in 1..8 {
        wanted.push(0);
        wanted.extend((-1f64).to_be_bytes());
        wanted.extend([0; 4]);
    }
    wanted.extend([0; 17]);
    assert_eq!(open(&cues), wanted);

    let mut wanted = 8u64.to_le_bytes().to_vec();
    wanted.push(0);
    wanted.extend((2.0 * RATE).to_le_bytes());
    wanted.extend((4.0 * RATE).to_le_bytes());
    wanted.extend([1, 1, 0xFF, 1, 2, 3]);
    for _ in 1..8 {
        wanted.push(0);
        wanted.extend((-1f64).to_le_bytes());
        wanted.extend((-1f64).to_le_bytes());
        wanted.extend([0; 6]);
    }
    assert_eq!(loops, wanted);
}

#[test]
fn bad_values_never_reach_the_file() {
    let bad = ExchangeTrack {
        title: Some("A\0B\n".into()),
        artist: Some("\t".into()),
        bpm: Some(f64::NAN),
        duration: Some(-3.0),
        rating: Some(9),
        cues: vec![
            cue(Some(0), f64::NAN, ""),
            cue(Some(1), -1.0, ""),
            cue(Some(2), 1.0e9, ""),
        ],
        loops: vec![SavedLoop {
            start: 5.0,
            end: f64::INFINITY,
            ..SavedLoop::default()
        }],
        tempo: vec![
            marker(f64::NAN, 120.0),
            marker(1.0, 0.0),
            marker(-2.0, 90.0),
        ],
        ..ExchangeTrack::default()
    };
    let drive = Drive::new();
    let written = drive.write(&exchange(vec![bad], Vec::new()), &paths(&["a.mp3"]));
    for (kind, count) in [
        (WarningKind::InvalidCue, 3),
        (WarningKind::InvalidLoop, 1),
        (WarningKind::InvalidTempo, 3),
        (WarningKind::InvalidBpm, 1),
        (WarningKind::InvalidRating, 1),
    ] {
        assert_eq!(written.warnings.count(kind), count, "{kind:?}");
    }
    let back = read(&drive.file, &|| false).unwrap();
    assert!(back.complete, "{:?}", back.warnings);
    let track = &back.tracks[0];
    assert_eq!(track.title.as_deref(), Some("AB"));
    assert_eq!((track.bpm, &track.artist), (None, &None));
    assert_eq!(track.duration, Some(300.0), "from the audio");
    assert!(track.cues.is_empty() && track.loops.is_empty() && track.tempo.is_empty());
}

#[test]
fn a_track_without_known_audio_has_no_packed_values() {
    let track = ExchangeTrack {
        cues: vec![cue(Some(0), 1.0, "")],
        tempo: vec![marker(0.0, 120.0)],
        ..ExchangeTrack::default()
    };
    let exchange = exchange(vec![track], Vec::new());
    let paths = paths(&["a.mp3"]);
    let drive = Drive::new();
    let written = write(&exchange, &paths, &[1], &[None], &drive.file, &|| false).unwrap();
    check(&exchange, &paths, &drive.file).unwrap();
    assert_eq!(written.warnings.count(WarningKind::NotInFormat), 2);
    let empty: bool = drive
        .database()
        .query_row(
            "SELECT coalesce(trackData, beatData, quickCues, loops) IS NULL FROM Track",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(empty);
}

#[test]
fn database_id_reads_the_uuid_without_touching_the_file() {
    let drive = Drive::new();
    let exchange = exchange(vec![ExchangeTrack::default()], Vec::new());
    let written = drive.write(&exchange, &paths(&["a.mp3"]));
    let before = contents(&drive.root.0);
    assert_eq!(database_id(&drive.file).unwrap(), written.uuid);
    assert_eq!(contents(&drive.root.0), before, "the drive changed");
    assert_eq!(drive.files(), ["m.db"]);

    // Missing, garbage, and databases without exactly one UUID are refused.
    let missing = TempDir::new();
    let folder = missing.0.join("Engine Library/Database2");
    std::fs::create_dir_all(&folder).unwrap();
    let garbage = folder.join("m.db");
    assert!(database_id(&garbage).is_err());
    std::fs::write(&garbage, b"not a database at all").unwrap();
    let before = contents(&missing.0);
    assert!(database_id(&garbage).is_err());
    assert_eq!(contents(&missing.0), before);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);

    let schema = "CREATE TABLE Information (id INTEGER PRIMARY KEY, uuid TEXT, \
                  schemaVersionMajor INTEGER, schemaVersionMinor INTEGER, schemaVersionPatch INTEGER)";
    for sql in [
        "CREATE TABLE Something (x INTEGER)".to_owned(),
        schema.to_owned(),
        format!("{schema}; INSERT INTO Information VALUES (1, '', 2, 18, 0)"),
        format!("{schema}; INSERT INTO Information VALUES (1, 'a', 2, 18, 0), (2, 'b', 2, 18, 0)"),
    ] {
        let temp = TempDir::new();
        let path = temp.0.join("Engine Library/Database2/m.db");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        {
            let connection = Connection::open(&path).unwrap();
            connection.execute_batch(&sql).unwrap();
        }
        let before = contents(&temp.0);
        assert!(database_id(&path).is_err(), "{sql}");
        assert_eq!(contents(&temp.0), before, "{sql}");
        let files: Vec<String> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(files, ["m.db"], "{sql}");
    }
}

#[test]
fn playlist_chains_follow_the_source_order() {
    let tracks = (0..4).map(|_| ExchangeTrack::default()).collect();
    let playlists = vec![
        list("A", &[2, 0, 1]),
        ExchangePlaylist::folder("Folder", vec![list("B", &[3, 1]), list("C", &[0])]),
        list("D", &[1, 2]),
    ];
    let exchange = exchange(tracks, playlists);
    let paths = paths(&["0.mp3", "1.mp3", "2.mp3", "3.mp3"]);
    let drive = Drive::new();
    let written = drive.write(&exchange, &paths);
    let database = drive.database();

    let mut statement = database
        .prepare("SELECT id, title, parentListId, nextListId FROM Playlist ORDER BY id")
        .unwrap();
    let rows: Vec<(i64, String, i64, i64)> = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let chain = |parent: i64| -> Vec<String> {
        let siblings: Vec<&(i64, String, i64, i64)> =
            rows.iter().filter(|row| row.2 == parent).collect();
        let start = siblings
            .iter()
            .find(|row| !siblings.iter().any(|other| other.3 == row.0))
            .unwrap_or_else(|| panic!("no start for parent {parent}"));
        let mut order = Vec::new();
        let mut id = start.0;
        while id != 0 {
            let row = siblings.iter().find(|row| row.0 == id).unwrap();
            order.push(row.1.clone());
            id = row.3;
        }
        order
    };
    assert_eq!(chain(0), ["A", "Folder", "D"]);
    let folder = rows.iter().find(|row| row.1 == "Folder").unwrap().0;
    assert_eq!(chain(folder), ["B", "C"]);

    let id_of = |title: &str| rows.iter().find(|row| row.1 == title).unwrap().0;
    for (title, wanted) in [
        ("A", vec![3i64, 1, 2]),
        ("B", vec![4, 2]),
        ("C", vec![1]),
        ("D", vec![2, 3]),
    ] {
        let list_id = id_of(title);
        let mut statement = database
            .prepare(
                "SELECT id, trackId, databaseUuid, nextEntityId FROM PlaylistEntity \
                 WHERE listId = ?1 ORDER BY id",
            )
            .unwrap();
        let entries: Vec<(i64, i64, String, i64)> = statement
            .query_map([list_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(entries.len(), wanted.len(), "{title}");
        assert!(entries.iter().all(|entry| entry.2 == written.uuid));
        let start = entries
            .iter()
            .find(|entry| !entries.iter().any(|other| other.3 == entry.0))
            .unwrap_or_else(|| panic!("no start for {title}"));
        let mut order = Vec::new();
        let mut id = start.0;
        while id != 0 {
            let entry = entries.iter().find(|entry| entry.0 == id).unwrap();
            order.push(entry.1);
            id = entry.3;
        }
        assert_eq!(order, wanted, "{title}");
    }
    let folder_entries: i64 = database
        .query_row(
            "SELECT count(*) FROM PlaylistEntity WHERE listId = ?1",
            [folder],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(folder_entries, 0);
}

#[test]
fn check_rejects_a_tampered_database() {
    let track = ExchangeTrack {
        title: Some("Original".into()),
        ..ExchangeTrack::default()
    };
    let first = exchange(vec![track], vec![list("A", &[0])]);
    let one = paths(&["a.mp3"]);
    let drive = Drive::new();
    drive.write(&first, &one);
    {
        let database = drive.database();
        database
            .execute("UPDATE Track SET title = 'Tampered' WHERE id = 1", [])
            .unwrap();
    }
    let error = check(&first, &one, &drive.file).unwrap_err();
    assert!(error.contains("does not read back as written"), "{error}");

    // A cut playlist chain is noticed too.
    let second = exchange(
        vec![ExchangeTrack::default(), ExchangeTrack::default()],
        vec![list("A", &[0, 1])],
    );
    let two = paths(&["0.mp3", "1.mp3"]);
    let drive = Drive::new();
    drive.write(&second, &two);
    {
        let database = drive.database();
        database
            .execute(
                "UPDATE PlaylistEntity SET nextEntityId = 0 WHERE id = 1",
                [],
            )
            .unwrap();
    }
    assert!(check(&second, &two, &drive.file).is_err());
}

#[test]
fn an_empty_library_works_and_nothing_is_overwritten_or_left_behind() {
    let empty = exchange(Vec::new(), Vec::new());
    let drive = Drive::new();
    let written = drive.write(&empty, &[]);
    assert_eq!((written.tracks, written.playlists), (0, 0));
    let before = std::fs::read(&drive.file).unwrap();
    assert!(write(&empty, &[], &[], &[], &drive.file, &|| false).is_err());
    assert_eq!(std::fs::read(&drive.file).unwrap(), before);

    let some = exchange(vec![ExchangeTrack::default()], vec![list("A", &[0])]);
    let paths = paths(&["a.mp3"]);
    // Cancelled at the start, at the track, at the list and before the end.
    for after in 0..4 {
        let drive = Drive::new();
        let asked = Cell::new(0);
        let cancelled = || asked.replace(asked.get() + 1) >= after;
        let result = write(&some, &paths, &[1], &audio(1), &drive.file, &cancelled);
        assert!(result.is_err(), "{after}");
        assert!(drive.files().is_empty(), "{:?}", drive.files());
    }
}
