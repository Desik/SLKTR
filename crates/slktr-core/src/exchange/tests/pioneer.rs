//! Made-up USB drives, built from the descriptions of the format. The number of a drive is in a
//! file `.volume` on it, so no test asks this computer about its drives.

use super::super::detect::*;
use super::super::pioneer::anlz::{self, Refused};
use super::super::pioneer::{pdb, read_in};
#[cfg(windows)]
use super::super::volume::drive_at;
use super::super::volume::{Drive, serial_number, source_key, stored_volume, volume_uuid};
use super::super::*;
use super::import::Lab;
use super::{TempDir, contents, link, names, slashes};
use crate::track_meta::MusicalKey;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Duration;

const GO: &dyn Fn() -> bool = &|| false;
const PAGE: usize = 4096;

// ── export.pdb ────────────────────────────────────────────────────────────────────────────

fn text(text: &str) -> Vec<u8> {
    if text.is_ascii() && text.len() < 120 {
        let mut bytes = vec![((text.len() + 1) << 1 | 1) as u8];
        bytes.extend(text.as_bytes());
        return bytes;
    }
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut bytes = vec![0x90];
    bytes.extend((units.len() as u16 + 4).to_le_bytes());
    bytes.push(0);
    bytes.extend(units);
    bytes
}

fn words(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn named(id: u32, name: &str) -> Vec<u8> {
    [words(&[id]), text(name)].concat()
}

/// `far` has two bytes for the place of the name.
fn artist(id: u32, name: &str, far: bool) -> Vec<u8> {
    let mut row = vec![if far { 0x64 } else { 0x60 }, 0, 0, 0];
    row.extend(words(&[id]));
    row.extend(if far { [3, 0, 12, 0] } else { [3, 10, 0, 0] });
    row.truncate(if far { 12 } else { 10 });
    [row, text(name)].concat()
}

fn album(id: u32, name: &str) -> Vec<u8> {
    let mut row = vec![0x80, 0, 0, 0];
    row.extend(words(&[0, 0, id, 0]));
    row.extend([3, 22]);
    [row, text(name)].concat()
}

fn key(id: u32, name: &str) -> Vec<u8> {
    [words(&[id, id]), text(name)].concat()
}

fn list(id: u32, parent: u32, order: u32, folder: bool, name: &str) -> Vec<u8> {
    let head = words(&[parent, 0, order, id, folder.into()]);
    [head, text(name)].concat()
}

#[derive(Clone)]
struct Song {
    id: u32,
    title: String,
    path: String,
    analysis: String,
    /// Artist, album, genre and key.
    names: [u32; 4],
    tempo: u32,
    color: u8,
    rating: u8,
    label: u32,
}

fn song(id: u32, title: &str) -> Song {
    Song {
        id,
        title: title.into(),
        path: format!("/Contents/A/{title}.mp3"),
        analysis: format!("/PIONEER/USBANLZ/P001/{id:08X}/ANLZ0000.DAT"),
        names: [0; 4],
        tempo: 14_000,
        color: 0,
        rating: 0,
        label: 0,
    }
}

impl Song {
    fn row(&self) -> Vec<u8> {
        let mut row = vec![0; 0x88];
        let [artist, album, genre, key] = self.names;
        for (at, value) in [
            (0x20, key),
            (0x28, self.label),
            (0x38, self.tempo),
            (0x3C, genre),
            (0x40, album),
            (0x44, artist),
            (0x48, self.id),
        ] {
            row[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        row[0x54..0x56].copy_from_slice(&245u16.to_le_bytes());
        (row[0x58], row[0x59]) = (self.color, self.rating);
        for index in 0..21 {
            let value = match index {
                14 => &self.analysis,
                16 => "note",
                17 => &self.title,
                20 => &self.path,
                _ => "",
            };
            let at = row.len() as u16;
            row[0x5E + index * 2..][..2].copy_from_slice(&at.to_le_bytes());
            row.extend(text(value));
        }
        row
    }
}

fn page(kind: u32, index: u32, next: u32, flags: u8, rows: &[Vec<u8>]) -> Vec<u8> {
    let mut page = vec![0; PAGE];
    page[4..8].copy_from_slice(&index.to_le_bytes());
    page[8..12].copy_from_slice(&kind.to_le_bytes());
    page[12..16].copy_from_slice(&next.to_le_bytes());
    let counts = (rows.len() | rows.len() << 13) as u32;
    page[0x18..0x1B].copy_from_slice(&counts.to_le_bytes()[..3]);
    page[0x1B] = flags;
    let mut at = 0x28;
    for (index, row) in rows.iter().enumerate() {
        page[at..at + row.len()].copy_from_slice(row);
        let base = PAGE - index / 16 * 0x24;
        let offset = base - 6 - index % 16 * 2;
        page[offset..offset + 2].copy_from_slice(&(at as u16 - 0x28).to_le_bytes());
        let bits = u16::from_le_bytes([page[base - 4], page[base - 3]]) | 1 << (index % 16);
        page[base - 4..base - 2].copy_from_slice(&bits.to_le_bytes());
        at = (at + row.len()).next_multiple_of(4);
    }
    page
}

/// Each table has an index page, then as many pages as its rows need.
fn database(tables: &[(u32, Vec<Vec<u8>>)]) -> Vec<u8> {
    let mut file = vec![0; PAGE];
    file[4..8].copy_from_slice(&(PAGE as u32).to_le_bytes());
    file[8..12].copy_from_slice(&(tables.len() as u32).to_le_bytes());
    for (number, (kind, rows)) in tables.iter().enumerate() {
        let first = (file.len() / PAGE) as u32;
        let parts: Vec<_> = rows.chunks(8).collect();
        let last = first + parts.len() as u32;
        file.extend(page(*kind, first, first + 1, 0x64, &[]));
        for (at, part) in parts.iter().enumerate() {
            let index = first + 1 + at as u32;
            file.extend(page(*kind, index, index + 1, 0x24, part));
        }
        let pointer = words(&[*kind, 0, first, last]);
        file[0x1C + number * 16..][..16].copy_from_slice(&pointer);
    }
    file
}

fn tables(songs: &[Song]) -> Vec<(u32, Vec<Vec<u8>>)> {
    let entries = [(2, 1, 11), (1, 2, 11), (3, 1, 11), (1, 1, 12)];
    vec![
        (0, songs.iter().map(Song::row).collect()),
        (1, vec![named(7, "Dub")]),
        (2, vec![artist(5, "Ñandú", false), artist(6, "Far", true)]),
        (3, vec![album(8, "Plates")]),
        (4, vec![named(1, "Label")]),
        (5, vec![key(3, "Am")]),
        (6, vec![]),
        (
            7,
            vec![
                list(11, 10, 1, false, "Warm up"),
                list(12, 0, 2, false, "Last"),
                list(10, 0, 1, true, "Sets"),
            ],
        ),
        (
            8,
            entries
                .map(|(order, track, list)| words(&[order, track, list]))
                .into(),
        ),
    ]
}

// ── USBANLZ ───────────────────────────────────────────────────────────────────────────────

fn big(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

/// `head` comes after the two sizes, and `body` after the head.
fn section(kind: &[u8; 4], head: &[u8], body: &[u8]) -> Vec<u8> {
    let sizes = [12 + head.len(), 12 + head.len() + body.len()].map(|size| size as u32);
    [kind.as_slice(), &big(&sizes), head, body].concat()
}

fn analysis(sections: &[Vec<u8>]) -> Vec<u8> {
    section(b"PMAI", &[0; 16], &sections.concat())
}

fn beat(number: u16, tempo: u16, ms: u32) -> Vec<u8> {
    [
        number.to_be_bytes().as_slice(),
        &tempo.to_be_bytes(),
        &ms.to_be_bytes(),
    ]
    .concat()
}

fn beats(list: &[(u16, u16, u32)]) -> Vec<u8> {
    let body: Vec<u8> = list.iter().flat_map(|b| beat(b.0, b.1, b.2)).collect();
    section(b"PQTZ", &big(&[0, 0x8_0000, list.len() as u32]), &body)
}

/// 140 BPM from 0.1 s on, where the first beat is the third of its bar.
fn steady() -> Vec<u8> {
    let list: Vec<_> = (0..400u32)
        .map(|n| {
            let ms = 100.0 + f64::from(n) * 60_000.0 / 140.0;
            ((n as u16 + 2) % 4 + 1, 14_000, ms.round() as u32)
        })
        .collect();
    beats(&list)
}

/// `(pad, ms, end)`. Pad 0 is a memory cue.
fn plain(hot: bool, cues: &[(u32, u32, Option<u32>)]) -> Vec<u8> {
    let body: Vec<u8> = cues
        .iter()
        .flat_map(|(pad, at, end)| {
            let mut entry = b"PCPT".to_vec();
            entry.extend(big(&[0x1C, 0x38, *pad, 0, 0x1_0000, 0]));
            entry.extend([1 + u8::from(end.is_some()), 0, 3, 0xE8]);
            entry.extend(big(&[*at, end.unwrap_or(u32::MAX), 0, 0, 0, 0]));
            entry
        })
        .collect();
    let mut head = big(&[hot.into()]);
    head.extend((cues.len() as u32).to_be_bytes());
    head.extend([0xFF; 4]);
    section(b"PCOB", &head, &body)
}

struct Rich {
    pad: u32,
    at: u32,
    end: Option<u32>,
    label: &'static str,
    color: [u8; 4],
}

fn rich(hot: bool, cues: &[Rich]) -> Vec<u8> {
    let body: Vec<u8> = cues
        .iter()
        .flat_map(|cue| {
            let label: Vec<u8> = cue
                .label
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_be_bytes)
                .collect();
            let mut rest = big(&[cue.pad]);
            rest.extend([1 + u8::from(cue.end.is_some()), 0, 3, 0xE8]);
            rest.extend(big(&[cue.at, cue.end.unwrap_or(u32::MAX)]));
            // The color of a memory cue.
            rest.extend([cue.color[0], 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            rest.extend((label.len() as u32).to_be_bytes());
            rest.extend(label);
            rest.extend(cue.color);
            rest.extend([0; 20]);
            let size = 12 + rest.len() as u32;
            [b"PCP2".to_vec(), big(&[16, size]), rest].concat()
        })
        .collect();
    let mut head = big(&[hot.into()]);
    head.extend([(cues.len() as u16).to_be_bytes(), [0; 2]].concat());
    section(b"PCO2", &head, &body)
}

// ── A drive ───────────────────────────────────────────────────────────────────────────────

/// What the made-up drive says.
fn ask(root: &Path) -> Drive {
    match std::fs::read_to_string(root.join(".volume")).as_deref() {
        Ok("?") => Drive::Unknown,
        Ok(id) => Drive::Known(Volume {
            id: id.to_owned(),
            root: root.to_owned(),
        }),
        Err(_) => Drive::Folder,
    }
}

struct Stick<'a> {
    dir: &'a TempDir,
    name: &'a str,
}

impl Stick<'_> {
    fn new<'a>(dir: &'a TempDir, name: &'a str, id: &str, songs: &[Song]) -> Stick<'a> {
        let stick = Stick { dir, name };
        stick.write(".volume", id);
        stick.database(&database(&tables(songs)));
        for song in songs {
            stick.write(&song.path, &song.title);
            stick.anlz(
                song.id,
                "DAT",
                &analysis(&[steady(), plain(true, &[]), plain(false, &[])]),
            );
            stick.anlz(
                song.id,
                "EXT",
                &analysis(&[rich(true, &[]), rich(false, &[])]),
            );
        }
        stick
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        let name = name.trim_start_matches('/');
        self.dir.write(&format!("{}/{name}", self.name), bytes);
    }

    fn database(&self, bytes: &[u8]) {
        self.write("PIONEER/rekordbox/export.pdb", bytes);
    }

    fn anlz(&self, id: u32, extension: &str, bytes: &[u8]) {
        let name = format!("PIONEER/USBANLZ/P001/{id:08X}/ANLZ0000.{extension}");
        self.write(&name, bytes);
    }

    fn root(&self) -> PathBuf {
        self.dir.0.join(self.name)
    }

    fn path(&self) -> PathBuf {
        let path = self.root().join("PIONEER/rekordbox/export.pdb");
        path.components().collect()
    }

    fn read(&self) -> Result<LibraryExchange, String> {
        let before = contents(&self.root());
        let result = read_in(&self.path(), ask, GO);
        assert_eq!(contents(&self.root()), before, "the drive changed");
        result
    }
}

fn two() -> [Song; 2] {
    [song(1, "One"), song(2, "Two")]
}

// ── Reading ───────────────────────────────────────────────────────────────────────────────

#[test]
fn a_drive_for_players_is_read() {
    let dir = TempDir::new();
    let mut songs = two();
    songs[0] = Song {
        title: "Río #1".into(),
        path: "/Contents/日本/Río #1.mp3".into(),
        names: [5, 8, 7, 3],
        tempo: 17_350,
        color: 7,
        rating: 4,
        label: 1,
        ..songs[0].clone()
    };
    songs[1].names = [6, 0, 0, 0];
    let stick = Stick::new(&dir, "usb", "1a2b-3c4d", &songs);
    let exchange = stick.read().unwrap();
    assert!(exchange.complete, "{:?}", exchange.warnings);
    assert_eq!(exchange.name, "Rekordbox USB (usb)");
    let root = slashes(&stick.root());
    let one = &exchange.tracks[0];
    assert_eq!(
        slashes(&one.path),
        format!("{root}/Contents/日本/Río #1.mp3")
    );
    assert_eq!(
        (
            one.title.as_deref(),
            one.artist.as_deref(),
            one.album.as_deref()
        ),
        (Some("Río #1"), Some("Ñandú"), Some("Plates"))
    );
    assert_eq!(
        (one.genre.as_deref(), one.comments.as_deref(), one.rating),
        (Some("Dub"), Some("note"), Some(4))
    );
    assert_eq!((one.bpm, one.duration), (Some(173.5), Some(245.0)));
    assert_eq!(one.color, Some(0x00_00_FF));
    assert_eq!(one.key, MusicalKey::parse("Am"));
    assert_eq!(exchange.tracks[1].artist.as_deref(), Some("Far"));
    assert_eq!(
        names(&exchange),
        [
            (0, "Sets", true, vec![]),
            (1, "Warm up", false, vec![1, 0, 0]),
            (0, "Last", false, vec![0]),
        ]
    );
    let first = exchange.warnings.iter().next().unwrap();
    assert_eq!(first.kind, WarningKind::PlaysFromDrive, "comes first");
    assert_eq!(exchange.warnings.count(WarningKind::UnsupportedField), 1);

    let two = &exchange.tracks[1];
    let [marker] = two.tempo[..] else {
        panic!("{:?}", two.tempo)
    };
    assert_eq!(
        (marker.start, marker.bpm, marker.beat_in_bar),
        (0.1, 140.0, 3)
    );
    assert!(!two.marks_unread && !two.grid_unread && two.cues.is_empty());
}

#[test]
fn a_copy_in_a_folder_has_its_path_as_identity() {
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "copy", "", &two());
    std::fs::remove_file(stick.root().join(".volume")).unwrap();
    let exchange = stick.read().unwrap();
    assert!(exchange.complete && exchange.source.volume.is_none());
    assert_eq!(exchange.warnings.count(WarningKind::PlaysFromDrive), 0);
    // A drive that does not say which one it is can be mistaken for another one.
    stick.write(".volume", "?");
    let exchange = stick.read().unwrap();
    assert!(!exchange.complete, "no Mirror");
    assert_eq!(exchange.warnings.count(WarningKind::UnknownDrive), 1);
    // The paths start at the drive, so the file alone is worth nothing.
    let alone = dir.write("export.pdb", std::fs::read(stick.path()).unwrap());
    assert!(read_in(&alone, ask, GO).unwrap_err().contains("PIONEER"));
    read_in(&stick.path(), ask, &|| true).unwrap_err();
}

#[test]
fn a_path_cannot_leave_the_drive() {
    let dir = TempDir::new();
    let paths = [
        "/../secret.mp3",
        "/Contents/../../x.mp3",
        "//server/share/x.mp3",
        "C:/x.mp3",
        "/C:/x.mp3",
        "/Contents\\..\\x.mp3",
        "/Contents/x.mp3:stream",
        "",
        "/",
    ];
    let mut songs: Vec<Song> = (0..).zip(paths).map(|(n, _)| song(n + 1, "x")).collect();
    let stick = Stick::new(&dir, "usb", "a-1", &songs);
    for (song, path) in songs.iter_mut().zip(paths) {
        song.path = path.into();
    }
    stick.database(&database(&tables(&songs)));
    let exchange = stick.read().unwrap();
    assert!(exchange.tracks.is_empty(), "{:?}", exchange.tracks);
    let count = exchange.warnings.count(WarningKind::UnsupportedLocation);
    assert_eq!(count, paths.len());
    assert!(!exchange.complete);
}

#[test]
fn a_damaged_database_is_never_complete() {
    let dir = TempDir::new();
    let songs: Vec<Song> = (1..=20).map(|n| song(n, &format!("S{n}"))).collect();
    let stick = Stick::new(&dir, "usb", "a-1", &songs);
    let good = database(&tables(&songs));
    // Page 1 is the index of the tracks, and pages 2 to 4 have their rows.
    let damage = |at: usize, bytes: &[u8]| {
        let mut file = good.clone();
        file[at..at + bytes.len()].copy_from_slice(bytes);
        stick.database(&file);
        stick.read()
    };
    let next = |page: usize| page * PAGE + 0x0C;
    for (what, at, bytes) in [
        ("a circle", next(3), 2u32.to_le_bytes()),
        ("a page that leads to itself", next(2), 2u32.to_le_bytes()),
        ("a page of another table", next(2), 6u32.to_le_bytes()),
        ("a page that is not there", next(2), u32::MAX.to_le_bytes()),
        ("a wrong number", 3 * PAGE + 4, 9u32.to_le_bytes()),
        ("a wrong table", 3 * PAGE + 8, 9u32.to_le_bytes()),
        // The first page of the table.
        ("a table outside", 0x1C + 8, 0xFFFF_FFF0u32.to_le_bytes()),
        // Row 0 of page 2: outside, and at the place of row 1.
        ("a row outside", 3 * PAGE - 6, [0xFF, 0xFF, 0xFF, 0xFF]),
        ("a row that is gone", 3 * PAGE - 4, [0xFE, 0, 0, 0]),
        ("too many rows", 2 * PAGE + 0x18, [0xFF, 0xFF, 0xFF, 0x24]),
        (
            "an artist that is not there",
            2 * PAGE + 0x28 + 0x44,
            [99, 0, 0, 0],
        ),
    ] {
        let exchange = damage(at, &bytes).unwrap();
        assert!(!exchange.complete, "{what}");
        assert!(
            exchange.warnings.count(WarningKind::DamagedRecord) > 0,
            "{what}"
        );
    }
    let repeated = damage(2 * PAGE + 0x28 + 0x48, &[2, 0, 0, 0]).unwrap();
    assert_eq!(repeated.warnings.count(WarningKind::RepeatedTrackId), 1);
    assert_eq!(
        repeated.warnings.count(WarningKind::UnknownPlaylistTrack),
        3
    );

    for (at, bytes) in [
        (0, [1, 0, 0, 0]),
        (4, [0, 0, 0, 0]),
        (4, [0xFF, 0x0F, 0, 0]),
        (4, [0, 0, 0, 0x80]),
        (8, [0, 0, 0, 0]),
        (8, [0xFF, 0xFF, 0xFF, 0xFF]),
        // Two tables of one kind, so the tracks are not there.
        (0x1C, [1, 0, 0, 0]),
    ] {
        damage(at, &bytes).unwrap_err();
    }
    for end in [0, 3, 27, PAGE - 1, PAGE + 1, good.len() - 1] {
        stick.database(&good[..end]);
        stick.read().unwrap_err();
    }
    // Whole pages are missing at the end.
    stick.database(&good[..good.len() - PAGE]);
    assert!(!stick.read().unwrap().complete);
}

/// Each number of the file is wrong once. Nothing panics or hangs, and nothing that lost a track
/// or an entry passes for complete.
#[test]
fn no_single_wrong_byte_does_harm() {
    let songs = two();
    let good = database(&tables(&songs));
    let whole = pdb::parse(&good, GO).unwrap();
    assert!(whole.damaged.is_empty());
    for at in 0..good.len() {
        for value in [0, 1, 0x40, 0x7F, 0xFF] {
            if good[at] == value || (good[at] == 0 && at % 7 != 0) {
                continue;
            }
            let mut file = good.clone();
            file[at] = value;
            let Ok(read) = pdb::parse(&file, GO) else {
                continue;
            };
            let less = read.tracks.len() < whole.tracks.len()
                || read.playlists.len() < whole.playlists.len()
                || read.entries.len() < whole.entries.len();
            // The counts of a page are two numbers in three bytes. When its flags or the end of
            // the table say something else, nothing in the file contradicts them.
            let page_at = at % PAGE;
            let says_so = at < PAGE || matches!(page_at, 0x18..=0x1B);
            assert!(
                !less || !read.damaged.is_empty() || says_so,
                "{at:#x} {value:#x}"
            );
        }
    }
}

// ── Grid and cues ─────────────────────────────────────────────────────────────────────────

fn parse(bytes: &[u8]) -> Result<anlz::Analysis, Refused> {
    anlz::parse(&mut Cursor::new(bytes), bytes.len() as u64)
}

type Cue<'a> = (Option<u8>, f64, Option<&'a str>, Option<u32>);

fn cues_of(track: &ExchangeTrack) -> Vec<Cue<'_>> {
    track
        .cues
        .iter()
        .map(|cue| (cue.slot, cue.position, cue.label.as_deref(), cue.color))
        .collect()
}

#[test]
fn cues_of_both_kinds_are_joined_and_not_counted_twice() {
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "usb", "a-1", &two());
    // Older players only know the plain ones, of pads A to C.
    let hot = [
        (1, 1_500, None),
        (2, 8_000, Some(12_000)),
        (3, 60_000, None),
    ];
    let memory = [(0, 500, None), (0, 20_000, Some(24_000))];
    stick.anlz(
        1,
        "DAT",
        &analysis(&[steady(), plain(true, &hot), plain(false, &memory)]),
    );
    let cue = |pad, at, end, label, color| Rich {
        pad,
        at,
        end,
        label,
        color,
    };
    let rich_hot = [
        cue(1, 1_500, None, "Dröp", [0x2A, 0xFF, 0x80, 0]),
        cue(2, 8_000, Some(12_000), "", [0; 4]),
        cue(8, 90_000, None, "", [0; 4]),
    ];
    let rich_memory = [cue(0, 500, None, "Start", [2, 0, 0, 0])];
    let more = [
        rich(true, &rich_hot),
        rich(false, &rich_memory),
        plain(true, &hot),
    ];
    stick.anlz(1, "EXT", &analysis(&more));
    stick.anlz(1, "2EX", &analysis(&[section(b"PWV6", &[0; 8], &[1; 500])]));
    let exchange = stick.read().unwrap();
    assert!(exchange.complete, "{:?}", exchange.warnings);
    let one = &exchange.tracks[0];
    assert_eq!(
        cues_of(one),
        [
            (Some(0), 1.5, Some("Dröp"), Some(0xFF_80_00)),
            // Only the old list has this one.
            (Some(2), 60.0, None, None),
            (Some(7), 90.0, None, None),
            (None, 0.5, Some("Start"), Some(0xFF_00_00)),
        ]
    );
    let loops: Vec<_> = one.loops.iter().map(|l| (l.slot, l.start, l.end)).collect();
    assert_eq!(loops, [(Some(1), 8.0, 12.0), (None, 20.0, 24.0)]);
    assert!(!one.marks_unread);
}

#[test]
fn a_file_that_cannot_be_read_never_means_no_cues() {
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "usb", "a-1", &two());
    let hot = plain(true, &[(1, 1_500, None)]);
    let dat = analysis(&[steady(), hot.clone(), plain(false, &[])]);
    let ext = analysis(&[rich(true, &[]), rich(false, &[])]);
    let folder = stick.root().join("PIONEER/USBANLZ/P001/00000001");
    let check = |what: &str, grid_unread: bool| {
        let exchange = stick.read().unwrap();
        let one = &exchange.tracks[0];
        assert!(one.marks_unread, "{what}");
        assert_eq!(one.grid_unread, grid_unread, "{what}");
        assert!(!exchange.complete, "{what}: no Mirror");
        assert_eq!(
            exchange.warnings.count(WarningKind::UnreadableMarks),
            1,
            "{what}"
        );
        assert!(!exchange.tracks[1].marks_unread, "{what}");
        stick.anlz(1, "DAT", &dat);
        stick.anlz(1, "EXT", &ext);
    };
    stick.anlz(1, "DAT", &dat);
    std::fs::remove_file(folder.join("ANLZ0000.EXT")).unwrap();
    check("no EXT", false);
    std::fs::remove_file(folder.join("ANLZ0000.DAT")).unwrap();
    check("no DAT", true);
    stick.anlz(1, "DAT", &dat[..dat.len() - 1]);
    check("DAT cut off", true);
    stick.anlz(1, "EXT", b"");
    check("EXT empty", false);
    stick.anlz(1, "DAT", &analysis(&[beats(&[(9, 14_000, 5)]), hot]));
    let exchange = stick.read().unwrap();
    assert!(exchange.tracks[0].grid_unread && !exchange.tracks[0].marks_unread);
    stick.anlz(1, "DAT", &dat);
    stick.anlz(1, "2EX", b"PMAI");
    check("2EX damaged", false);
    std::fs::remove_file(folder.join("ANLZ0000.2EX")).unwrap();

    // The path to them can be wrong too, and may not lead elsewhere.
    for path in [
        "/PIONEER/USBANLZ/../../x/ANLZ0000.DAT",
        "/Contents/ANLZ0000.DAT",
        "/PIONEER/USBANLZ/P001/none/ANLZ0000.DAT",
        "/PIONEER/USBANLZ/P001/00000001/ANLZ0000.EXT",
        "ANLZ0000.DAT",
    ] {
        let mut songs = two();
        songs[0].analysis = path.into();
        stick.database(&database(&tables(&songs)));
        check(path, true);
    }
    // Rekordbox never analysed this one, so nothing is damaged.
    let mut songs = two();
    songs[0].analysis = String::new();
    stick.database(&database(&tables(&songs)));
    let exchange = stick.read().unwrap();
    assert!(exchange.tracks[0].marks_unread && exchange.complete);

    // A link could lead to another computer.
    stick.database(&database(&tables(&two())));
    std::fs::rename(&folder, dir.0.join("elsewhere")).unwrap();
    link(&dir.0.join("elsewhere"), &folder);
    let exchange = stick.read().unwrap();
    assert!(exchange.tracks[0].marks_unread && !exchange.complete);
}

#[test]
fn a_lost_file_does_not_take_the_cues_out_of_the_library() {
    let mut lab = Lab::new();
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "usb", "a-1", &two());
    let hot = plain(true, &[(1, 1_500, None)]);
    stick.anlz(1, "DAT", &analysis(&[steady(), hot, plain(false, &[])]));
    lab.merge(&stick.read().unwrap());
    let cues =
        |lab: &Lab| -> String { lab.value("SELECT analysis_json FROM tracks WHERE title = 'One'") };
    let before = cues(&lab);
    assert!(before.contains("1.5"), "{before}");
    let path = "PIONEER/USBANLZ/P001/00000001/ANLZ0000.DAT";
    std::fs::remove_file(stick.root().join(path)).unwrap();
    let preview = lab.mirror(&stick.read().unwrap());
    assert_eq!(
        preview.removal_block(),
        Some(RemovalBlock::IncompleteSource)
    );
    assert_eq!(preview.summary().updated, 0);
    assert_eq!(cues(&lab), before);
    // An intact file without them is what the DJ did.
    let none = analysis(&[steady(), plain(true, &[]), plain(false, &[])]);
    stick.anlz(1, "DAT", &none);
    let preview = lab.mirror(&stick.read().unwrap());
    assert_eq!(
        (preview.removal_block(), preview.summary().updated),
        (None, 1)
    );
}

#[test]
fn grids_follow_every_beat() {
    let grid = |section: Vec<u8>| parse(&analysis(&[section])).unwrap().grid.unwrap();
    assert_eq!(grid(beats(&[])), Ok(vec![]));
    let one = grid(beats(&[(3, 14_000, 500)])).unwrap();
    assert_eq!((one[0].start, one[0].beat_in_bar), (0.5, 3));
    // 16 beats at 120, then at 150.
    let mut list: Vec<(u16, u16, u32)> = (0..16)
        .map(|n| (n % 4 + 1, 12_000, n as u32 * 500))
        .collect();
    list.extend((0..16).map(|n| (n % 4 + 1, 15_000, 8_000 + n as u32 * 400)));
    let two = grid(beats(&list)).unwrap();
    let found: Vec<_> = two
        .iter()
        .map(|m| (m.start, m.bpm, m.beat_in_bar))
        .collect();
    assert_eq!(found, [(0.0, 120.0, 1), (8.0, 150.0, 1)]);
    // The DJ moved the start of the bar.
    let list: Vec<_> = (0..16u32)
        .map(|n| {
            (
                (if n < 6 { n } else { n - 6 }) as u16 % 4 + 1,
                12_000,
                n * 500,
            )
        })
        .collect();
    let moved = grid(beats(&list)).unwrap();
    let found: Vec<_> = moved.iter().map(|m| (m.start, m.beat_in_bar)).collect();
    assert_eq!(found, [(0.0, 1), (3.0, 1)]);

    let mut short = beats(&[(1, 12_000, 0), (2, 12_000, 500)]);
    short[0x17] = 3;
    for bad in [
        beats(&[(0, 12_000, 0)]),
        beats(&[(5, 12_000, 0)]),
        beats(&[(1, 0, 0)]),
        beats(&[(1, 12_000, 500), (2, 12_000, 500)]),
        beats(&[(1, 12_000, 900), (2, 12_000, 500)]),
        short,
    ] {
        assert_eq!(grid(bad), Err(Refused));
    }
}

#[test]
fn the_newer_grid_is_used_only_when_its_two_beats_agree() {
    let newer = |first: (u16, u16, u32), last: (u16, u16, u32)| {
        let mut head = big(&[0, 0x0100_0002, 0]);
        head.extend(beat(first.0, first.1, first.2));
        head.extend(beat(last.0, last.1, last.2));
        head.extend(big(&[0, 0, 0, 0]));
        parse(&analysis(&[section(b"PQT2", &head, &[0; 40])]))
            .unwrap()
            .grid_2
            .unwrap()
    };
    let steady = newer((2, 12_000, 250), (2, 12_000, 60_250)).unwrap();
    assert_eq!(
        (steady[0].start, steady[0].bpm, steady[0].beat_in_bar),
        (0.25, 120.0, 2)
    );
    for (first, last) in [
        ((2, 12_000, 250), (2, 13_000, 60_250)),
        ((2, 12_000, 250), (3, 12_000, 60_250)),
        ((2, 12_000, 250), (2, 12_000, 60_000)),
        ((2, 12_000, 250), (2, 12_000, 250)),
        ((0, 0, 0), (0, 0, 0)),
    ] {
        assert_eq!(newer(first, last), Err(Refused));
    }
}

#[test]
fn hostile_analysis_files_are_refused() {
    let good = analysis(&[
        steady(),
        plain(true, &[(1, 1_500, None), (2, 8_000, Some(9_000))]),
        rich(
            false,
            &[Rich {
                pad: 0,
                at: 5,
                end: None,
                label: "x",
                color: [0; 4],
            }],
        ),
    ]);
    parse(&good).unwrap();
    for end in 0..good.len() {
        assert_eq!(parse(&good[..end]), Err(Refused), "{end}");
    }
    // Any wrong byte is refused or read. It never panics or hangs.
    for at in (0..64).chain(good.len() - 300..good.len()) {
        for value in [0, 1, 0x7F, 0xFF] {
            let mut file = good.clone();
            file[at] = value;
            let _ = parse(&file);
        }
    }
    let sizes = |start: u32, all: u32| [b"PCOB".to_vec(), big(&[start, all])].concat();
    let raw = |body: Vec<u8>| {
        let size = 28 + body.len() as u32;
        [b"PMAI".to_vec(), big(&[28, size]), vec![0; 16], body].concat()
    };
    for body in [
        sizes(12, 0),
        sizes(0, 12),
        sizes(24, 12),
        sizes(12, u32::MAX),
        section(b"PCOB", &big(&[0, 0xFFFF, 0]), &[]),
        section(b"PCOB", &big(&[0, 0, 0]), &[0; 56]),
        section(b"PCO2", &[], &[]),
        section(b"XXXX", &[], &[]).repeat(1001),
    ] {
        assert_eq!(parse(&raw(body)), Err(Refused));
    }
}

#[test]
fn too_many_cues_in_one_file_are_refused() {
    let file = |count: u32| {
        let cues: Vec<_> = (0..count).map(|at| (0, at * 10, None)).collect();
        parse(&analysis(&[
            plain(false, &cues[..cues.len() / 2]),
            plain(false, &cues[cues.len() / 2..]),
        ]))
    };
    assert_eq!(file(1000).unwrap().plain.len(), 1000);
    assert_eq!(file(1002), Err(Refused));
}

#[test]
fn many_tracks_cannot_fill_the_memory_with_one_name_or_file() {
    let dir = TempDir::new();
    let mut songs: Vec<Song> = (1..=3).map(|id| song(id, &format!("S{id}"))).collect();
    let stick = Stick::new(&dir, "e", "a-1", &songs);
    // Three tracks with the same analysis file.
    let cues: Vec<_> = (0..1000).map(|at| (0, at * 10, None)).collect();
    stick.anlz(1, "DAT", &analysis(&[steady(), plain(false, &cues)]));
    for song in &mut songs {
        song.analysis = "/PIONEER/USBANLZ/P001/00000001/ANLZ0000.DAT".into();
    }
    stick.database(&database(&tables(&songs)));
    let exchange = stick.read().unwrap();
    let unread: Vec<_> = exchange.tracks.iter().map(|t| t.marks_unread).collect();
    assert_eq!(unread, [false, false, true]);
    assert!(!exchange.complete);

    let songs: Vec<Song> = (1..=800)
        .map(|id| Song {
            names: [9, 0, 0, 0],
            ..song(id, "x")
        })
        .collect();
    let mut all = tables(&songs);
    all[2].1 = vec![artist(9, &"n".repeat(1_500), true)];
    stick.database(&database(&all));
    assert!(stick.read().unwrap_err().contains("too large"));
}

#[test]
fn marks_that_cannot_be_used_are_counted() {
    let mut track = ExchangeTrack::default();
    let mut warnings = Warnings::default();
    let file = analysis(&[plain(
        true,
        &[
            (1, 1_000, None),
            (1, 2_000, None),
            (2, 5_000, Some(4_000)),
            (200, 1, None),
        ],
    )]);
    let read = parse(&file).unwrap();
    anlz::add_marks(&mut track, &[&read.plain], &mut warnings);
    assert_eq!(cues_of(&track).len(), 2);
    assert_eq!(warnings.count(WarningKind::RepeatedCueSlot), 1);
    assert_eq!(warnings.count(WarningKind::InvalidLoop), 1);
    assert_eq!(warnings.count(WarningKind::InvalidCue), 1);
    assert!(track.marks_unread);
}

// ── Which drive it is ─────────────────────────────────────────────────────────────────────

#[test]
fn systems_name_their_drives() {
    let english = b" Volume in drive E is ABCD-1234\r\n Volume Serial Number is 1A2B-3C4D\r\n";
    assert_eq!(serial_number(english).as_deref(), Some("1a2b-3c4d"));
    let spanish = b" El n\xA3mero de serie del volumen es: 1A2B-3C4D\r\n\r\n";
    assert_eq!(serial_number(spanish).as_deref(), Some("1a2b-3c4d"));
    for none in [
        b"".as_slice(),
        b"\r\n",
        b" Volume Serial Number is 0000-0000\r\n",
        b" Volume in drive E is ABCD-1234\r\n The device is not ready.\r\n",
        b"1A2B-3C4D-5E6F",
    ] {
        assert_eq!(serial_number(none), None);
    }
    let plist = "<key>VolumeName</key>\n<string>X</string>\n<key>VolumeUUID</key>\n\t\
                 <string>0A81F3B1-51D9-3335-B3E3-169C3640360D</string>";
    assert_eq!(
        volume_uuid(plist).as_deref(),
        Some("0a81f3b1-51d9-3335-b3e3-169c3640360d")
    );
    assert_eq!(
        volume_uuid("<key>VolumeUUID</key><string>../x</string>"),
        None
    );
    let mounts = "/dev/sdb1 /media/dj/USB\\040STICK exfat rw 0 0\n/dev/sdc1 /mnt/x vfat rw 0 0\n";
    assert_eq!(
        mounted_device(mounts, Path::new("/media/dj/USB STICK")).as_deref(),
        Some("/dev/sdb1")
    );
    assert_eq!(mounted_device(mounts, Path::new("/media/dj")), None);
}

/// Only the drive that Windows itself is on.
#[cfg(windows)]
#[test]
fn windows_answers_for_its_own_drive() {
    let root = PathBuf::from(std::env::var("SystemDrive").unwrap() + r"\");
    let Drive::Known(volume) = drive_at(&root) else {
        panic!()
    };
    assert_eq!((volume.id.len(), &volume.root), (9, &root));
    assert_eq!(drive_at(&root.join("Windows")), Drive::Folder);
    assert_eq!(drive_at(Path::new(r"\\server\share\")), Drive::Folder);
}

#[test]
fn the_identity_of_a_source_survives_the_library() {
    let dir = TempDir::new();
    let root = dir.0.join("usb");
    let path = root.join("PIONEER/rekordbox/export.pdb");
    let volume = Volume {
        id: "1a2b-3c4d".into(),
        root,
    };
    let key = source_key(&path, Some(&volume));
    assert!(key.starts_with("volume:1a2b-3c4d/"), "{key}");
    assert_eq!(stored_volume(&key, &path), Some(volume));
    assert_eq!(stored_volume(&source_key(&path, None), &path), None);
}

fn places(dir: &TempDir) -> Places {
    let mut places = Places::new(System::Windows, dir.0.join("home"), "data");
    places.drives_known = true;
    places.ask = ask;
    places
}

const LONG: Duration = Duration::from_secs(30);

#[test]
fn drives_for_players_are_found() {
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "e", "a-1", &two());
    // With both libraries on it, the older one counts.
    stick.write("PIONEER/rekordbox/exportLibrary.db", "locked");
    dir.write("f/PIONEER/rekordbox/exportLibrary.db", "locked");
    dir.write("g/PIONEER/rekordbox/export.pdb", "");
    let mut places = places(&dir);
    places.drives = ["e", "f", "g"].map(|name| dir.0.join(name)).into();
    let found = detect(&places, LONG, GO).found;
    let short: Vec<_> = found
        .iter()
        .map(|f| {
            let path = slashes(&f.path).replace(&(slashes(&dir.0) + "/"), "");
            (path, f.blocked, f.volume.as_ref().map(|v| v.id.as_str()))
        })
        .collect();
    assert_eq!(short.len(), 2);
    assert!(short.contains(&("e/PIONEER/rekordbox/export.pdb".into(), None, Some("a-1"))));
    let locked = "f/PIONEER/rekordbox/exportLibrary.db".to_owned();
    assert!(short.contains(&(locked, Some(Blocked::OneLibrary), None)));

    // The same words when the DJ chooses it.
    let e = (ExchangeFormat::PioneerUsb, stick.path());
    for name in ["e", "e/PIONEER", "e/PIONEER/rekordbox"] {
        let folder: PathBuf = dir.0.join(name).components().collect();
        assert_eq!(recognize(&folder).unwrap(), e, "{name}");
    }
    assert_eq!(recognize(&stick.path()).unwrap(), e);
    let newer = stick.path().with_file_name("exportLibrary.db");
    assert_eq!(recognize(&newer).unwrap(), e);
    for name in ["f", "f/PIONEER", "f/PIONEER/rekordbox/exportLibrary.db"] {
        let error = recognize(&dir.0.join(name)).unwrap_err();
        assert_eq!(error, "OneLibrary USB drives are not supported yet.");
    }
}

#[test]
fn a_drive_is_followed_to_its_new_letter() {
    let mut lab = Lab::new();
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "e", "a-1", &two());
    lab.merge(&stick.read().unwrap());
    let mut places = places(&dir);
    places.drives = vec![dir.0.join("e"), dir.0.join("f")];
    let look = |places: &Places, lab: &Lab| {
        let mut sources = recorded_sources(&lab.db).unwrap();
        let status = check_sources(places, &mut sources, LONG, GO);
        (status[0], sources[0].path.clone())
    };
    let e = stick.path();
    assert_eq!(look(&places, &lab), (SourceStatus::Unchanged, e.clone()));

    // A player writes a cue next to the database, not into it.
    stick.anlz(
        1,
        "DAT",
        &analysis(&[steady(), plain(true, &[(1, 5, None)])]),
    );
    assert_eq!(look(&places, &lab).0, SourceStatus::Updated);
    lab.merge(&stick.read().unwrap());

    // Another letter, and another drive at the old one.
    std::fs::rename(dir.0.join("e"), dir.0.join("f")).unwrap();
    let f = Stick {
        dir: &dir,
        name: "f",
    }
    .path();
    assert_eq!(look(&places, &lab), (SourceStatus::Unchanged, f.clone()));
    let other = Stick::new(&dir, "e", "b-2", &two());
    assert_eq!(look(&places, &lab), (SourceStatus::Unchanged, f));
    let found = detect(&places, LONG, GO).found;
    let known = recorded_sources(&lab.db).unwrap();
    let is_known = |found: &Found| {
        source_key(&found.path, found.volume.as_ref())
            == source_key(&known[0].path, known[0].volume.as_ref())
    };
    let new: Vec<_> = found.iter().filter(|found| !is_known(found)).collect();
    assert_eq!((found.len(), new.len()), (2, 1));
    assert_eq!(new[0].path, other.path());

    // Only the other one is there now.
    std::fs::remove_dir_all(dir.0.join("f")).unwrap();
    assert_eq!(look(&places, &lab), (SourceStatus::NotFound, e.clone()));
    // It does not say which one it is, or nobody knows the drives.
    other.write(".volume", "?");
    assert_eq!(look(&places, &lab), (SourceStatus::NotChecked, e.clone()));
    places.drives_known = false;
    assert_eq!(look(&places, &lab).0, SourceStatus::NotChecked);
}

#[test]
fn tracks_move_with_their_drive() {
    let mut lab = Lab::new();
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "e", "a-1", &two());
    lab.mirror(&stick.read().unwrap());
    // What the DJ did with them, and a list of another program with the same track.
    let old = crate::track_meta::path_cache_key(&stick.root().join("Contents/A/One.mp3"));
    lab.run(&format!(
        "UPDATE tracks SET rating = 5, play_count = 9 WHERE title = 'One';
         INSERT INTO crates (id, name, sort_order) VALUES (1, 'Mine', 0);
         INSERT INTO crate_tracks (crate_id, path_key, position) VALUES (1, '{}', 0);",
        old.replace('\'', "''")
    ));
    let rows = |lab: &Lab| -> i64 { lab.value("SELECT COUNT(*) FROM tracks") };
    assert_eq!(rows(&lab), 2);

    std::fs::rename(dir.0.join("e"), dir.0.join("f")).unwrap();
    let moved = Stick {
        dir: &dir,
        name: "f",
    };
    let exchange = moved.read().unwrap();
    let before = lab.dump();
    let preview = lab.preview(&exchange, ImportMode::Mirror);
    assert_eq!(lab.dump(), before, "a preview changes nothing");
    let summary = preview.summary();
    assert_eq!(
        (
            summary.unchanged,
            summary.added,
            summary.missing,
            summary.removed
        ),
        (2, 0, 0, 0)
    );
    assert_eq!((summary.playlists_changed, summary.entries_removed), (0, 0));
    lab.mirror(&exchange);
    assert_eq!(rows(&lab), 2);
    let path: String = lab.value("SELECT path FROM tracks WHERE title = 'One' AND play_count = 9");
    assert_eq!(
        slashes(Path::new(&path)),
        slashes(&moved.root()) + "/Contents/A/One.mp3"
    );
    let kept: i64 = lab
        .value("SELECT COUNT(*) FROM crate_tracks JOIN tracks USING (path_key) WHERE rating = 5");
    assert_eq!(kept, 1);
    for table in ["import_sources", "imported_crates"] {
        let count: i64 = lab.value(&format!("SELECT COUNT(*) FROM {table}"));
        assert_eq!(count, 1, "{table}");
    }
    let name: String = lab.value("SELECT name FROM imported_crates");
    assert_eq!(name, "Rekordbox USB (f)");
    let first = &lab.tree()[0].children[0].tracks[0];
    assert!(slashes(&first.path).contains("/f/Contents/"), "{first:?}");
    // It still knows what it brought, so a Mirror can take it out again.
    moved.database(&database(&tables(&two()[..1])));
    let mut exchange = moved.read().unwrap();
    assert!(!exchange.complete, "the list still names the track");
    exchange.complete = true;
    let preview = lab.preview(&exchange, ImportMode::Mirror);
    assert_eq!(preview.summary().removed, 1);
}

#[test]
fn another_drive_at_the_letter_keeps_its_own_tracks() {
    let mut lab = Lab::new();
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "e", "a-1", &two());
    lab.merge(&stick.read().unwrap());
    std::fs::rename(dir.0.join("e"), dir.0.join("f")).unwrap();
    // It has a file with the name of one of the first drive.
    let other = Stick::new(&dir, "e", "b-2", &[song(1, "One"), song(2, "Else")]);
    lab.merge(&other.read().unwrap());
    let sources: i64 = lab.value("SELECT COUNT(*) FROM import_sources");
    assert_eq!(sources, 2);
    let moved = Stick {
        dir: &dir,
        name: "f",
    };
    let preview = lab.merge(&moved.read().unwrap());
    // `Two` moves. `One` belongs to the other drive as well, so this one gets its own.
    assert_eq!(
        (preview.summary().added, preview.summary().unchanged),
        (1, 1)
    );
    let paths: String =
        lab.value("SELECT group_concat(path, '|') FROM (SELECT path FROM tracks ORDER BY path)");
    let paths: Vec<String> = paths
        .split('|')
        .map(|path| slashes(Path::new(path)).replace(&(slashes(&dir.0) + "/"), ""))
        .collect();
    assert_eq!(
        paths,
        [
            "e/Contents/A/Else.mp3",
            "e/Contents/A/One.mp3",
            "f/Contents/A/One.mp3",
            "f/Contents/A/Two.mp3",
        ]
    );
    // A Mirror of the other drive takes out nothing of the first.
    other.database(&database(&tables(&[song(1, "One")])));
    let mut exchange = other.read().unwrap();
    exchange.complete = true;
    let preview = lab.mirror(&exchange);
    assert_eq!(preview.summary().removed, 1);
    let left: i64 = lab.value("SELECT COUNT(*) FROM tracks");
    assert_eq!(left, 3);
}

#[test]
fn tracks_move_although_another_program_has_them_too() {
    let mut lab = Lab::new();
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "e", "a-1", &two());
    let exchange = stick.read().unwrap();
    lab.merge(&exchange);
    // Another program on the same drive, which is known by its path only.
    let mut other = exchange.clone();
    other.format = ExchangeFormat::EngineDj;
    other.source.volume = None;
    other.source.path = stick.root().join("Engine Library/Database2/m.db");
    lab.merge(&other);
    lab.run("UPDATE tracks SET rating = 5 WHERE title = 'One'");

    // The old letter is now a place without a drive.
    std::fs::rename(dir.0.join("e"), dir.0.join("f")).unwrap();
    std::fs::write(dir.0.join("e"), "").unwrap();
    let moved = Stick {
        dir: &dir,
        name: "f",
    };
    let preview = lab.merge(&moved.read().unwrap());
    assert_eq!(
        (preview.summary().added, preview.summary().unchanged),
        (0, 2)
    );
    let count: i64 = lab.value("SELECT COUNT(*) FROM tracks");
    assert_eq!(count, 2);
    let path: String = lab.value("SELECT path FROM tracks WHERE rating = 5");
    assert!(slashes(Path::new(&path)).ends_with("/f/Contents/A/One.mp3"));
}

#[test]
fn a_known_drive_that_does_not_answer_is_not_a_new_source() {
    let mut lab = Lab::new();
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "e", "a-1", &two());
    lab.merge(&stick.read().unwrap());
    stick.write(".volume", "?");
    let unknown = stick.read().unwrap();
    let error = preview_import(&lab.db, unknown.clone(), &ImportOptions::default(), GO)
        .map(drop)
        .unwrap_err();
    assert!(error.contains("did not say which one"), "{error}");
    // Without a known one at this place, it can be imported.
    let empty = Lab::new();
    preview_import(&empty.db, unknown, &ImportOptions::default(), GO).unwrap();
}

#[test]
fn links_on_a_drive_are_not_followed() {
    let dir = TempDir::new();
    let stick = Stick::new(&dir, "e", "a-1", &two());
    let folder = |name: &str| -> PathBuf { stick.root().join(name).components().collect() };
    std::fs::rename(folder("Contents/A"), dir.0.join("music")).unwrap();
    link(&dir.0.join("music"), &folder("Contents/A"));
    let exchange = read_in(&stick.path(), ask, GO).unwrap();
    assert!(exchange.tracks.is_empty() && !exchange.complete);
    assert_eq!(exchange.warnings.count(WarningKind::UnsupportedLocation), 2);

    std::fs::rename(folder("PIONEER/rekordbox"), dir.0.join("database")).unwrap();
    link(&dir.0.join("database"), &folder("PIONEER/rekordbox"));
    let error = read_in(&stick.path(), ask, GO).unwrap_err();
    assert!(error.contains("does not follow links"), "{error}");
}
