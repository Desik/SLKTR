//! Traktor's NML. Every file here is made up.

use super::super::*;
use super::{TempDir, slashes};
use crate::track_meta::MusicalKey;
use std::path::PathBuf;

fn path(text: &str) -> PathBuf {
    parse_location(text).unwrap()
}

fn marker(start: f64, bpm: f64) -> TempoMarker {
    TempoMarker {
        start,
        bpm,
        beats_per_bar: 4,
        beat_in_bar: 1,
    }
}

fn cue(slot: Option<u8>, position: f64, label: &str) -> ExchangeCue {
    ExchangeCue {
        slot,
        position,
        label: (!label.is_empty()).then(|| label.to_owned()),
        ..ExchangeCue::default()
    }
}

fn list(name: &str, tracks: &[usize]) -> ExchangePlaylist {
    ExchangePlaylist {
        name: name.into(),
        tracks: tracks.to_vec(),
        ..ExchangePlaylist::default()
    }
}

const PATHS: [&str; 5] = [
    r"C:\Music\Roots & Culture\ Río #1 <dub>.mp3",
    r"\\nas\music\King's Set\one drop.wav",
    "/Volumes/USB STICK/Contents/日本 mix.aiff",
    "/Users/dj/Music/a.mp3",
    "/home/dj/Música/steppers+vip.flac ",
];

fn sample() -> LibraryExchange {
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "Sample");
    exchange.tracks = PATHS
        .iter()
        .map(|&text| ExchangeTrack {
            // A name that ends in a space, which reading a plain path would cut off.
            path: if text.ends_with(' ') {
                text.into()
            } else {
                path(text)
            },
            ..ExchangeTrack::default()
        })
        .collect();
    let first = &mut exchange.tracks[0];
    first.title = Some("Río \"Dub\" <1> & more".into());
    first.artist = Some("Ñandú Hi-Fi".into());
    first.album = Some("Plates '26".into());
    first.genre = Some("Dub".into());
    first.comments = Some("first line\nsecond line".into());
    first.duration = Some(245.0);
    first.bpm = Some(140.0);
    first.tempo = vec![marker(0.25, 140.0)];
    first.key = MusicalKey::parse("8A");
    first.rating = Some(5);
    first.color = Some(0xFF_80_00);
    first.cues = vec![
        ExchangeCue {
            color: Some(0x28_E2_14),
            ..cue(Some(0), 0.25, "Intro")
        },
        cue(Some(7), 200.125, ""),
        cue(None, 30.0, "memory"),
        ExchangeCue {
            kind: CueKind::FadeOut,
            ..cue(None, 240.0, "")
        },
    ];
    first.loops = vec![
        SavedLoop {
            start: 10.0,
            end: 14.0,
            slot: Some(4),
            label: Some("Skank".into()),
            color: None,
        },
        SavedLoop {
            start: 100.0,
            end: 103.5,
            ..SavedLoop::default()
        },
    ];
    let second = &mut exchange.tracks[1];
    second.bpm = Some(70.5);
    second.tempo = vec![marker(0.0, 70.5), marker(10.0, 75.25)];
    second.key = MusicalKey::parse("F#");
    second.rating = Some(1);
    exchange.playlists = vec![
        ExchangePlaylist::folder(
            "Sets & more",
            vec![
                list("Warm up", &[0, 3, 0, 1]),
                ExchangePlaylist::folder("Later", vec![list("Empty", &[])]),
            ],
        ),
        list("Warm up", &[2, 4]),
        list("_LOOPS", &[]),
    ];
    exchange
}

#[test]
fn golden_round_trip() {
    let dir = TempDir::new();
    let target = dir.0.join("export.nml");
    let exchange = sample();
    let report = traktor::write(&exchange, &target).unwrap();
    assert_eq!((report.tracks, report.playlists), (5, 4));
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        include_str!("golden/traktor.nml")
    );
    assert_eq!(dir.names(), ["export.nml"]);

    let mut back = traktor::read(&target).unwrap();
    assert!(back.complete, "{:?}", back.warnings);
    assert_eq!(back.source.vendor.as_deref(), Some("SLKTR"));
    assert_eq!(back.source.vendor_version.as_deref(), Some("20"));
    for (track, original) in back.tracks.iter_mut().zip(&exchange.tracks) {
        assert!(track.external_id.take().is_some());
        assert_eq!(slashes(&track.path), slashes(&original.path));
        track.path = original.path.clone();
    }
    assert_eq!(back.tracks, exchange.tracks);
    assert_eq!(back.playlists, exchange.playlists);
    // An export of its own may be replaced.
    traktor::write(&exchange, &target).unwrap();
}

/// As Traktor 3 lays a collection out.
const TRAKTOR_3: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="19"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor"></HEAD>
<MUSICFOLDERS></MUSICFOLDERS>
<COLLECTION ENTRIES="3">
<ENTRY MODIFIED_DATE="2026/1/1" AUDIO_ID="AAAA" TITLE="A" ARTIST="X">
  <LOCATION DIR="/:Music/:Dub/:" FILE="a.mp3" VOLUME="C:" VOLUMEID="abc"></LOCATION>
  <ALBUM TRACK="1" TITLE="Plates"></ALBUM>
  <MODIFICATION_INFO AUTHOR_TYPE="user"></MODIFICATION_INFO>
  <INFO BITRATE="320000" GENRE="Dub" LABEL="Lab" COMMENT="hi" KEY="8m" PLAYCOUNT="0" PLAYTIME="181" RANKING="153" FLAGS="12" COLOR="5"></INFO>
  <TEMPO BPM="139.999985" BPM_QUALITY="100.000000"></TEMPO>
  <LOUDNESS PEAK_DB="-1.0"></LOUDNESS>
  <MUSICAL_KEY VALUE="21"></MUSICAL_KEY>
  <CUE_V2 NAME="AutoGrid" DISPL_ORDER="0" TYPE="4" START="250.000000" LEN="0.000000" REPEATS="-1" HOTCUE="0"></CUE_V2>
  <CUE_V2 NAME="n.n." DISPL_ORDER="0" TYPE="0" START="1500.000000" LEN="0.000000" REPEATS="-1" HOTCUE="-1"></CUE_V2>
  <CUE_V2 NAME="In" DISPL_ORDER="0" TYPE="1" START="2000.000000" LEN="0.000000" REPEATS="-1" HOTCUE="1"></CUE_V2>
  <CUE_V2 NAME="Again" DISPL_ORDER="0" TYPE="3" START="3000.000000" LEN="0.000000" REPEATS="-1" HOTCUE="1"></CUE_V2>
  <CUE_V2 NAME="L" DISPL_ORDER="0" TYPE="5" START="4000.000000" LEN="2000.000000" REPEATS="-1" HOTCUE="2"></CUE_V2>
  <CUE_V2 NAME="bad" TYPE="5" START="9000" LEN="0" HOTCUE="3"></CUE_V2>
  <CUE_V2 NAME="bad" TYPE="0" START="NaN" HOTCUE="3"></CUE_V2>
</ENTRY>
<ENTRY TITLE="B"><LOCATION DIR="/:Users/:dj/:" FILE="b.wav" VOLUME="Macintosh HD"></LOCATION></ENTRY>
<ENTRY TITLE="C"><LOCATION DIR="/:" FILE="c.wav" VOLUME="USB"></LOCATION></ENTRY>
</COLLECTION>
<SETS ENTRIES="1"><SET TITLE="Remix"><SLOT><CELL INDEX="0"/></SLOT></SET></SETS>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="4">
<NODE TYPE="PLAYLIST" NAME="_LOOPS"><PLAYLIST ENTRIES="0" TYPE="LIST" UUID="1"></PLAYLIST></NODE>
<NODE TYPE="PLAYLIST" NAME="_RECORDINGS"><PLAYLIST ENTRIES="0" TYPE="LIST" UUID="2"></PLAYLIST></NODE>
<NODE TYPE="SMARTLIST" NAME="Fresh"><SMARTLIST UUID="3"><SEARCH_EXPRESSION VERSION="1" QUERY="$BPM > 1"></SEARCH_EXPRESSION></SMARTLIST></NODE>
<NODE TYPE="PLAYLIST" NAME="Set"><PLAYLIST ENTRIES="3" TYPE="LIST" UUID="4">
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="Macintosh HD/:Users/:dj/:b.wav"></PRIMARYKEY></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="C:/:Music/:Dub/:a.mp3"></PRIMARYKEY></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="USB/:c.wav"></PRIMARYKEY></ENTRY>
</PLAYLIST></NODE>
</SUBNODES></NODE></PLAYLISTS>
</NML>
"#;

#[test]
fn reads_a_traktor_3_collection() {
    let dir = TempDir::new();
    let found = traktor::read(&dir.write("collection.nml", TRAKTOR_3)).unwrap();
    assert!(found.complete, "{:?}", found.warnings);
    assert_eq!(found.source.vendor.as_deref(), Some("Traktor"));
    assert_eq!(found.source.vendor_version.as_deref(), Some("19"));
    let paths: Vec<String> = found.tracks.iter().map(|t| slashes(&t.path)).collect();
    assert_eq!(
        paths,
        [
            "C:/Music/Dub/a.mp3",
            "/Users/dj/b.wav",
            "/Volumes/USB/c.wav"
        ]
    );
    let track = &found.tracks[0];
    assert_eq!(track.album.as_deref(), Some("Plates"));
    assert_eq!(track.duration, Some(181.0));
    assert_eq!(track.rating, Some(3));
    assert_eq!(track.color, Some(0x00_00FF));
    assert_eq!(track.key, MusicalKey::parse("Am"), "21 is A minor");
    assert_eq!(track.tempo, [marker(0.25, 139.999985)]);
    let slots: Vec<_> = track.cues.iter().map(|cue| cue.slot).collect();
    assert_eq!(slots, [Some(0), None, Some(1), None]);
    assert_eq!(track.cues[1].label, None);
    assert_eq!(track.cues[3].kind, CueKind::Load);
    assert_eq!((track.loops[0].start, track.loops[0].end), (4.0, 6.0));
    assert_eq!(found.playlists, [list("Set", &[1, 0, 2])]);
    let count = |kind| found.warnings.count(kind);
    assert_eq!(count(WarningKind::SmartCrate), 1);
    assert_eq!(count(WarningKind::RepeatedCueSlot), 1);
    assert_eq!(count(WarningKind::InvalidLoop), 1);
    assert_eq!(count(WarningKind::InvalidCue), 1);
    assert!(track.marks_unread, "a dropped mark is not a removed one");
    assert_eq!(count(WarningKind::UnsupportedField), 2, "label, remix set");
}

/// As Traktor 4 lays it out: a tempo for each grid marker, cue colors and streams.
const TRAKTOR_4: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<NML VERSION="20"><HEAD COMPANY="www.native-instruments.com" PROGRAM="Traktor Pro 4"/>
<COLLECTION ENTRIES="2">
<ENTRY TITLE="Flex">
  <LOCATION DIR="/:music/:" FILE="f.flac" VOLUME="\\nas"/>
  <TEMPO BPM="120.000000"/>
  <CUE_V2 NAME="AutoGrid" TYPE="4" START="100" LEN="0" HOTCUE="-1"><GRID BPM="120.000000"/></CUE_V2>
  <CUE_V2 NAME="AutoGrid" TYPE="0" START="100" LEN="0" HOTCUE="0" COLOR="#FFFFFF"/>
  <CUE_V2 NAME="Change" TYPE="4" START="60100" LEN="0" HOTCUE="-1"><GRID BPM="128.5"/></CUE_V2>
  <STEMS STEMS="{}"/>
</ENTRY>
<ENTRY TITLE="Web"><LOCATION DIR="/:" FILE="1" VOLUME="beatport://tracks"/></ENTRY>
</COLLECTION>
<PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="1">
<NODE TYPE="PLAYLIST" NAME="Set"><PLAYLIST ENTRIES="4" TYPE="LIST" UUID="1">
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="\\nas/:music/:f.flac"/></ENTRY>
<ENTRY><PRIMARYKEY TYPE="STREAM" KEY="beatport:tracks:1"/></ENTRY>
<ENTRY><PRIMARYKEY TYPE="STEM" KEY="x"/></ENTRY>
<ENTRY><PRIMARYKEY TYPE="TRACK" KEY="beatport://tracks/:1"/></ENTRY>
</PLAYLIST></NODE>
</SUBNODES></NODE></PLAYLISTS>
</NML>
"##;

#[test]
fn reads_a_traktor_4_collection() {
    let dir = TempDir::new();
    let found = traktor::read(&dir.write("four.nml", TRAKTOR_4)).unwrap();
    assert!(found.complete, "{:?}", found.warnings);
    assert_eq!(found.source.vendor.as_deref(), Some("Traktor Pro 4"));
    assert_eq!(found.tracks.len(), 1);
    let track = &found.tracks[0];
    assert_eq!(slashes(&track.path), "//nas/music/f.flac");
    assert_eq!(track.tempo, [marker(0.1, 120.0), marker(60.1, 128.5)]);
    assert_eq!(
        track.cues.len(),
        1,
        "grid markers without a pad are no cues"
    );
    assert_eq!(track.cues[0].color, Some(0xFF_FFFF));
    assert_eq!(found.playlists, [list("Set", &[0])]);
    assert_eq!(found.warnings.count(WarningKind::VariableTempo), 1);
    assert_eq!(found.warnings.count(WarningKind::Stream), 2);
    assert_eq!(found.warnings.count(WarningKind::UnsupportedField), 2);
}

#[test]
fn hostile_and_damaged_files() {
    let dir = TempDir::new();
    let read = |text: &str| traktor::read(&dir.write("bad.nml", text));
    assert!(read("").is_err());
    assert!(read("not xml").is_err());
    assert!(read("<DJ_PLAYLISTS><COLLECTION/></DJ_PLAYLISTS>").is_err());
    assert!(read("<NML VERSION=\"19\"></NML>").is_err());
    let error = read("<!DOCTYPE x [<!ENTITY a \"a\">]><NML><COLLECTION/></NML>").unwrap_err();
    assert!(error.contains("definitions"), "{error}");
    for cut in (1..TRAKTOR_3.trim_end().len()).step_by(83) {
        if let Some(part) = TRAKTOR_3.get(..cut) {
            assert!(read(part).is_err(), "cut at {cut}");
        }
    }
    let open = "<NODE TYPE=\"FOLDER\" NAME=\"n\">".repeat(100_000);
    let error = read(&format!("<NML><PLAYLISTS>{open}")).unwrap_err();
    assert!(error.contains("folders inside"), "{error}");
    let name = "x".repeat(9_000_000);
    assert!(read(&format!("<NML><COLLECTION><ENTRY TITLE=\"{name}\"/>")).is_err());

    // Whatever might be missing from a read must be said.
    for (from, to) in [
        ("COLLECTION ENTRIES=\"3\"", "COLLECTION ENTRIES=\"4\""),
        ("SUBNODES COUNT=\"4\"", "SUBNODES COUNT=\"5\""),
        ("PLAYLIST ENTRIES=\"3\"", "PLAYLIST ENTRIES=\"4\""),
        ("KEY=\"USB/:c.wav\"", "KEY=\"USB/:gone.wav\""),
        ("TYPE=\"SMARTLIST\"", "TYPE=\"NEWKIND\""),
        ("VOLUME=\"USB\"", "VOLUME=\"\""),
        ("VOLUME=\"USB\"", "VOLUME=\"..\""),
        ("FILE=\"c.wav\"", "FILE=\"../c.wav\""),
        ("DIR=\"/:\" FILE=\"c.wav\"", "DIR=\"x\" FILE=\"c.wav\""),
        ("FILE=\"c.wav\"", "FILE=\"a&#7;.wav\""),
        ("TITLE=\"C\"", "TITLE=\"&gone;\""),
    ] {
        assert!(TRAKTOR_3.contains(from), "{from}");
        let found = read(&TRAKTOR_3.replacen(from, to, 1)).unwrap();
        assert!(!found.complete, "{to}");
    }
    let drive = TRAKTOR_3.replace("FILE=\"a.mp3\"", "FILE=\"a.mp3:hidden\"");
    let found = read(&drive).unwrap();
    assert_eq!(found.warnings.count(WarningKind::UnsupportedLocation), 1);
}

#[test]
fn export_names_what_does_not_fit() {
    let dir = TempDir::new();
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "Tight");
    let track = ExchangeTrack {
        path: path("/m/a.mp3"),
        title: Some("bell\u{7}".into()),
        color: Some(0xFA_00_90),
        // Half a second before the audio, on the third beat.
        tempo: vec![TempoMarker {
            beat_in_bar: 3,
            ..marker(-1.5, 120.0)
        }],
        cues: (0..10).map(|n| cue(Some(n), f64::from(n), "")).collect(),
        ..ExchangeTrack::default()
    };
    exchange.tracks = vec![
        track.clone(),
        ExchangeTrack {
            path: "relative.mp3".into(),
            ..ExchangeTrack::default()
        },
        ExchangeTrack {
            path: path("/Volumes/Macintosh HD/m/a.mp3"),
            ..ExchangeTrack::default()
        },
    ];
    exchange.playlists.push(list("L", &[1, 2, 0]));
    let target = dir.0.join("tight.nml");
    let report = traktor::write(&exchange, &target).unwrap();
    let count = |kind| report.warnings.count(kind);
    assert_eq!(count(WarningKind::UnwritablePath), 1);
    assert_eq!(count(WarningKind::RemovedCharacters), 1);
    assert_eq!(count(WarningKind::MovedToMemory), 2);
    assert_eq!(count(WarningKind::NotInFormat), 2, "color, second entry");
    let back = traktor::read(&target).unwrap();
    assert_eq!(back.source.vendor_version.as_deref(), Some("19"));
    assert_eq!(back.tracks[0].cues.len(), 10, "every cue is still there");
    assert_eq!(back.tracks[0].color, Some(0xFF_00FF));
    assert_eq!(back.tracks[0].tempo, [marker(1.5, 120.0)]);
    assert_eq!(back.playlists[0].tracks, [0, 0]);
}

#[test]
fn never_replaces_a_collection_of_traktor() {
    let dir = TempDir::new();
    let exchange = sample();
    for (name, text) in [
        ("collection.nml", TRAKTOR_3),
        ("renamed.xml", TRAKTOR_4),
        ("cut.nml", &TRAKTOR_3[..60]),
        ("empty.nml", ""),
    ] {
        let target = dir.write(name, text);
        let error = traktor::write(&exchange, &target).unwrap_err();
        assert!(error.contains("not written by SLKTR"), "{error}");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), text);
    }
}
