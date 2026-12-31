//! Made-up VirtualDJ databases and lists.

use super::super::*;
use super::import::Lab;
use super::{TempDir, contents, link, names, slashes};
use crate::track_meta::MusicalKey;
use std::path::PathBuf;

const DATABASE: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<VirtualDJ_Database Version="2024">
 <Song FilePath="C:\Music\Río &amp; #1.mp3" FileSize="123">
  <Tags Author="A" Title="One" Album="B" Genre="Dub" Year="2001" Stars="4" Bpm="0.5" Key="C" />
  <Infos SongLength="245.5" FirstSeen="1" UserColor="#FF112233" />
  <Comment>King &amp; Queen</Comment>
  <Scan Version="801" Bpm="0.468750" Key="Am" />
  <Poi Pos="0.0" Type="automix" Point="realStart" />
  <Poi Pos="9.0" Type="automix" Point="cutStart" />
  <Poi Pos="0.25" Type="beatgrid" />
  <Poi Name="Drop" Pos="1.5" Num="1" Color="4279312947" />
  <Poi Pos="60" Type="cue" Num="8" />
  <Poi Pos="70" Type="cue" />
  <Poi Name="Loop" Pos="8" Type="loop" Size="8" Slot="3" />
  <Poi Pos="5" Type="remix" />
 </Song>
 <Song FilePath="/Users/dj/Music/日本.aiff">
  <Tags Title="Three" Bpm="0.5" Key="F#m" Stars="9" />
  <Scan Phase="0.1" />
 </Song>
 <Song FilePath="D:\Sets\two.flac"><Tags Bpm="128.0" /></Song>
 <Song FilePath="netsearch://td123" Flag="256"><Tags Title="Online" /></Song>
</VirtualDJ_Database>
"##;

struct Library(TempDir);

impl Library {
    fn new(database: &str) -> Self {
        let dir = TempDir::new();
        dir.write("database.xml", database);
        std::fs::create_dir(dir.0.join("MyLists")).unwrap();
        Self(dir)
    }

    fn database(&self) -> PathBuf {
        self.0.0.join("database.xml")
    }

    fn read(&self) -> Result<LibraryExchange, String> {
        let before = contents(&self.0.0);
        let result = virtual_dj::read(&self.database(), &|| false);
        assert_eq!(contents(&self.0.0), before, "the source changed");
        result
    }
}

fn song(path: &str, inside: &str) -> String {
    format!(
        "<VirtualDJ_Database Version=\"8\"><Song FilePath=\"{path}\">{inside}</Song>\
         </VirtualDJ_Database>"
    )
}

fn list(songs: &[(&str, u32)]) -> String {
    let songs: String = songs
        .iter()
        .map(|(path, index)| format!("<song path=\"{path}\" title=\"T\" idx=\"{index}\" />"))
        .collect();
    format!("<VirtualFolder noDuplicates=\"no\" ordered=\"yes\">{songs}</VirtualFolder>")
}

#[test]
fn a_database_reads_with_its_points() {
    let exchange = Library::new(DATABASE).read().unwrap();
    assert!(exchange.complete, "{:?}", exchange.warnings);
    assert_eq!(exchange.source.vendor_version.as_deref(), Some("2024"));
    let paths: Vec<String> = exchange.tracks.iter().map(|t| slashes(&t.path)).collect();
    assert_eq!(
        paths,
        [
            "C:/Music/Río & #1.mp3",
            "/Users/dj/Music/日本.aiff",
            "D:/Sets/two.flac",
        ]
    );
    let one = &exchange.tracks[0];
    assert_eq!(one.title.as_deref(), Some("One"));
    assert_eq!(one.artist.as_deref(), Some("A"));
    assert_eq!(one.album.as_deref(), Some("B"));
    assert_eq!(one.genre.as_deref(), Some("Dub"));
    assert_eq!(one.comments.as_deref(), Some("King & Queen"));
    // Seconds per beat. The analysis counts more than the tag.
    assert_eq!(one.bpm, Some(128.0));
    assert_eq!(one.key, MusicalKey::parse("Am"));
    assert_eq!(
        (one.duration, one.rating, one.color),
        (Some(245.5), Some(4), Some(0x11_22_33))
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
            (Some(7), 60.0, None, None),
            (None, 70.0, None, None),
        ]
    );
    // 8 beats at 128 BPM.
    let [saved] = &one.loops[..] else {
        panic!("{:?}", one.loops)
    };
    assert_eq!((saved.start, saved.end, saved.slot), (8.0, 11.75, Some(2)));
    let [marker] = one.tempo[..] else {
        panic!("{:?}", one.tempo)
    };
    assert_eq!(
        (marker.start, marker.bpm, marker.beat_in_bar),
        (0.25, 128.0, 1)
    );
    assert_eq!(exchange.tracks[1].bpm, Some(120.0), "from the tag");
    assert_eq!(exchange.tracks[2].bpm, Some(128.0), "plain BPM");
    for (kind, count) in [
        (WarningKind::Stream, 1),
        (WarningKind::InvalidRating, 1),
        // Year, automix, remix and a grid without an anchor.
        (WarningKind::UnsupportedField, 4),
    ] {
        assert_eq!(exchange.warnings.count(kind), count, "{kind:?}");
    }
}

#[test]
fn lists_and_folders_come_from_the_drive() {
    let library = Library::new(DATABASE);
    let write = |name: &str, text: &str| library.0.write(name, text);
    write(
        "MyLists/Sets.subfolders/Warm up.vdjfolder",
        // Not in the order of the file.
        &list(&[
            (r"D:\Sets\two.flac", 1),
            (r"C:\Music\Río &amp; #1.mp3", 0),
            (r"D:\Sets\two.flac", 2),
        ]),
    );
    write("MyLists/Sets.vdjfolder", &list(&[]));
    write("MyLists/Party.vdjfolder", &list(&[("E:/Other/new.mp3", 0)]));
    write("MyLists/._Party.vdjfolder", "junk");
    write("MyLists/.DS_Store", "junk");
    // A name of the DJ, not one of the system.
    write("MyLists/.Later.vdjfolder", &list(&[]));
    write("MyLists/order", "junk");
    write("Folders/Old/Best.vdjfolder", &list(&[("netsearch://x", 0)]));
    write(
        "Folders/Rules.vdjfolder",
        "<FilterFolder filter=\"year=2001\"/>",
    );
    write(
        "Playlists/Exported.m3u",
        "#EXTM3U\n#EXTINF:5,One\nD:\\Sets\\two.flac\n",
    );
    let exchange = library.read().unwrap();
    assert!(exchange.complete, "{:?}", exchange.warnings);
    assert_eq!(
        names(&exchange),
        [
            (0, ".Later", false, vec![]),
            (0, "Party", false, vec![3]),
            (0, "Sets", false, vec![]),
            (1, "Warm up", false, vec![0, 2, 2]),
            (0, "Exported", false, vec![2]),
            (0, "Old", true, vec![]),
            (1, "Best", false, vec![]),
        ]
    );
    // Only a list names it. The database of its drive knows more.
    let other = &exchange.tracks[3];
    assert!(other.details_unread && other.marks_unread);
    assert_eq!(other.title.as_deref(), Some("T"));
    assert!(!exchange.tracks[2].marks_unread);
    assert_eq!(exchange.warnings.count(WarningKind::SmartCrate), 1);
    assert_eq!(exchange.warnings.count(WarningKind::Stream), 2);
}

#[test]
fn damage_is_an_error_or_makes_the_read_incomplete() {
    let library = Library::new(DATABASE);
    let end = DATABASE.trim_end().len();
    for length in (0..DATABASE.len()).filter(|at| *at < end && DATABASE.is_char_boundary(*at)) {
        if length % 5 == 0 {
            library.0.write("database.xml", &DATABASE[..length]);
            library.read().unwrap_err();
        }
    }
    for bad in [
        "<Other/>",
        "PK not xml",
        "<!DOCTYPE x [<!ENTITY e \"x\">]><VirtualDJ_Database/>",
        "<!DOCTYPE x SYSTEM \"http://x.example/x.dtd\"><VirtualDJ_Database/>",
        &song("/a.mp3", "<Comment>&e;</Comment>"),
        &song("/a.mp3", "<Comment>x</Tags>"),
    ] {
        library.0.write("database.xml", bad);
        assert!(library.read().is_err(), "{bad}");
    }

    library.0.write("database.xml", song("nonsense", ""));
    assert!(!library.read().unwrap().complete);
    library.0.write("database.xml", song("/a.mp3", ""));
    assert!(library.read().unwrap().complete);
    // A list that is cut off is missing, not empty.
    let whole = list(&[("/a.mp3", 0), ("/b.mp3", 1)]);
    library
        .0
        .write("MyLists/Set.vdjfolder", &whole[..whole.len() - 20]);
    let exchange = library.read().unwrap();
    assert!(!exchange.complete);
    assert_eq!(exchange.warnings.count(WarningKind::DamagedRecord), 1);
    assert!(exchange.playlists.is_empty());
    std::fs::remove_dir_all(library.0.0.join("MyLists")).unwrap();
    let exchange = library.read().unwrap();
    assert!(!exchange.complete, "the lists are elsewhere");
    assert_eq!(exchange.warnings.count(WarningKind::MissingPart), 1);
}

#[test]
fn bad_points_are_counted_and_end() {
    let inside = r#"<Scan Bpm="0.5" />
        <Poi Pos="1" Num="1" /><Poi Pos="2" Num="1" /><Poi Pos="-1" Num="2" />
        <Poi Pos="nan" Num="3" /><Poi Pos="3" Num="0" /><Poi Pos="4" Num="999" />
        <Poi Pos="1" Type="loop" /><Poi Pos="1" Type="loop" Size="-4" Num="1" />
        <Poi Pos="1" Type="loop" Size="1e308" Num="1" />
        <Poi Pos="-0.75" Type="beatgrid" /><Poi Pos="1e300" Type="beatgrid" />
        <Poi Pos="100.25" Type="beatgrid" Bpm="0.6" />"#;
    let exchange = Library::new(&song("/a.mp3", inside)).read().unwrap();
    let track = &exchange.tracks[0];
    let slots: Vec<Option<u8>> = track.cues.iter().map(|cue| cue.slot).collect();
    assert_eq!(slots, [Some(0), None, None, None]);
    assert!(track.loops.is_empty());
    let grid: Vec<(f64, f64, u8)> = track
        .tempo
        .iter()
        .map(|marker| (marker.start, marker.bpm, marker.beat_in_bar))
        .collect();
    assert_eq!(grid, [(0.25, 120.0, 3), (100.25, 100.0, 1)]);
    for (kind, count) in [
        (WarningKind::RepeatedCueSlot, 1),
        (WarningKind::InvalidCue, 2),
        (WarningKind::InvalidLoop, 3),
        (WarningKind::InvalidTempo, 1),
        (WarningKind::VariableTempo, 1),
    ] {
        assert_eq!(exchange.warnings.count(kind), count, "{kind:?}");
    }
    assert!(track.marks_unread && track.grid_unread);
    // A length in beats without a tempo.
    let inside = r#"<Poi Pos="8" Type="loop" Size="8" />"#;
    let exchange = Library::new(&song("/a.mp3", inside)).read().unwrap();
    assert!(exchange.tracks[0].loops.is_empty() && exchange.tracks[0].marks_unread);
    let many = "<Poi Pos=\"1\" />".repeat(10_005);
    let exchange = Library::new(&song("/a.mp3", &many)).read().unwrap();
    assert_eq!(exchange.tracks[0].cues.len(), 10_000);
    assert_eq!(exchange.warnings.count(WarningKind::InvalidCue), 5);
}

#[test]
fn a_lost_list_folder_removes_nothing_in_a_mirror() {
    let mut lab = Lab::new();
    let (a, b) = (lab.song("a.mp3"), lab.song("b.mp3"));
    let library = Library::new(&song(&a.to_string_lossy(), ""));
    let set = list(&[(&a.to_string_lossy(), 0), (&b.to_string_lossy(), 1)]);
    library.0.write("MyLists/Set.vdjfolder", &set);
    lab.mirror(&library.read().unwrap());
    assert_eq!(lab.collection(), ["a.mp3", "b.mp3"]);
    std::fs::remove_dir_all(library.0.0.join("MyLists")).unwrap();
    let preview = lab.mirror(&library.read().unwrap());
    assert_eq!(
        preview.removal_block(),
        Some(RemovalBlock::IncompleteSource)
    );
    assert_eq!(lab.collection(), ["a.mp3", "b.mp3"]);
    // The lists are there, but behind a link or in a kind of file that nobody knows yet.
    let sub = library.0.0.join("MyLists/Sub");
    std::fs::create_dir_all(sub.parent().unwrap()).unwrap();
    let other = TempDir::new();
    other.write("Set.vdjfolder", &set);
    link(&other.0, &sub);
    let blocked = |lab: &mut Lab| {
        let preview = lab.mirror(&virtual_dj::read(&library.database(), &|| false).unwrap());
        assert_eq!(
            preview.removal_block(),
            Some(RemovalBlock::IncompleteSource)
        );
        assert_eq!(lab.collection(), ["a.mp3", "b.mp3"]);
    };
    blocked(&mut lab);
    std::fs::remove_dir(&sub)
        .or_else(|_| std::fs::remove_file(&sub))
        .unwrap();
    let new_kind = set.replace("VirtualFolder", "NewKindOfList");
    let file = library.0.write("MyLists/Set.vdjfolder", new_kind);
    blocked(&mut lab);
    std::fs::remove_file(file).unwrap();
    lab.mirror(&library.read().unwrap());
    assert_eq!(lab.collection(), ["a.mp3"], "the DJ deleted the list");
}
