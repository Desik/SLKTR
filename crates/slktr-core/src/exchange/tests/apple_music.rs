//! Made-up Apple Music and iTunes library files.

use super::super::*;
use super::import::Lab;
use super::{TempDir, contents, names, slashes};

const START: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple Computer//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Major Version</key><integer>1</integer>
<key>Application Version</key><string>1.4.5.10</string>
<key>Features</key><array><dict><key>Tracks</key><string>a trap</string></dict></array>
"#;

fn track(id: u32, fields: &str) -> String {
    format!("<key>{id}</key><dict><key>Track ID</key><integer>{id}</integer>{fields}</dict>\n")
}

fn string(key: &str, value: &str) -> String {
    format!("<key>{key}</key><string>{value}</string>")
}

fn number(key: &str, value: i64) -> String {
    format!("<key>{key}</key><integer>{value}</integer>")
}

fn file(id: u32, location: &str) -> String {
    track(id, &string("Location", location))
}

fn list(name: &str, fields: &str, items: &[u32]) -> String {
    let items: String = items
        .iter()
        .map(|id| format!("<dict>{}</dict>", number("Track ID", (*id).into())))
        .collect();
    format!(
        "<dict>{}{fields}<key>Playlist Items</key><array>{items}</array></dict>\n",
        string("Name", name)
    )
}

fn ids(id: &str, parent: &str) -> String {
    let parent = if parent.is_empty() {
        String::new()
    } else {
        string("Parent Persistent ID", parent)
    };
    string("Playlist Persistent ID", id) + &parent
}

fn library(tracks: &str, playlists: &str) -> String {
    format!(
        "{START}<key>Tracks</key><dict>{tracks}</dict>\n<key>Playlists</key>\
         <array>{playlists}</array></dict></plist>"
    )
}

fn read(text: impl AsRef<[u8]>) -> Result<LibraryExchange, String> {
    let dir = TempDir::new();
    let path = dir.write("Library.xml", text);
    let before = contents(&dir.0);
    let result = apple_music::read(&path, &|| false);
    assert_eq!(contents(&dir.0), before);
    result
}

#[test]
fn a_library_reads_with_its_folders_and_order() {
    let one = [
        string("Persistent ID", "AB12"),
        string("Name", "Roots &#38; Culture"),
        string("Artist", "King &amp; Queen"),
        string("Album", "B"),
        string("Genre", "Dub"),
        string("Comments", "Line 1\nLine 2"),
        string("Grouping", "Set"),
        number("Total Time", 245_500),
        number("BPM", 140),
        number("Rating", 80),
        string("Location", "file://localhost/C:/Music/R%C3%ADo%20%231.mp3"),
    ]
    .concat();
    let computed = number("Rating", 60) + "<key>Rating Computed</key><true/>";
    let tracks = [
        track(10, &one),
        track(
            11,
            &(computed + &string("Location", "file:///Users/dj/Music/%E6%97%A5%E6%9C%AC.aiff")),
        ),
        file(12, "file:///home/dj/a+b.flac"),
        file(13, "file://nas/music/c.wav"),
        track(
            14,
            &(string("Track Type", "URL") + &string("Location", "http://radio.example/x")),
        ),
        track(15, &string("Track Type", "Remote")),
        file(16, "file:///Users/dj/Music/bought.m4p"),
        track(
            17,
            &("<key>Protected</key><true/>".to_owned()
                + &string("Location", "file:///Users/dj/film.mp4")),
        ),
        track(
            18,
            &("<key>Apple Music</key><true/>".to_owned()
                + &string("Location", "file:///Users/dj/rented.m4a")),
        ),
    ]
    .concat();
    let playlists = [
        list("Library", "<key>Master</key><true/>", &[10, 11, 12, 13]),
        list("Music", &number("Distinguished Kind", 4), &[10]),
        // The folder comes after a list inside it, and repeats what is in it.
        list("Warm up", &ids("P2", "F1"), &[12, 14, 10, 12]),
        list(
            "Sets",
            &(ids("F1", "") + "<key>Folder</key><true/>"),
            &[12, 10],
        ),
        list("Zulu", &ids("P3", ""), &[11, 16, 13]),
        list("Recent", "<key>Smart Info</key><data>AQE=</data>", &[10]),
    ]
    .concat();
    let exchange = read(library(&tracks, &playlists)).unwrap();
    assert!(exchange.complete, "{:?}", exchange.warnings);
    assert_eq!(exchange.source.vendor_version.as_deref(), Some("1.4.5.10"));
    let paths: Vec<String> = exchange.tracks.iter().map(|t| slashes(&t.path)).collect();
    assert_eq!(
        paths,
        [
            "C:/Music/Río #1.mp3",
            "/Users/dj/Music/日本.aiff",
            "/home/dj/a+b.flac",
            "//nas/music/c.wav",
        ]
    );
    let one = &exchange.tracks[0];
    assert_eq!(one.external_id.as_deref(), Some("AB12"));
    assert_eq!(one.title.as_deref(), Some("Roots & Culture"));
    assert_eq!(one.artist.as_deref(), Some("King & Queen"));
    assert_eq!(one.album.as_deref(), Some("B"));
    assert_eq!(one.genre.as_deref(), Some("Dub"));
    assert_eq!(one.comments.as_deref(), Some("Line 1\nLine 2"));
    assert_eq!(
        (one.duration, one.bpm, one.rating),
        (Some(245.5), Some(140.0), Some(4))
    );
    assert_eq!(exchange.tracks[1].rating, None, "that of the album");
    assert_eq!(
        names(&exchange),
        [
            (0, "Sets", true, vec![]),
            (1, "Warm up", false, vec![2, 0, 2]),
            (0, "Zulu", false, vec![1, 3]),
        ]
    );
    for (kind, count) in [
        (WarningKind::Stream, 2),
        (WarningKind::ProtectedFile, 3),
        (WarningKind::SmartCrate, 1),
        (WarningKind::UnsupportedField, 1),
    ] {
        assert_eq!(exchange.warnings.count(kind), count, "{kind:?}");
    }
}

#[test]
fn definitions_and_entities_are_refused() {
    let good = library(&file(1, "file:///a.mp3"), "");
    assert_eq!(read(&good).unwrap().tracks.len(), 1);
    let public = good.lines().nth(1).unwrap();
    for (doctype, value) in [
        (r#"<!DOCTYPE plist [<!ENTITY x "file:///b.mp3">]>"#, "&x;"),
        (
            r#"<!DOCTYPE plist SYSTEM "p.dtd" [<!ENTITY x SYSTEM "file:///etc/passwd">]>"#,
            "&x;",
        ),
        (
            r#"<!DOCTYPE plist [<!ENTITY a "aaaa"><!ENTITY b "&a;&a;&a;"><!ENTITY c "&b;&b;">]>"#,
            "&c;",
        ),
        // Not defined inside the file. Only the file from elsewhere could.
        (public, "&x;"),
        (public, "&#xFFFFFFFF;"),
    ] {
        let text = good
            .replace(public, doctype)
            .replace("file:///a.mp3", value);
        read(&text).unwrap_err();
    }
    let late = good.replace("<key>Tracks</key>", &format!("{public}<key>Tracks</key>"));
    read(late).unwrap_err();
}

#[test]
fn damage_is_an_error_or_makes_the_read_incomplete() {
    let one = file(1, "file:///a.mp3");
    let whole = library(&one, &list("Set", "", &[1]));
    assert!(read(&whole).unwrap().complete);
    for length in (0..whole.len()).step_by(3) {
        read(&whole[..length]).unwrap_err();
    }
    read(whole.clone() + "<plist/>").unwrap_err();
    read("<library/>").unwrap_err();
    read("<plist><dict><key>Music</key><dict/></dict></plist>").unwrap_err();
    read("PK\u{3}\u{4} not xml").unwrap_err();
    read(format!(
        "<plist><dict>{}",
        "<key>x</key><dict>".repeat(100_000)
    ))
    .unwrap_err();

    use WarningKind::*;
    for (tracks, playlists, kind) in [
        (one.clone() + &one, String::new(), RepeatedTrackId),
        (
            one.clone() + &track(2, &string("Name", "Lost")),
            String::new(),
            UnsupportedLocation,
        ),
        (
            one.clone() + &file(2, "nonsense"),
            String::new(),
            UnsupportedLocation,
        ),
        (
            one.replace("<integer>1<", "<integer>x<"),
            String::new(),
            MissingTrackId,
        ),
        (one.clone(), list("Set", "", &[1, 9]), UnknownPlaylistTrack),
        (
            one.clone(),
            list("Set", &ids("A", "gone"), &[1]),
            DamagedRecord,
        ),
        (
            one.clone(),
            list("Set", &ids("A", "B"), &[1]) + &list("Set 2", &ids("B", "A"), &[1]),
            DamagedRecord,
        ),
        (
            one.clone(),
            list("Set", &ids("A", ""), &[1]) + &list("Set 2", &ids("A", ""), &[1]),
            DamagedRecord,
        ),
        (
            one.clone(),
            list("Set", "", &[1]).replace("<integer>1<", "<integer>?<"),
            DamagedRecord,
        ),
    ] {
        let exchange = read(library(&tracks, &playlists)).unwrap();
        assert!(!exchange.complete, "{kind:?}");
        assert!(exchange.warnings.count(kind) > 0, "{kind:?}");
        assert_eq!(exchange.tracks[0].path, std::path::Path::new("/a.mp3"));
    }
    // A single playlist on its own is a file of the same kind.
    let bare = format!("{START}<key>Tracks</key><dict>{one}</dict></dict></plist>");
    let exchange = read(bare).unwrap();
    assert!(!exchange.complete);
    assert_eq!(exchange.warnings.count(WarningKind::MissingPart), 1);
}

#[test]
fn an_incomplete_library_removes_nothing_in_a_mirror() {
    let mut lab = Lab::new();
    let place = |lab: &Lab, name: &str| to_uri_text(&lab.song(name));
    let (a, b) = (place(&lab, "a.mp3"), place(&lab, "b.mp3"));
    let path = lab.dir.write(
        "Library.xml",
        library(&(file(1, &a) + &file(2, &b)), &list("Set", "", &[1, 2])),
    );
    lab.mirror(&apple_music::read(&path, &|| false).unwrap());
    assert_eq!(lab.collection(), ["a.mp3", "b.mp3"]);

    let damaged = library(&(file(1, &a) + &track(2, "")), &list("Set", "", &[1, 2]));
    lab.dir.write("Library.xml", damaged);
    let preview = lab.mirror(&apple_music::read(&path, &|| false).unwrap());
    assert_eq!(
        preview.removal_block(),
        Some(RemovalBlock::IncompleteSource)
    );
    assert_eq!(lab.collection(), ["a.mp3", "b.mp3"]);

    lab.dir
        .write("Library.xml", library(&file(1, &a), &list("Set", "", &[1])));
    lab.mirror(&apple_music::read(&path, &|| false).unwrap());
    assert_eq!(lab.collection(), ["a.mp3"]);
}

fn to_uri_text(path: &std::path::Path) -> String {
    super::super::location::to_uri(path)
        .unwrap()
        .replace('&', "&amp;")
}

#[test]
fn a_cancelled_read_ends() {
    let dir = TempDir::new();
    let path = dir.write("Library.xml", library("", ""));
    let error = apple_music::read(&path, &|| true).unwrap_err();
    assert!(error.contains("cancelled"));
}

#[test]
fn a_library_over_the_track_limit_is_refused() {
    let tracks = |count: u32| -> String { (1..=count).map(|id| file(id, "x")).collect() };
    assert!(read(library(&tracks(1_000), "")).is_ok());
    let error = read(library(&tracks(1_001), "")).unwrap_err();
    assert_eq!(error, "The Apple Music library has too many tracks.");
}
