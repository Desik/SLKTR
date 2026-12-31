//! Made-up `_Serato_` folders, built record by record.

use super::{TempDir, slashes};
use crate::exchange::serato::{
    CrateJob, drive_root, put, read, read_crate, relative, resolve, write,
};
use crate::exchange::{
    ExchangePlaylist, ExchangeTrack, LibraryExchange, LocationError, WarningKind,
};
use crate::track_meta::MusicalKey;
use std::path::{Path, PathBuf};

fn record(tag: &str, data: &[u8]) -> Vec<u8> {
    let mut bytes = tag.as_bytes().to_vec();
    bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
    bytes.extend_from_slice(data);
    bytes
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn field(tag: &str, value: &str) -> Vec<u8> {
    record(tag, &utf16(value))
}

fn crate_file(paths: &[&str]) -> Vec<u8> {
    let mut bytes = field("vrsn", "1.0/Serato ScratchLive Crate");
    // Column settings, which SLKTR does not need.
    bytes.extend(record("osrt", &field("tvcn", "song")));
    for path in paths {
        bytes.extend(record("otrk", &field("ptrk", path)));
    }
    bytes
}

fn database(tracks: &[Vec<Vec<u8>>]) -> Vec<u8> {
    let mut bytes = field("vrsn", "2.0/Serato Scratch LIVE Database");
    for fields in tracks {
        bytes.extend(record("otrk", &fields.concat()));
    }
    bytes
}

/// A library with one track in the database, one that only a crate has, and a stream.
fn library(temp: &TempDir) -> PathBuf {
    let serato = temp.0.join("_Serato_");
    let one = vec![
        field("ttyp", "mp3"),
        field("pfil", "Music/one.mp3"),
        field("tsng", "Öne 日本"),
        field("tart", "Artist"),
        field("talb", "Album"),
        field("tgen", "Dub"),
        field("tcom", "Comment"),
        field("tcmp", "Composer"),
        field("tgrp", ""),
        field("tlen", "03:45.50"),
        field("tbpm", "128.00"),
        field("tkey", "Am"),
        record("ulbl", &[0, 0x99, 0x00, 0x00]),
        record("bmis", &[0]),
    ];
    let stream = vec![field("pfil", "streaming://made-up/1")];
    temp.write("_Serato_/database V2", database(&[one, stream]));
    temp.write(
        "_Serato_/Subcrates/House.crate",
        crate_file(&["Music/one.mp3", "Music/one.mp3", "streaming:made-up:2"]),
    );
    temp.write(
        "_Serato_/Subcrates/House%%Deep.crate",
        crate_file(&["Music/two.wav"]),
    );
    temp.write(
        "_Serato_/Subcrates/Sets%%2025.crate",
        crate_file(&["Music/one.mp3"]),
    );
    temp.write("_Serato_/Subcrates/._House.crate", "Apple's own");
    temp.write("_Serato_/SmartCrates/Fast.scrate", "rules");
    serato
}

fn names(exchange: &LibraryExchange) -> Vec<(usize, String, bool, Vec<usize>)> {
    exchange
        .walk_playlists()
        .into_iter()
        .map(|(depth, p)| (depth, p.name.clone(), p.is_folder, p.tracks.clone()))
        .collect()
}

#[test]
fn a_whole_folder_is_read() {
    let temp = TempDir::new();
    let serato = library(&temp);
    let exchange = read(&serato).unwrap();

    assert!(exchange.complete, "{:?}", exchange.warnings);
    assert_eq!(exchange.tracks.len(), 2);
    let one = &exchange.tracks[0];
    assert!(slashes(&one.path).ends_with("/Music/one.mp3"));
    assert_eq!(one.title.as_deref(), Some("Öne 日本"));
    assert_eq!(one.artist.as_deref(), Some("Artist"));
    assert_eq!(one.album.as_deref(), Some("Album"));
    assert_eq!(one.genre.as_deref(), Some("Dub"));
    assert_eq!(one.comments.as_deref(), Some("Comment"));
    assert_eq!(one.duration, Some(225.5));
    assert_eq!(one.bpm, Some(128.0));
    assert_eq!(one.key, MusicalKey::parse("Am"));
    assert_eq!(one.color, None);
    assert!(exchange.tracks.iter().all(|track| track.marks_unread));
    assert!(exchange.tracks[1].title.is_none());
    assert_eq!(exchange.warnings.count(WarningKind::Stream), 2);
    assert_eq!(exchange.warnings.count(WarningKind::UnsupportedField), 2);
    assert_eq!(exchange.warnings.count(WarningKind::SmartCrate), 1);
    let expected = [
        (0, "House", true, vec![]),
        (1, "House", false, vec![0, 0]),
        (1, "Deep", false, vec![1]),
        (0, "Sets", true, vec![]),
        (1, "2025", false, vec![0]),
    ]
    .map(|(depth, name, folder, tracks)| (depth, name.to_owned(), folder, tracks));
    assert_eq!(names(&exchange), expected);
    assert_eq!(exchange.source.path, serato);
    assert!(exchange.source.size.unwrap() > 300);
    assert!(exchange.source.modified_unix_ms.is_some());

    let single = read_crate(&serato.join("Subcrates/House%%Deep.crate")).unwrap();
    assert!(single.complete);
    assert_eq!(single.tracks[0].path, exchange.tracks[1].path);
    assert_eq!(single.playlists[0].name, "House");
    assert_eq!(single.playlists[0].children[0].name, "Deep");
}

#[test]
fn what_may_be_missing_makes_the_read_incomplete() {
    let temp = TempDir::new();
    let serato = library(&temp);
    let incomplete = |kind| {
        let exchange = read(&serato).unwrap();
        assert!(!exchange.complete);
        assert!(exchange.warnings.count(kind) > 0, "{:?}", exchange.warnings);
        exchange
    };

    let mut cut = crate_file(&["Music/one.mp3", "Music/two.wav"]);
    cut.truncate(cut.len() - 3);
    let broken = temp.write("_Serato_/Subcrates/Cut.crate", cut);
    assert_eq!(incomplete(WarningKind::DamagedRecord).tracks.len(), 2);

    for contents in [
        b"".to_vec(),
        b"RIFF\xFF\xFF\xFF\xFF".to_vec(),
        database(&[]),
    ] {
        std::fs::write(&broken, contents).unwrap();
        incomplete(WarningKind::DamagedRecord);
        assert!(read_crate(&broken).is_err());
    }
    // An odd length is not UTF-16.
    let mut odd = crate_file(&[]);
    odd.extend(record("otrk", &record("ptrk", &[0, 65, 0])));
    std::fs::write(&broken, odd).unwrap();
    incomplete(WarningKind::DamagedRecord);
    std::fs::write(&broken, crate_file(&["", "Music/a\u{7}.mp3"])).unwrap();
    incomplete(WarningKind::UnsupportedLocation);
    std::fs::remove_file(&broken).unwrap();

    temp.write(
        "_Serato_/database V2",
        database(&[vec![field("tsng", "x")]]),
    );
    incomplete(WarningKind::DamagedRecord);
    std::fs::remove_file(serato.join("database V2")).unwrap();
    assert!(!read(&serato).unwrap().complete);

    temp.write("_Serato_/database V2", "<xml/>");
    assert!(read(&serato).unwrap_err().contains("not a Serato database"));
    temp.write("_Serato_/database V2", database(&[]));
    std::fs::remove_dir_all(serato.join("Subcrates")).unwrap();
    assert!(!read(&serato).unwrap().complete);
    assert!(read(&temp.0.join("nothing")).is_err());

    // Every cut of a database is refused or read without a panic.
    let whole = database(&[vec![field("pfil", "a.mp3"), field("tsng", "A")]]);
    for end in 0..whole.len() {
        temp.write("_Serato_/database V2", &whole[..end]);
        let _ = read(&serato);
    }
}

#[test]
fn paths_of_all_systems_stay_on_their_drive() {
    for (folder, root) in [
        (r"C:\Users\dj\Music\_Serato_", r"C:\"),
        (r"\\?\E:\_Serato_", r"E:\"),
        (r"\\nas\music\_Serato_", r"\\nas\music\"),
        ("/Users/dj/Music/_Serato_", "/"),
        ("/Volumes/USB STICK/_Serato_", "/Volumes/USB STICK/"),
        ("/Volumes/USB/Old/_Serato_", "/"),
        ("/media/dj/USB/_Serato_", "/media/dj/USB/"),
        ("/run/media/dj/USB/_Serato_", "/run/media/dj/USB/"),
        ("/mnt/usb/_Serato_", "/mnt/usb/"),
        ("/home/dj/_Serato_", "/"),
    ] {
        assert_eq!(drive_root(folder), root, "{folder}");
    }
    let full = |root, entry| resolve(root, entry).map(|path| slashes(&path));
    assert_eq!(full(r"C:\", "Music/a.mp3").unwrap(), "C:/Music/a.mp3");
    assert_eq!(full(r"C:\", r"..\..\a.mp3").unwrap(), "C:/a.mp3");
    assert_eq!(full(r"C:\", "/Music/a.mp3").unwrap(), "C:/Music/a.mp3");
    assert_eq!(
        full("/Volumes/X/", "../../etc/a.mp3").unwrap(),
        "/Volumes/X/etc/a.mp3"
    );
    assert_eq!(
        full("/", "Users/dj/a%%b.mp3").unwrap(),
        "/Users/dj/a%%b.mp3"
    );
    assert_eq!(full("/", "/Users/dj/a.mp3").unwrap(), "/Users/dj/a.mp3");
    assert_eq!(full(r"C:\", "a.mp3:x"), Err(LocationError::Unsupported));
    assert_eq!(full(r"C:\", ".."), Err(LocationError::Unsupported));
    assert_eq!(full("/", "Streaming:abc"), Err(LocationError::Stream));

    let entry = |folder, path| relative(folder, path);
    assert_eq!(
        entry(r"C:\m\_Serato_", r"c:\m\a.mp3").as_deref(),
        Some("m/a.mp3")
    );
    assert_eq!(entry(r"C:\_Serato_", r"D:\a.mp3"), None);
    assert_eq!(
        entry("/Users/dj/_Serato_", "/Users/dj/a.mp3").as_deref(),
        Some("Users/dj/a.mp3")
    );
    assert_eq!(entry("/Users/dj/_Serato_", "/Volumes/USB/a.mp3"), None);
    assert_eq!(
        entry("/Volumes/USB/_Serato_", "/Volumes/USB/a.mp3").as_deref(),
        Some("a.mp3")
    );
    assert_eq!(entry("/Volumes/USB/_Serato_", "/Volumes/Other/a.mp3"), None);
    assert_eq!(
        entry("/Volumes/USB/x/_Serato_", "/Volumes/USB/a.mp3").as_deref(),
        Some("Volumes/USB/a.mp3")
    );
}

/// Tracks on the drive of `folder`.
fn on_drive(folder: &Path, names: &[&str]) -> LibraryExchange {
    let root = drive_root(&folder.to_string_lossy());
    let mut exchange = LibraryExchange::new(crate::exchange::ExchangeFormat::Slktr, "SLKTR");
    exchange.tracks = names
        .iter()
        .map(|name| ExchangeTrack {
            path: resolve(&root, &format!("Music/{name}")).unwrap(),
            ..ExchangeTrack::default()
        })
        .collect();
    exchange
}

fn list(name: &str, tracks: &[usize]) -> ExchangePlaylist {
    ExchangePlaylist {
        tracks: tracks.to_vec(),
        ..ExchangePlaylist::new(name)
    }
}

fn crates(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder.join("Subcrates"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn crates_survive_a_round_trip_and_nothing_else_changes() {
    let temp = TempDir::new();
    let serato = library(&temp);
    let before = std::fs::read(serato.join("database V2")).unwrap();
    let exchange = read(&serato).unwrap();
    let out = temp.0.join("copy/_Serato_");
    let report = write(&exchange, &out, None).unwrap();

    assert_eq!(report.playlists, 4);
    assert_eq!(report.tracks, 2);
    assert!(report.warnings.count(WarningKind::NotInFormat) > 5);
    assert_eq!(
        crates(&out),
        [
            "House%%Deep.crate",
            "House.crate",
            "Sets%%2025.crate",
            "Sets.crate"
        ]
    );
    let golden = std::fs::read(out.join("Subcrates/House%%Deep.crate")).unwrap();
    let mut expected = field("vrsn", "1.0/Serato ScratchLive Crate");
    expected.extend(record(
        "otrk",
        &field(
            "ptrk",
            &relative(
                &out.to_string_lossy(),
                &exchange.tracks[1].path.to_string_lossy(),
            )
            .unwrap(),
        ),
    ));
    assert_eq!(golden, expected);
    let back = read(&out).unwrap();
    assert_eq!(names(&back), names(&exchange));

    // The same export again is fine, and the database is never touched.
    write(&exchange, &out, None).unwrap();
    write(&exchange, &serato, Some(&temp.0)).unwrap();
    assert_eq!(std::fs::read(serato.join("database V2")).unwrap(), before);
}

#[test]
fn other_contents_are_only_replaced_when_asked() {
    let temp = TempDir::new();
    let out = temp.0.join("_Serato_");
    let mine = temp.write("_Serato_/Subcrates/b.crate", "mine");
    let mut exchange = on_drive(&out, &["one.mp3"]);
    exchange.playlists = vec![list("A", &[0]), list("B", &[0])];

    let error = write(&exchange, &out, None).unwrap_err();
    assert!(
        error.contains("B") && error.contains("Nothing was written"),
        "{error}"
    );
    assert_eq!(crates(&out), ["b.crate"]);
    assert_eq!(std::fs::read(&mine).unwrap(), b"mine");

    // Without a copy nothing is replaced.
    let blocked = temp.write("blocked", "a file, not a folder");
    let error = write(&exchange, &out, Some(&blocked)).unwrap_err();
    assert!(error.starts_with("Nothing was written"), "{error}");
    assert_eq!(crates(&out), ["b.crate"]);
    assert_eq!(std::fs::read(&mine).unwrap(), b"mine");

    let backups = temp.0.join("backups");
    let report = write(&exchange, &out, Some(&backups)).unwrap();
    let copies = report.copies.unwrap();
    assert_eq!(copies.parent().unwrap(), backups);
    assert_eq!(std::fs::read(copies.join("b.crate")).unwrap(), b"mine");
    assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 1);
    // The name that was there stays, whatever its case.
    assert_eq!(crates(&out).len(), 2);
    assert!(read(&out).unwrap().tracks.len() == 1);
}

#[test]
fn a_failure_removes_the_new_crates() {
    let temp = TempDir::new();
    let old = temp.write("Old.crate", "mine");
    let jobs = [
        (temp.0.join("A.crate"), true),
        (old.clone(), false),
        (temp.0.join("gone/B.crate"), true),
    ]
    .map(|(target, new)| CrateJob {
        stem: String::new(),
        target,
        bytes: crate_file(&[]),
        new,
    });
    // Serato wrote to the crate after its copy was made.
    let copies = TempDir::new();
    copies.write("Old.crate", "older");
    let error = put(&jobs, Some(&copies.0)).unwrap_err();
    assert!(error.contains("changed it just now"), "{error}");
    assert_eq!(std::fs::read(&old).unwrap(), b"mine");

    let error = put(&jobs, None).unwrap_err();
    assert!(
        error.contains("Removed the 1 new") && error.contains("1 crate(s)"),
        "{error}"
    );
    assert_eq!(temp.names(), ["Old.crate"]);

    let temp = TempDir::new();
    let out = temp.0.join("_Serato_");
    let mut exchange = on_drive(&out, &["one.mp3"]);
    exchange.playlists = vec![list("A", &[0]), list("B", &[0])];
    std::fs::create_dir_all(out.join("Subcrates/B.crate")).unwrap();
    assert!(write(&exchange, &out, Some(&temp.0)).is_err());
    assert_eq!(crates(&out), ["B.crate"]);
}

#[test]
fn names_and_drives_that_serato_cannot_hold_are_counted() {
    let temp = TempDir::new();
    let out = temp.0.join("_Serato_");
    let mut exchange = on_drive(&out, &["one.mp3", "unused.mp3"]);
    exchange.tracks.push(ExchangeTrack {
        path: PathBuf::from("/Volumes/Elsewhere/two.mp3"),
        ..ExchangeTrack::default()
    });
    let long = "x".repeat(150);
    exchange.playlists = vec![
        list("a/b:c?", &[0, 2]),
        list("In%%side", &[]),
        list("CON", &[]),
        list("dots..", &[]),
        list("Same", &[]),
        list("same", &[]),
        list(&long, &[]),
        ExchangePlaylist::folder("50%", vec![list("%x", &[0])]),
        list("", &[]),
    ];
    let report = write(&exchange, &out, None).unwrap();

    assert_eq!(report.tracks, 1);
    assert_eq!(report.warnings.count(WarningKind::OtherDrive), 1);
    assert_eq!(report.warnings.count(WarningKind::RenamedPlaylist), 9);
    assert_eq!(report.warnings.count(WarningKind::UnlistedTrack), 1);
    let mut expected = vec![
        "a-b-c-.crate".to_owned(),
        "In%side.crate".to_owned(),
        "_CON.crate".to_owned(),
        "dots.crate".to_owned(),
        "Same.crate".to_owned(),
        "same (2).crate".to_owned(),
        format!("{}.crate", "x".repeat(100)),
        "50-.crate".to_owned(),
        "50-%%-x.crate".to_owned(),
        "Untitled.crate".to_owned(),
    ];
    expected.sort();
    assert_eq!(crates(&out), expected);
    // Every crate reads back. There is no database here, so the read is not complete.
    let back = read(&out).unwrap();
    assert_eq!(back.warnings.count(WarningKind::DamagedRecord), 1);
    assert!(!back.complete);
    assert_eq!(back.walk_playlists().len(), expected.len());
}
