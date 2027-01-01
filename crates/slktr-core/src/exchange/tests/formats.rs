//! Reading and writing files, without a library.

use super::super::*;
use super::{TempDir, slashes};
use crate::track_meta::{BeatGridKind, MusicalKey, path_cache_key};
use std::path::{Path, PathBuf};

const WINDOWS: &str = r"C:\Music\Roots & Culture\Río #1 100% <dub>.mp3";
const NETWORK: &str = r"\\nas\music\King's Set\one drop.wav";
const MAC: &str = "/Volumes/USB STICK/Contents/日本 mix.aiff";
const LINUX: &str = "/home/dj/Música/steppers+vip.flac";

fn path(text: &str) -> PathBuf {
    parse_location(text).unwrap()
}

/// One track for each system, with everything the model can hold.
fn sample() -> LibraryExchange {
    let marker = |start, bpm, beat_in_bar| TempoMarker {
        start,
        bpm,
        beats_per_bar: 4,
        beat_in_bar,
    };
    let cue = |slot, position, label: &str, color| ExchangeCue {
        slot,
        position,
        label: (!label.is_empty()).then(|| label.to_owned()),
        color,
        kind: CueKind::Cue,
    };
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "Sample");
    exchange.tracks = vec![
        ExchangeTrack {
            path: path(WINDOWS),
            title: Some("Río \"Dub\" <1> & more".into()),
            artist: Some("Ñandú Hi-Fi".into()),
            album: Some("Plates '26".into()),
            genre: Some("Dub".into()),
            comments: Some("first line\nsecond line".into()),
            duration: Some(245.0),
            bpm: Some(140.0),
            tempo: vec![marker(0.25, 140.0, 1)],
            key: MusicalKey::parse("8A"),
            rating: Some(5),
            color: Some(0xFF_00_7F),
            cues: vec![
                cue(Some(0), 0.25, "Intro", Some(0x28_E2_14)),
                cue(Some(3), 61.5, "Drop", Some(0xFF_80_00)),
                cue(Some(7), 200.125, "", None),
                cue(None, 30.0, "memory", None),
                ExchangeCue {
                    position: 240.0,
                    kind: CueKind::FadeOut,
                    ..ExchangeCue::default()
                },
            ],
            loops: vec![
                SavedLoop {
                    start: 10.0,
                    end: 14.0,
                    slot: Some(4),
                    label: Some("Skank".into()),
                    color: Some(0x00_FF_00),
                },
                SavedLoop {
                    start: 100.0,
                    end: 103.429,
                    ..SavedLoop::default()
                },
            ],
            ..ExchangeTrack::default()
        },
        ExchangeTrack {
            path: path(NETWORK),
            title: Some("One Drop".into()),
            duration: Some(30.0),
            bpm: Some(70.5),
            tempo: vec![
                marker(0.0, 70.5, 3),
                marker(10.0, 75.25, 1),
                marker(20.0, 80.0, 1),
            ],
            rating: Some(1),
            ..ExchangeTrack::default()
        },
        ExchangeTrack {
            path: path(MAC),
            title: Some("日本 mix".into()),
            key: MusicalKey::parse("F#m"),
            ..ExchangeTrack::default()
        },
        ExchangeTrack {
            path: path(LINUX),
            title: Some("Steppers VIP".into()),
            artist: Some("Test - Unit".into()),
            duration: Some(301.0),
            ..ExchangeTrack::default()
        },
    ];
    let list = |name: &str, tracks: &[usize]| ExchangePlaylist {
        name: name.into(),
        tracks: tracks.to_vec(),
        ..ExchangePlaylist::default()
    };
    exchange.playlists = vec![
        ExchangePlaylist::folder(
            "Sets & more",
            vec![
                list("Warm up", &[0, 3, 0, 1]),
                ExchangePlaylist::folder("Later", vec![list("Empty", &[])]),
            ],
        ),
        list("Warm up", &[2]),
    ];
    exchange
}

fn text_of(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn rekordbox_golden_round_trip() {
    let dir = TempDir::new();
    let target = dir.0.join("export.xml");
    let exchange = sample();
    let report = rekordbox::write(&exchange, &target).unwrap();
    assert_eq!((report.tracks, report.playlists), (4, 3));
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let version = format!("Version=\"{}\"", env!("CARGO_PKG_VERSION"));
    assert_eq!(
        text_of(&target).replace(&version, "Version=\"TEST\""),
        include_str!("golden/rekordbox.xml")
    );
    assert_eq!(dir.names(), ["export.xml"], "no temporary file stays");

    let mut back = rekordbox::read(&target).unwrap();
    assert!(back.complete);
    assert_eq!(back.source.vendor.as_deref(), Some("SLKTR"));
    for (index, track) in back.tracks.iter_mut().enumerate() {
        assert_eq!(track.external_id.take(), Some((index + 1).to_string()));
        // An address has only `/`. Outside Windows, a Windows path keeps it, so that its file name
        // can still be found. The library takes both spellings for one track.
        let sent = &exchange.tracks[index].path;
        assert_eq!(path_cache_key(&track.path), path_cache_key(sent));
        #[cfg(windows)]
        assert_eq!(&track.path, sent);
        track.path.clone_from(sent);
    }
    assert_eq!(back.tracks, exchange.tracks);
    assert_eq!(back.playlists, exchange.playlists);
}

#[test]
fn m3u8_golden_round_trips() {
    let dir = TempDir::new();
    let exchange = sample();
    let target = dir.0.join("set.m3u8");
    let list = &exchange.playlists[0].children[0];
    let report = m3u8::write(&exchange, list, &target, m3u8::PathMode::Absolute).unwrap();
    assert_eq!(report.tracks, 4);
    // Ten details of the first track and three of the second.
    assert_eq!(report.warnings.count(WarningKind::NotInFormat), 13);
    assert_eq!(
        text_of(&target).replace('\\', "/"),
        include_str!("golden/absolute.m3u8")
    );
    let back = m3u8::read(&target).unwrap();
    assert!(back.complete && back.warnings.is_empty());
    assert_eq!(back.playlists[0].tracks, [0, 1, 0, 2], "a repeat stays");
    let first = &back.tracks[0];
    assert_eq!(slashes(&first.path), slashes(&path(WINDOWS)));
    assert_eq!(first.artist.as_deref(), Some("Ñandú Hi-Fi"));
    assert_eq!(first.duration, Some(245.0));

    // From the playlist's own folder, for a drive that moves between systems.
    let music = dir.0.join("Music");
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "USB");
    for name in ["#1 dub.mp3", " space.mp3", "Sub/ñ.flac", "https: no.mp3"] {
        exchange.tracks.push(ExchangeTrack {
            path: music.join(name),
            title: Some("T".into()),
            ..ExchangeTrack::default()
        });
    }
    let mut all = ExchangePlaylist::new("All");
    all.tracks = vec![0, 1, 2];
    let target = dir.write("Lists/usb.m3u8", "old");
    let report = m3u8::write(&exchange, &all, &target, m3u8::PathMode::Relative).unwrap();
    assert!(report.warnings.is_empty());
    assert_eq!(text_of(&target), include_str!("golden/relative.m3u8"));
    let back = m3u8::read(&target).unwrap();
    for (found, track) in back.tracks.iter().zip(&exchange.tracks) {
        assert_eq!(slashes(&found.path), slashes(&track.path));
    }
}

#[test]
fn m3u8_reads_what_other_programs_write() {
    let dir = TempDir::new();
    let list = "#EXTM3U\r\n#EXTENC: UTF-8\r\n#PLAYLIST:X\r\n#EXTINF:12 tvg=\"1\",A - B\r\nSub\\a.mp3\r\n\
                #EXTINF:-1,Live\r\nhttps://example.com/live.mp3\r\nC:\\M\\b.mp3\r\n/home/dj/c.mp3\r\n\
                file:///C:/M/d%20e.mp3";
    let utf16: Vec<u8> = std::iter::once(0xFEFFu16)
        .chain(list.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let bom = format!("\u{feff}{list}");
    for bytes in [list.as_bytes(), bom.as_bytes(), &utf16] {
        let found = m3u8::read(&dir.write("a.m3u", bytes)).unwrap();
        let paths: Vec<String> = found.tracks.iter().map(|t| slashes(&t.path)).collect();
        assert!(paths[0].ends_with("/Sub/a.mp3"), "{paths:?}");
        assert_eq!(paths[1..], ["C:/M/b.mp3", "/home/dj/c.mp3", "C:/M/d e.mp3"]);
        assert_eq!(found.tracks[0].title.as_deref(), Some("B"));
        assert_eq!(
            found.tracks[1].title, None,
            "a skipped entry keeps its own name"
        );
        assert_eq!(found.warnings.count(WarningKind::Stream), 1);
        assert!(found.complete, "a stream was never a file");
    }
    // Western European bytes from an old player.
    let found = m3u8::read(&dir.write("old.m3u", b"/m/caf\xE9.mp3\n")).unwrap();
    assert_eq!(slashes(&found.tracks[0].path), "/m/café.mp3");
    assert_eq!(found.warnings.count(WarningKind::GuessedEncoding), 1);
    assert!(
        !found.complete,
        "names may be wrong, so Mirror must not trust it"
    );
}

#[test]
fn hostile_playlists_are_harmless() {
    let dir = TempDir::new();
    let stream = "#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXTINF:9,\na.ts\n";
    assert!(m3u8::read(&dir.write("hls.m3u8", stream)).is_err());
    let odd =
        "\0\0\n#EXTINF:nan,\n\\\\.\\PhysicalDrive0\nC:\\a\0b.mp3\n../../../../../../../../x.mp3\n";
    let found = m3u8::read(&dir.write("odd.m3u", odd)).unwrap();
    assert!(!found.complete);
    assert!(
        found
            .tracks
            .iter()
            .all(|t| !slashes(&t.path).contains(".."))
    );
    let found = m3u8::read(&dir.write("long.m3u", "a".repeat(2_000_000))).unwrap();
    assert!(found.tracks.is_empty());
    // Two bytes for each entry, and a hundred times that in memory.
    let many = dir.write("many.m3u", "a\n".repeat(1_000_001));
    assert!(m3u8::read(&many).is_err());
    let huge = std::fs::File::create(dir.0.join("huge.m3u")).unwrap();
    huge.set_len(5_000_000_000).unwrap();
    assert!(m3u8::read(&dir.0.join("huge.m3u")).is_err());
}

/// As Rekordbox itself writes it, with the values that need care.
const VENDOR: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<DJ_PLAYLISTS Version="1.0.0">
  <PRODUCT Name="rekordbox" Version="7.0.4" Company="AlphaTheta"/>
  <COLLECTION Entries="3">
    <TRACK TrackID="101" Name="A" Artist="X" Composer="" Album="" Grouping="" Genre="" Kind="MP3 File"
           Size="1" TotalTime="180" DiscNumber="0" TrackNumber="4" Year="2026" AverageBpm="0.00"
           DateAdded="2026-01-01" BitRate="320" SampleRate="44100" Comments="" PlayCount="0" Rating="0"
           Location="file://localhost/C:/Music/a.mp3" Remixer="" Tonality="" Label="" Mix="">
      <POSITION_MARK Name="" Type="0" Start="1.500" Num="-1"/>
      <POSITION_MARK Name="one" Type="0" Start="2.000" Num="0" Red="40" Green="226" Blue="20"/>
      <POSITION_MARK Name="again" Type="0" Start="3.000" Num="0"/>
      <POSITION_MARK Name="" Type="4" Start="4.000" End="8.000" Num="1"/>
      <POSITION_MARK Name="" Type="4" Start="9.000" End="9.000" Num="2"/>
      <POSITION_MARK Name="" Type="0" Start="NaN" Num="3"/>
    </TRACK>
    <TRACK TrackID="102" Name="S" Location="file://localhostsoundcloud:tracks:1" Rating="77" Tonality="Zz"/>
    <TRACK TrackID="103" Name="Web" Location="https://example.com/1"/>
  </COLLECTION>
  <PLAYLISTS>
    <NODE Type="0" Name="ROOT" Count="2">
      <NODE Name="ids" Type="1" KeyType="0" Entries="2"><TRACK Key="101"/><TRACK Key="103"/></NODE>
      <NODE Name="paths" Type="1" KeyType="1" Entries="1">
        <TRACK Key="file://localhost/C:/Music/a.mp3"/>
      </NODE>
    </NODE>
  </PLAYLISTS>
</DJ_PLAYLISTS>"#;

#[test]
fn rekordbox_reads_what_rekordbox_writes() {
    let dir = TempDir::new();
    let found = rekordbox::read(&dir.write("vendor.xml", VENDOR)).unwrap();
    assert_eq!(found.name, "vendor");
    assert_eq!(found.source.vendor.as_deref(), Some("rekordbox"));
    assert_eq!(found.source.vendor_version.as_deref(), Some("7.0.4"));
    assert_eq!(found.tracks.len(), 1);
    let track = &found.tracks[0];
    assert_eq!(
        (track.bpm, track.rating),
        (None, None),
        "not analyzed, not rated"
    );
    let slots: Vec<_> = track.cues.iter().map(|cue| cue.slot).collect();
    assert_eq!(
        slots,
        [None, Some(0), None],
        "the memory cue does not take a pad"
    );
    assert_eq!(track.cues[1].color, Some(0x28_E2_14));
    assert_eq!(track.loops.len(), 1);
    assert_eq!(found.playlists[0].tracks, [0]);
    assert_eq!(found.playlists[1].tracks, [0]);
    let count = |kind| found.warnings.count(kind);
    assert_eq!(count(WarningKind::RepeatedCueSlot), 1);
    assert_eq!(count(WarningKind::InvalidCue), 1);
    assert_eq!(count(WarningKind::InvalidLoop), 1);
    assert!(track.marks_unread, "a dropped mark is not a removed one");
    assert_eq!(
        count(WarningKind::UnsupportedField),
        2,
        "year and track number"
    );
    assert_eq!(count(WarningKind::UnknownPlaylistTrack), 0);
    assert_eq!(count(WarningKind::CountMismatch), 0);
}

#[test]
fn hostile_and_damaged_xml_is_refused() {
    let dir = TempDir::new();
    let read = |text: String| rekordbox::read(&dir.write("bad.xml", text));
    let bomb = "<!DOCTYPE x [<!ENTITY a \"aaaaaaaaaa\"><!ENTITY b \"&a;&a;&a;&a;\">]>";
    let error = read(format!("{bomb}<DJ_PLAYLISTS><COLLECTION/></DJ_PLAYLISTS>")).unwrap_err();
    assert!(error.contains("definitions"), "{error}");
    let secret = "<!DOCTYPE x [<!ENTITY s SYSTEM \"file:///C:/secret\">]>";
    assert!(read(format!("{secret}<DJ_PLAYLISTS/>")).is_err());
    assert!(read("<plist><dict/></plist>".into()).is_err());
    assert!(read("<DJ_PLAYLISTS></DJ_PLAYLISTS>".into()).is_err());
    assert!(read(String::new()).is_err());
    assert!(read("not xml".into()).is_err());
    // Cut off at any point, a file is an error and never a shorter library.
    for cut in (1..VENDOR.trim_end().len()).step_by(61) {
        assert!(read(VENDOR[..cut].to_owned()).is_err(), "cut at {cut}");
    }
    let open = "<NODE Type=\"0\" Name=\"n\">".repeat(100_000);
    let error = read(format!("<DJ_PLAYLISTS><COLLECTION/><PLAYLISTS>{open}")).unwrap_err();
    assert!(error.contains("folders inside"), "{error}");
    let deep = "<a>".repeat(200_000);
    assert!(read(format!("<DJ_PLAYLISTS>{deep}")).is_err());
    let name = "x".repeat(9_000_000);
    assert!(
        read(format!(
            "<DJ_PLAYLISTS><COLLECTION><TRACK Name=\"{name}\"/>"
        ))
        .is_err()
    );

    // An undefined entity loses one value, and Mirror must know.
    let odd = VENDOR.replace("Artist=\"X\"", "Artist=\"&evil;\"");
    let found = read(odd).unwrap();
    assert_eq!(found.tracks[0].artist, None);
    assert_eq!(found.warnings.count(WarningKind::DamagedText), 1);
    assert!(!found.complete);
    assert!(
        !read(VENDOR.replace("Entries=\"3\"", "Entries=\"9\""))
            .unwrap()
            .complete
    );
    assert!(
        !read(VENDOR.replace("Key=\"101\"", "Key=\"999\""))
            .unwrap()
            .complete
    );
}

#[test]
fn a_large_library_reads_and_writes() {
    let dir = TempDir::new();
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "Large");
    for index in 0..50_000 {
        exchange.tracks.push(ExchangeTrack {
            path: path(&format!("/music/{}/track {index}.mp3", index % 500)),
            title: Some(format!("Track {index}")),
            bpm: Some(120.0),
            ..ExchangeTrack::default()
        });
    }
    let mut all = ExchangePlaylist::new("All");
    all.tracks = (0..50_000).rev().collect();
    exchange.playlists.push(all);
    let target = dir.0.join("large.xml");
    // Writing reads the file back, so this covers both.
    assert_eq!(rekordbox::write(&exchange, &target).unwrap().tracks, 50_000);
    let list = dir.0.join("large.m3u8");
    let report = m3u8::write(
        &exchange,
        &exchange.playlists[0],
        &list,
        m3u8::PathMode::Absolute,
    );
    assert_eq!(report.unwrap().tracks, 50_000);
}

#[test]
fn a_failed_export_keeps_the_old_file() {
    let dir = TempDir::new();
    let target = dir.write("export.xml", "old");
    let fail = |check: Result<(), String>, write: std::io::Result<()>| {
        file::replace_checked(
            &target,
            |out| {
                use std::io::Write;
                out.write_all(b"new")?;
                write
            },
            |_| check,
        )
    };
    let error = fail(Err("wrong".into()), Ok(())).unwrap_err();
    assert!(error.contains("was not changed"), "{error}");
    assert!(fail(Ok(()), Err(std::io::ErrorKind::StorageFull.into())).is_err());
    assert_eq!(text_of(&target), "old");
    assert_eq!(dir.names(), ["export.xml"]);
    fail(Ok(()), Ok(())).unwrap();
    assert_eq!(text_of(&target), "new");
}

#[test]
fn rekordbox_export_names_everything_that_does_not_fit() {
    let dir = TempDir::new();
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "Tight");
    let cue = |slot| ExchangeCue {
        slot: Some(slot),
        position: f64::from(slot),
        ..ExchangeCue::default()
    };
    let hot = |slot| SavedLoop {
        start: 1.0,
        end: 2.0,
        slot: Some(slot),
        ..SavedLoop::default()
    };
    exchange.tracks = vec![
        ExchangeTrack {
            path: path("/m/a.mp3"),
            title: Some("bell\u{7}".into()),
            bpm: Some(123.456),
            cues: (0..7).chain([12]).map(cue).collect(),
            loops: vec![hot(0), hot(1)],
            ..ExchangeTrack::default()
        },
        ExchangeTrack {
            path: "relative.mp3".into(),
            ..ExchangeTrack::default()
        },
    ];
    let mut list = ExchangePlaylist::new("L");
    list.tracks = vec![1, 0];
    exchange.playlists.push(list);
    let target = dir.0.join("tight.xml");
    let report = rekordbox::write(&exchange, &target).unwrap();
    let count = |kind| report.warnings.count(kind);
    assert_eq!(count(WarningKind::UnwritablePath), 1);
    assert_eq!(count(WarningKind::RemovedCharacters), 1);
    assert_eq!(count(WarningKind::RoundedTempo), 1);
    assert_eq!(count(WarningKind::MovedSlot), 1);
    assert_eq!(count(WarningKind::MovedToMemory), 2);
    let back = rekordbox::read(&target).unwrap();
    assert_eq!(back.tracks[0].cues.len(), 8, "every cue is still there");
    assert_eq!(back.tracks[0].loops[0].slot, Some(7));
    assert_eq!(back.playlists[0].tracks, [0]);
}

#[test]
fn grids_survive_the_way_through_markers() {
    let tracks = sample().tracks;
    let constant = grid_from_markers(&tracks[0].tempo, None).unwrap();
    assert_eq!(constant.kind, BeatGridKind::Constant);
    assert_eq!(markers_from_grid(&constant), tracks[0].tempo);
    // A marker on the third beat moves the grid to the first downbeat.
    let third = TempoMarker {
        beat_in_bar: 3,
        ..tracks[0].tempo[0]
    };
    let grid = grid_from_markers(&[third], None).unwrap();
    assert!((grid.first_beat_seconds - (0.25 + 2.0 * 60.0 / 140.0)).abs() < 1.0e-9);

    let grid = grid_from_markers(&tracks[1].tempo, tracks[1].duration).unwrap();
    assert_eq!(grid.kind, BeatGridKind::Variable);
    assert_eq!(grid.beats[0], 0.0);
    let second = 2.0 * 60.0 / 70.5;
    assert!(
        (grid.downbeats[0] - second).abs() < 1.0e-9,
        "{:?}",
        grid.downbeats
    );
    let again = grid_from_markers(&markers_from_grid(&grid), tracks[1].duration).unwrap();
    assert_eq!(again.beats.len(), grid.beats.len());
    for (a, b) in again.beats.iter().zip(&grid.beats) {
        assert!((a - b).abs() < 0.001, "{a} {b}");
    }
}

#[test]
fn an_export_follows_a_link_and_leaves_a_locked_file_alone() {
    let dir = TempDir::new();
    let target = dir.write("locked.m3u8", "old");
    let mut locked = std::fs::metadata(&target).unwrap().permissions();
    let open = locked.clone();
    locked.set_readonly(true);
    std::fs::set_permissions(&target, locked).unwrap();
    let error = rekordbox::write(&sample(), &target).unwrap_err();
    std::fs::set_permissions(&target, open).unwrap();
    assert!(error.contains("read-only"), "{error}");
    assert_eq!(text_of(&target), "old");
    #[cfg(unix)]
    {
        let link = dir.0.join("link.xml");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        rekordbox::write(&sample(), &link).unwrap();
        assert!(link.is_symlink());
        assert!(text_of(&target).contains("DJ_PLAYLISTS"));
    }
}
