//! USB exports on made-up drives in temporary folders. Nothing here touches a real drive.

use super::drives;
use super::manifest;
use super::names;
use super::players;
use super::*;
use crate::exchange::{
    ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange, engine_dj, m3u8, rekordbox,
    serato,
};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

// ── Helpers ─────────────────────────────────────────────────────────────────────────────────

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "slktr-usb-export-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        put(&self.0, name, bytes)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(root: &Path, rel: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, bytes).unwrap();
    path
}

fn at(root: &Path, rel: &str) -> PathBuf {
    root.join(rel)
}

/// Every file below `folder`, as `/` paths relative to it, sorted.
fn files_in(folder: &Path) -> Vec<String> {
    fn walk(base: &Path, at: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(at) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(found) = path.symlink_metadata() else {
                continue;
            };
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if found.file_type().is_dir() {
                walk(base, &path, out);
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    if folder.is_dir() {
        walk(folder, folder, &mut out);
    }
    out.sort();
    out
}

/// Bytes and times of every file below a folder, to prove that nothing changed.
fn contents(folder: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    fn walk(folder: &Path, out: &mut BTreeMap<PathBuf, (Vec<u8>, SystemTime)>) {
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(found) = path.symlink_metadata() else {
                continue;
            };
            if found.file_type().is_symlink() {
                continue;
            }
            if found.is_dir() {
                walk(&path, out);
            } else {
                let modified = found.modified().unwrap();
                out.insert(path.clone(), (fs::read(&path).unwrap(), modified));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(folder, &mut out);
    out
}

/// Links a folder. Windows needs no special rights for this kind (a junction).
fn link(target: &Path, at: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
    #[cfg(windows)]
    {
        let [at, target] = [at, target].map(|path| path.components().collect::<PathBuf>());
        let done = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([at, target])
            .output()
            .unwrap();
        assert!(done.status.success());
    }
}

const ID: &str = "id-1";

fn id(_: &Path) -> Option<String> {
    Some(ID.to_owned())
}

fn drive(root: &Path, format: &str) -> UsbDrive {
    UsbDrive {
        root: root.to_owned(),
        id: String::new(),
        label: "MADE UP".into(),
        format: format.into(),
        free: 1 << 44,
        size: 1 << 45,
        removable: true,
    }
}

fn library(tracks: Vec<ExchangeTrack>, playlists: Vec<ExchangePlaylist>) -> LibraryExchange {
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "Test");
    exchange.tracks = tracks;
    exchange.playlists = playlists;
    exchange
}

fn track(path: &Path, artist: &str, title: &str) -> ExchangeTrack {
    ExchangeTrack {
        path: path.to_owned(),
        title: Some(title.to_owned()),
        artist: (!artist.is_empty()).then(|| artist.to_owned()),
        ..ExchangeTrack::default()
    }
}

fn track_path(path: &Path) -> ExchangeTrack {
    let title = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned());
    ExchangeTrack {
        path: path.to_owned(),
        title,
        ..ExchangeTrack::default()
    }
}

fn list(name: &str, tracks: &[usize]) -> ExchangePlaylist {
    ExchangePlaylist {
        tracks: tracks.to_vec(),
        ..ExchangePlaylist::new(name)
    }
}

fn plan_ok(exchange: LibraryExchange, drive: &UsbDrive, options: &UsbOptions) -> UsbPlan {
    plan_with(exchange, &[], drive, options, &mut |_| {}, &|| false, &id).unwrap()
}

fn run_ok(plan: &UsbPlan, backups: &Path) -> UsbReport {
    run_with(plan, backups, &mut |_| {}, &|| false, &id)
}

fn manifest_of(root: &Path) -> manifest::Manifest {
    match manifest::Manifest::read(root).unwrap() {
        manifest::Read::Good(manifest) => manifest,
        _ => panic!("the drive has no good manifest"),
    }
}

fn options_with(lists: &[UsbList]) -> UsbOptions {
    UsbOptions {
        lists: lists.to_vec(),
        ..UsbOptions::default()
    }
}

fn sparse_file(path: &Path, size: u64) -> bool {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    #[cfg(unix)]
    {
        let Ok(file) = fs::File::create(path) else {
            return false;
        };
        file.set_len(size).is_ok()
    }
    #[cfg(windows)]
    {
        if fs::File::create(path).is_err() {
            return false;
        }
        let marked = std::process::Command::new("fsutil")
            .args(["sparse", "setflag"])
            .arg(path)
            .output();
        if !marked.is_ok_and(|done| done.status.success()) {
            return false;
        }
        let Ok(file) = fs::File::options().write(true).open(path) else {
            return false;
        };
        file.set_len(size).is_ok()
    }
}

// ── Made-up audio files ─────────────────────────────────────────────────────────────────────

fn wav_bytes(rate: u32, bits: u16) -> Vec<u8> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: bits,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec).unwrap();
        for at in 0..64i32 {
            match bits {
                16 => writer.write_sample((at * 100 - 3200) as i16).unwrap(),
                32 => writer.write_sample(at * 1000 - 32_000).unwrap(),
                _ => unreachable!(),
            }
        }
        writer.finalize().unwrap();
    }
    cursor.into_inner()
}

fn extended80(rate: u32) -> [u8; 10] {
    let (exponent, fraction): (u16, u64) = match rate {
        44_100 => (0x400E, 0xAC44_0000_0000_0000),
        96_000 => (0x400F, 0xBB80_0000_0000_0000),
        other => panic!("made-up AIFF rate {other}"),
    };
    let mut out = [0u8; 10];
    out[..2].copy_from_slice(&exponent.to_be_bytes());
    out[2..].copy_from_slice(&fraction.to_be_bytes());
    out
}

fn aiff_chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = name.to_vec();
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn aiff_bytes(rate: u32, bits: u16) -> Vec<u8> {
    let frames = 32u32;
    let mut common = vec![0, 1];
    common.extend(frames.to_be_bytes());
    common.extend(bits.to_be_bytes());
    common.extend(extended80(rate));
    let mut sound = vec![0u8; 8];
    sound.resize(8 + frames as usize * usize::from(bits / 8), 0);
    let mut body = b"AIFF".to_vec();
    body.extend(aiff_chunk(b"COMM", &common));
    body.extend(aiff_chunk(b"SSND", &sound));
    let mut out = b"FORM".to_vec();
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    out
}

fn mp4_box(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = ((payload.len() as u32) + 8).to_be_bytes().to_vec();
    out.extend(tag);
    out.extend(payload);
    out
}

/// The smallest MP4 that lofty reads as ALAC: ftyp, moov with one audio track, and mdat.
fn alac_m4a() -> Vec<u8> {
    let ftyp = mp4_box(b"ftyp", b"M4A ");
    let mut config = Vec::new();
    config.extend(0u32.to_be_bytes()); // version and flags
    config.extend(4096u32.to_be_bytes()); // samples per frame
    config.push(0); // compatible version
    config.push(16); // sample size
    config.extend([40, 10, 14]); // rice history
    config.push(2); // channels
    config.extend(0u16.to_be_bytes()); // max run
    config.extend(4096u32.to_be_bytes()); // max frame size
    config.extend(705_600u32.to_be_bytes()); // average bitrate
    config.extend(44_100u32.to_be_bytes()); // sample rate
    assert_eq!(config.len(), 28);

    let mut entry = Vec::new();
    entry.extend([0u8; 6]);
    entry.extend([0, 1]); // data reference
    entry.extend(0u16.to_be_bytes()); // version
    entry.extend(0u16.to_be_bytes()); // revision
    entry.extend(0u32.to_be_bytes()); // vendor
    entry.extend(2u16.to_be_bytes()); // channels
    entry.extend(16u16.to_be_bytes()); // sample size
    entry.extend(0u16.to_be_bytes()); // compression id
    entry.extend(0u16.to_be_bytes()); // packet size
    entry.extend((44_100u32 << 16).to_be_bytes()); // sample rate 16.16
    entry.extend(mp4_box(b"alac", &config));
    assert_eq!(entry.len(), 64);
    let entry = mp4_box(b"alac", &entry);

    let mut stsd_payload = Vec::new();
    stsd_payload.extend(0u32.to_be_bytes()); // version and flags
    stsd_payload.extend(1u32.to_be_bytes()); // entry count
    stsd_payload.extend(entry);
    assert_eq!(stsd_payload.len(), 80);
    let stsd = mp4_box(b"stsd", &stsd_payload);
    let stbl = mp4_box(b"stbl", &stsd);
    let minf = mp4_box(b"minf", &stbl);

    let mut hdlr_payload = vec![0u8; 8];
    hdlr_payload.extend(b"soun");
    let hdlr = mp4_box(b"hdlr", &hdlr_payload);

    let mut mdhd_payload = Vec::new();
    mdhd_payload.extend(0u32.to_be_bytes()); // version and flags
    mdhd_payload.extend(0u32.to_be_bytes()); // creation
    mdhd_payload.extend(0u32.to_be_bytes()); // modification
    mdhd_payload.extend(44_100u32.to_be_bytes()); // timescale
    mdhd_payload.extend(44_100u32.to_be_bytes()); // duration
    let mdhd = mp4_box(b"mdhd", &mdhd_payload);

    let mut mdia_payload = hdlr;
    mdia_payload.extend(mdhd);
    mdia_payload.extend(minf);
    let mdia = mp4_box(b"mdia", &mdia_payload);
    let trak = mp4_box(b"trak", &mdia);
    let moov = mp4_box(b"moov", &trak);
    let mdat = mp4_box(b"mdat", &[0u8; 16]);
    [ftyp, moov, mdat].concat()
}

// ── a. Free space ───────────────────────────────────────────────────────────────────────────

#[test]
fn needed_space_counts_blocks_reserve_and_lists() {
    let temp = TempDir::new();
    let small = temp.write("music/small.mp3", vec![7u8; 100]);
    let big = temp.write("music/big.mp3", vec![3u8; BLOCK as usize + 1]);
    let exchange = || {
        library(
            vec![track(&small, "A", "Small"), track(&big, "A", "Big")],
            vec![list("Set", &[0, 1])],
        )
    };
    let drive_root = temp.join("drive");
    fs::create_dir_all(&drive_root).unwrap();
    let d = drive(&drive_root, "exFAT");
    let plan = plan_ok(exchange(), &d, &UsbOptions::default());
    let blocks = |size: u64| size.div_ceil(BLOCK) * BLOCK;
    let kinds = plan.lists.len() as u64 + 1;
    let lists = plan.playlists as u64 * BLOCK + plan.tracks.len() as u64 * LIST_BYTES * kinds;
    let expected = blocks(100) + blocks(BLOCK + 1) + lists + RESERVE;
    assert_eq!(plan.playlists, 1);
    assert_eq!(plan.needed, expected);
    assert_eq!(plan.count(|action| *action == Action::Copy), 2);

    let mut exact = d.clone();
    exact.free = plan.needed;
    assert!(plan_ok(exchange(), &exact, &UsbOptions::default()).fits());
    let mut short = d.clone();
    short.free = plan.needed - 1;
    assert!(!plan_ok(exchange(), &short, &UsbOptions::default()).fits());

    let tiny_root = temp.join("tiny");
    fs::create_dir_all(&tiny_root).unwrap();
    let mut tiny = drive(&tiny_root, "exFAT");
    tiny.free = 1024;
    let tiny_plan = plan_ok(exchange(), &tiny, &UsbOptions::default());
    assert!(!tiny_plan.fits());
    let report = run_ok(&tiny_plan, &temp.join("backups"));
    assert_eq!(report.stopped, Some(UsbStop::Full));
    assert!(files_in(&tiny_root).is_empty());
    assert!(!tiny_root.join("SLKTR").exists());
}

// ── b. FAT32 4 GB limit ─────────────────────────────────────────────────────────────────────

#[test]
fn files_over_four_gigabytes_are_only_too_large_on_fat32() {
    assert!(super::too_large(u64::from(u32::MAX) + 1, FileSystem::Fat32));
    assert!(!super::too_large(u64::from(u32::MAX), FileSystem::Fat32));
    assert!(!super::too_large(
        u64::from(u32::MAX) + 1,
        FileSystem::ExFat
    ));
    assert_eq!(FileSystem::Fat32.largest_file(), u64::from(u32::MAX));

    let temp = TempDir::new();
    let huge = temp.join("music/huge.flac");
    if !sparse_file(&huge, 4 * 1024 * 1024 * 1024) {
        return;
    }
    let exchange = || library(vec![track_path(&huge)], Vec::new());
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let fat = plan_ok(exchange(), &drive(&root, "FAT32"), &UsbOptions::default());
    assert_eq!(fat.tracks[0].action, Action::Skip(Missing::TooLarge));
    let exfat = plan_ok(exchange(), &drive(&root, "exFAT"), &UsbOptions::default());
    assert_eq!(exfat.tracks[0].action, Action::Copy);
    assert!(exfat.tracks[0].place.ends_with("/huge.flac"));
}

// ── c. Names and rename reasons ─────────────────────────────────────────────────────────────

#[test]
fn names_replace_bad_characters_and_reserved_words() {
    assert_eq!(
        names::folder(r#"a<b>c:d"e/f\g|h?i*j"#),
        "a_b_c_d_e_f_g_h_i_j"
    );
    assert_eq!(names::folder("tab\there\n"), "tab_here_");
    assert_eq!(names::folder(" .hidden. "), "_hidden");
    assert_eq!(names::folder("trailing dots..."), "trailing dots");
    assert_eq!(names::folder("trailing . "), "trailing");
    assert_eq!(names::folder(".."), "_");
    assert_eq!(names::folder(""), "_");

    for (name, wanted) in [
        ("CON", "CON_"),
        ("con", "con_"),
        ("NUL", "NUL_"),
        ("PRN", "PRN_"),
        ("AUX", "AUX_"),
        ("COM0", "COM0_"),
        ("COM1", "COM1_"),
        ("COM9", "COM9_"),
        ("LPT1", "LPT1_"),
        ("LPT9", "LPT9_"),
        ("CONIN$", "CONIN$_"),
        ("CONOUT$", "CONOUT$_"),
        ("CLOCK$", "CLOCK$_"),
        ("COM¹", "COM¹_"),
        ("LPT².txt", "LPT²_.txt"),
        ("COM¹.txt", "COM¹_.txt"),
        ("nul.txt", "nul_.txt"),
        ("COM10", "COM10"),
        ("CONSOLE", "CONSOLE"),
    ] {
        assert_eq!(names::folder(name), wanted, "{name}");
    }

    for plain in ["Song.mp3", "Ünïcode.mp3", "a b.mp3", "x (2).mp3"] {
        assert!(names::is_plain(plain), "{plain}");
    }
    for bad in [
        "", "..", ".", "a/b", "a\\b", "CON", "NUL.txt", "COM1", "LPT9", "COM¹", ".hidden",
        "trail.", "trail ", "a:b", "a?b", " a",
    ] {
        assert!(!names::is_plain(bad), "{bad}");
    }
}

#[test]
fn names_stay_within_limits_and_number_duplicates() {
    assert_eq!(names::folder(&"a".repeat(100)).len(), 40);
    assert_eq!(names::folder(&"日".repeat(100)).chars().count(), 40);
    // Emoji count as two UTF-16 units each.
    assert_eq!(names::folder(&"😀".repeat(100)).chars().count(), 20);
    assert!(names::is_plain(&"日".repeat(80)));
    // 81 CJK characters are 243 UTF-8 bytes, over the 240 byte limit.
    assert!(!names::is_plain(&"日".repeat(81)));

    let long_stem = "x".repeat(100);
    let named = names::file(&long_stem, "mp3", 1);
    assert_eq!(named, format!("{}.mp3", "x".repeat(80)));
    let numbered = names::file(&long_stem, "mp3", 2);
    assert_eq!(numbered, format!("{} (2).mp3", "x".repeat(76)));
    assert_eq!(
        names::file("song", &"e".repeat(20), 1),
        format!("song.{}", "e".repeat(10))
    );
    assert_eq!(names::file("Version", "mp3", 2), "Version (2).mp3");
    assert_eq!(names::file("Version", "mp3", 3), "Version (3).mp3");
    assert_eq!(names::file("Version", "mp3", 1), "Version.mp3");
}

#[test]
fn rename_reasons_follow_the_first_rule() {
    use RenameReason::*;
    let long_stem = "x".repeat(100);
    let cases: Vec<(String, String, String, Option<RenameReason>)> = vec![
        ("Song".into(), "mp3".into(), "Song.mp3".into(), None),
        (
            "a:b".into(),
            "mp3".into(),
            "a_b.mp3".into(),
            Some(Characters),
        ),
        (
            ".hidden".into(),
            "mp3".into(),
            "_hidden.mp3".into(),
            Some(Characters),
        ),
        (
            "trail.".into(),
            "mp3".into(),
            "trail.mp3".into(),
            Some(Characters),
        ),
        (
            "trail ".into(),
            "mp3".into(),
            "trail.mp3".into(),
            Some(Characters),
        ),
        (
            " lead".into(),
            "mp3".into(),
            "lead.mp3".into(),
            Some(Characters),
        ),
        (
            "CON".into(),
            "txt".into(),
            "CON_.txt".into(),
            Some(ReservedName),
        ),
        (
            "nul".into(),
            "mp3".into(),
            "nul_.mp3".into(),
            Some(ReservedName),
        ),
        (
            "COM1".into(),
            "mp3".into(),
            "COM1_.mp3".into(),
            Some(ReservedName),
        ),
        (
            "LPT9".into(),
            "wav".into(),
            "LPT9_.wav".into(),
            Some(ReservedName),
        ),
        (
            "COM¹".into(),
            "mp3".into(),
            "COM¹_.mp3".into(),
            Some(ReservedName),
        ),
        (
            "CONIN$".into(),
            "wav".into(),
            "CONIN$_.wav".into(),
            Some(ReservedName),
        ),
        (
            long_stem.clone(),
            "mp3".into(),
            format!("{}.mp3", "x".repeat(80)),
            Some(TooLong),
        ),
        (
            "x".repeat(81),
            "wav".into(),
            format!("{}.wav", "x".repeat(80)),
            Some(TooLong),
        ),
        (
            long_stem.clone(),
            "mp3".into(),
            format!("{} (2).mp3", "x".repeat(76)),
            Some(TooLong),
        ),
        (
            "song".into(),
            "e".repeat(20),
            format!("song.{}", "e".repeat(10)),
            Some(TooLong),
        ),
        (
            "Song".into(),
            "mp3".into(),
            "Song (2).mp3".into(),
            Some(Duplicate),
        ),
        (
            "song".into(),
            "mp3".into(),
            "song (3).mp3".into(),
            Some(Duplicate),
        ),
        // Earlier rules come first.
        (
            "a:b".into(),
            "mp3".into(),
            "a_b (2).mp3".into(),
            Some(Characters),
        ),
        (
            "CON".into(),
            "mp3".into(),
            "CON_ (2).mp3".into(),
            Some(ReservedName),
        ),
    ];
    for (stem, extension, chosen, wanted) in cases {
        assert_eq!(
            names::reason(&stem, &extension, &chosen),
            wanted,
            "{stem}.{extension} -> {chosen}"
        );
    }
}

#[test]
fn plan_gives_a_reason_for_every_renamed_track() {
    let temp = TempDir::new();
    let plain = temp.write("music/plain/Plain Song.mp3", b"plain");
    let hidden = temp.write("music/hidden/.hidden.mp3", b"hidden");
    let long = temp.write(&format!("music/long/{}.mp3", "L".repeat(100)), b"long");
    let dup1 = temp.write("music/one/Song.mp3", b"one");
    let dup2 = temp.write("music/two/song.mp3", b"two");
    let dup3 = temp.write("music/three/Song.mp3", b"three");
    let exchange = || {
        library(
            vec![
                track(&plain, "Artist", "Plain"),
                track(&hidden, "Artist", "Hidden"),
                track(&long, "Artist", "Long"),
                track(&dup1, "Artist", "One"),
                track(&dup2, "Artist", "Two"),
                track(&dup3, "Artist", "Three"),
            ],
            Vec::new(),
        )
    };
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let plan = plan_ok(exchange(), &d, &UsbOptions::default());
    let reasons: Vec<(bool, Option<RenameReason>)> = plan
        .tracks
        .iter()
        .map(|track| (track.renamed, track.rename_reason))
        .collect();
    assert_eq!(
        reasons,
        vec![
            (false, None),
            (true, Some(RenameReason::Characters)),
            (true, Some(RenameReason::TooLong)),
            (false, None),
            (true, Some(RenameReason::Duplicate)),
            (true, Some(RenameReason::Duplicate)),
        ]
    );
    for planned in &plan.tracks {
        assert_eq!(planned.renamed, planned.rename_reason.is_some());
        assert_eq!(planned.rename_reason(), planned.rename_reason);
        assert!(planned.place.len() <= 137, "{}", planned.place);
    }
    assert!(plan.tracks[1].place.ends_with("/_hidden.mp3"));
    assert_eq!(
        plan.tracks[2].place.rsplit('/').next().unwrap(),
        format!("{}.mp3", "L".repeat(80))
    );
    assert!(plan.tracks[4].place.ends_with("/song (2).mp3"));
    assert!(plan.tracks[5].place.ends_with("/Song (3).mp3"));

    let report = run_ok(&plan, &temp.join("backups"));
    assert_eq!((report.copied, report.stopped), (6, None));

    // Known tracks from the manifest keep the same reasons on the next plan.
    let again = plan_ok(exchange(), &d, &UsbOptions::default());
    let again_reasons: Vec<(bool, Option<RenameReason>)> = again
        .tracks
        .iter()
        .map(|track| (track.renamed, track.rename_reason()))
        .collect();
    assert_eq!(again_reasons, reasons);
    assert!(
        again
            .tracks
            .iter()
            .all(|track| track.action == Action::Unchanged)
    );
}

// ── d. Copy pipeline ────────────────────────────────────────────────────────────────────────

#[test]
fn copies_go_through_a_checked_partial_file_and_leave_the_source_alone() {
    let temp = TempDir::new();
    // An ID3 header and made-up bytes that a tag rewrite would change.
    let mut bytes = b"ID3\x04\x00\x00\x00\x00\x00\x10TIT2\x00\x00\x00\x05\x00\x00\x00Made".to_vec();
    bytes.extend((0..2_300_000u32).map(|at| (at.wrapping_mul(31) % 251) as u8));
    let source = temp.write("music/Artist/Tagged Track.mp3", &bytes);
    let before_bytes = fs::read(&source).unwrap();
    let before_time = fs::metadata(&source).unwrap().modified().unwrap();
    let exchange = library(vec![track(&source, "Artist", "Tagged")], Vec::new());
    let root = temp.join("drive");
    put(
        &root,
        "SLKTR/.partial/99.part",
        b"left over from a run that stopped",
    );
    let d = drive(&root, "exFAT");
    let plan = plan_ok(exchange, &d, &UsbOptions::default());
    assert_eq!(plan.tracks[0].action, Action::Copy);

    let seen_partial = Cell::new(false);
    let seen_final_early = Cell::new(false);
    let mut chunks = 0usize;
    let mut progress = |at: UsbProgress| {
        if at.step == UsbStep::Music && at.bytes > 0 && at.bytes < at.all_bytes {
            chunks += 1;
            let parts = files_in(&root.join("SLKTR/.partial"));
            if parts.iter().any(|name| {
                name.ends_with(".part") && name.chars().next().is_some_and(|c| c.is_ascii_digit())
            }) {
                seen_partial.set(true);
            }
            let final_path = root.join("SLKTR/Music/Artist/Tagged Track.mp3");
            if final_path.exists() {
                seen_final_early.set(true);
            }
        }
    };
    let report = run_with(&plan, &temp.join("backups"), &mut progress, &|| false, &id);
    assert_eq!(
        (report.copied, report.failed.len(), report.stopped),
        (1, 0, None)
    );
    assert!(chunks >= 2, "the copy went in chunks");
    assert!(seen_partial.get(), "the copy was written to SLKTR/.partial");
    assert!(
        !seen_final_early.get(),
        "the finished name appears only after the check"
    );

    let placed = root.join("SLKTR/Music/Artist/Tagged Track.mp3");
    assert_eq!(fs::read(&placed).unwrap(), bytes);
    assert_eq!(fs::read(&source).unwrap(), before_bytes);
    assert_eq!(
        fs::metadata(&source).unwrap().modified().unwrap(),
        before_time
    );
    assert_eq!(
        files_in(&root),
        [
            "SLKTR/Music/Artist/Tagged Track.mp3",
            "SLKTR/slktr-usb.json"
        ]
    );
    assert!(!root.join("SLKTR/.partial").exists());
    assert!(!root.join("SLKTR/.partial/run.txt").exists());
}

#[test]
fn a_failed_copy_with_a_shared_title_does_not_hide_the_next_success() {
    let temp = TempDir::new();
    let first = temp.write("music/a/one.mp3", b"first source");
    let second = temp.write("music/b/two.mp3", b"second source");
    let exchange = library(
        vec![
            track(&first, "Artist", "Same Title"),
            track(&second, "Artist", "Same Title"),
        ],
        Vec::new(),
    );
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let plan = plan_ok(exchange, &d, &UsbOptions::default());
    assert_eq!(
        plan.tracks
            .iter()
            .map(|track| track.action)
            .collect::<Vec<_>>(),
        [Action::Copy, Action::Copy]
    );
    // A file appears at the first place after the plan was made.
    put(&root, &plan.tracks[0].place, b"blocking file");
    let report = run_ok(&plan, &temp.join("backups"));
    assert_eq!(report.stopped, None);
    assert_eq!(report.copied, 1);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, "Same Title");
    assert_eq!(
        fs::read(root.join(&plan.tracks[1].place)).unwrap(),
        b"second source"
    );
    let saved = manifest_of(&root);
    let keys: Vec<String> = saved.music.iter().map(|music| music.key.clone()).collect();
    assert!(
        keys.contains(&manifest::key(&second)),
        "the second copy is in the manifest"
    );
    assert!(!keys.contains(&manifest::key(&first)));
}

// ── e. Unchanged, updates and changed copies ────────────────────────────────────────────────

#[test]
fn a_second_run_skips_unchanged_files_and_updates_changed_sources() {
    let temp = TempDir::new();
    let one = temp.write("private-music-folder/one.mp3", b"one v1");
    let two = temp.write("private-music-folder/two.mp3", b"two v1");
    let exchange = || {
        library(
            vec![track(&one, "A", "One"), track(&two, "A", "Two")],
            vec![list("Set", &[0, 1])],
        )
    };
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let backups = temp.join("backups");
    let first = run_ok(&plan_ok(exchange(), &d, &UsbOptions::default()), &backups);
    assert_eq!((first.copied, first.stopped), (2, None));

    let copy_one = at(&root, "SLKTR/Music/A/one.mp3");
    let copy_two = at(&root, "SLKTR/Music/A/two.mp3");
    let one_mtime = fs::metadata(&copy_one).unwrap().modified().unwrap();
    let two_mtime = fs::metadata(&copy_two).unwrap().modified().unwrap();
    let text = fs::read_to_string(at(&root, "SLKTR/slktr-usb.json")).unwrap();
    assert!(
        !text.contains("private-music-folder"),
        "the computer's path is not on the drive"
    );
    let saved = manifest_of(&root);
    assert_eq!(saved.music.len(), 2);
    assert!(
        saved
            .music
            .iter()
            .any(|music| music.key == manifest::key(&one))
    );
    assert!(
        saved
            .music
            .iter()
            .any(|music| music.key == manifest::key(&two))
    );

    let second_plan = plan_ok(exchange(), &d, &UsbOptions::default());
    assert!(
        second_plan
            .tracks
            .iter()
            .all(|track| track.action == Action::Unchanged)
    );
    let second = run_ok(&second_plan, &backups);
    assert_eq!(
        (second.copied, second.unchanged, second.stopped),
        (0, 2, None)
    );
    assert_eq!(
        fs::metadata(&copy_one).unwrap().modified().unwrap(),
        one_mtime
    );
    assert_eq!(
        fs::metadata(&copy_two).unwrap().modified().unwrap(),
        two_mtime
    );
    assert!(!root.join("SLKTR/.partial").exists());

    // The source grew.
    fs::write(&one, b"one v2 with more bytes").unwrap();
    let third_plan = plan_ok(exchange(), &d, &UsbOptions::default());
    assert_eq!(third_plan.tracks[0].action, Action::Update);
    assert_eq!(third_plan.tracks[1].action, Action::Unchanged);
    let third = run_ok(&third_plan, &backups);
    assert_eq!((third.copied, third.unchanged, third.stopped), (1, 1, None));
    assert_eq!(fs::read(&copy_one).unwrap(), b"one v2 with more bytes");
    assert_eq!(
        fs::metadata(&copy_two).unwrap().modified().unwrap(),
        two_mtime
    );

    // Only the source's time changed.
    let future = SystemTime::now() + Duration::from_secs(600);
    fs::File::options()
        .write(true)
        .open(&two)
        .unwrap()
        .set_modified(future)
        .unwrap();
    let fourth_plan = plan_ok(exchange(), &d, &UsbOptions::default());
    assert_eq!(fourth_plan.tracks[0].action, Action::Unchanged);
    assert_eq!(fourth_plan.tracks[1].action, Action::Update);
    let fourth = run_ok(&fourth_plan, &backups);
    assert_eq!((fourth.copied, fourth.stopped), (1, None));
    assert_eq!(fs::read(&copy_two).unwrap(), b"two v1");
}

#[test]
fn copies_changed_by_another_program_are_kept_unless_replacing_tracks() {
    let temp = TempDir::new();
    let a = temp.write("music/a.mp3", b"alpha original");
    let b = temp.write("music/b.mp3", b"bravo original");
    let make = || {
        library(
            vec![track(&a, "A", "Alpha"), track(&b, "A", "Bravo")],
            vec![list("Set", &[0, 1])],
        )
    };
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let backups = temp.join("backups");
    let first = run_ok(&plan_ok(make(), &d, &UsbOptions::default()), &backups);
    assert_eq!(first.copied, 2);
    let copy_a = at(&root, "SLKTR/Music/A/a.mp3");
    let copy_b = at(&root, "SLKTR/Music/A/b.mp3");

    // Another program changed the size of one copy and the time of the other.
    fs::write(&copy_a, b"alpha changed by another program").unwrap();
    let future = SystemTime::now() + Duration::from_secs(600);
    fs::File::options()
        .write(true)
        .open(&copy_b)
        .unwrap()
        .set_modified(future)
        .unwrap();
    let changed_plan = plan_ok(make(), &d, &UsbOptions::default());
    assert_eq!(
        changed_plan
            .tracks
            .iter()
            .map(|track| track.action)
            .collect::<Vec<_>>(),
        [Action::Changed, Action::Changed]
    );
    let kept = run_ok(&changed_plan, &backups);
    assert_eq!((kept.copied, kept.kept, kept.stopped), (0, 2, None));
    assert_eq!(
        fs::read(&copy_a).unwrap(),
        b"alpha changed by another program"
    );
    assert_eq!(fs::metadata(&copy_b).unwrap().modified().unwrap(), future);

    let replace = UsbOptions {
        replace_tracks: true,
        ..UsbOptions::default()
    };
    let replace_plan = plan_ok(make(), &d, &replace);
    assert_eq!(
        replace_plan
            .tracks
            .iter()
            .map(|track| track.action)
            .collect::<Vec<_>>(),
        [Action::Update, Action::Update]
    );
    let replaced = run_ok(&replace_plan, &backups);
    assert_eq!((replaced.copied, replaced.stopped), (2, None));
    assert_eq!(fs::read(&copy_a).unwrap(), b"alpha original");
    assert_eq!(fs::read(&copy_b).unwrap(), b"bravo original");
    let final_plan = plan_ok(make(), &d, &UsbOptions::default());
    assert!(
        final_plan
            .tracks
            .iter()
            .all(|track| track.action == Action::Unchanged)
    );

    // A source at a new path is a new track, and the old copies stay.
    let moved = temp.write("music/moved.mp3", b"alpha original");
    let moved_plan = plan_ok(
        library(vec![track(&moved, "A", "Alpha")], vec![list("Set", &[0])]),
        &d,
        &UsbOptions::default(),
    );
    assert_eq!(moved_plan.tracks[0].action, Action::Copy);
    assert_eq!(moved_plan.earlier, 2);
}

// ── f. Cancelled and interrupted runs ───────────────────────────────────────────────────────

#[test]
fn a_cancelled_run_leaves_finished_files_and_old_lists_and_resumes() {
    let temp = TempDir::new();
    let one = temp.write("music/one.mp3", b"one bytes");
    let two = temp.write("music/two.mp3", b"two bytes");
    let three = temp.write("music/three.mp3", b"three bytes");
    let four = temp.write("music/four.mp3", b"four bytes");
    let five = temp.write("music/five.mp3", b"five bytes");
    let small = || {
        library(
            vec![
                track(&one, "A", "One"),
                track(&two, "A", "Two"),
                track(&three, "A", "Three"),
            ],
            vec![list("Set", &[0, 1, 2])],
        )
    };
    let big = || {
        library(
            vec![
                track(&one, "A", "One"),
                track(&two, "A", "Two"),
                track(&three, "A", "Three"),
                track(&four, "A", "Four"),
                track(&five, "A", "Five"),
            ],
            vec![list("Set", &[0, 1, 2, 3, 4])],
        )
    };
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let backups = temp.join("backups");
    let first = run_ok(&plan_ok(small(), &d, &UsbOptions::default()), &backups);
    assert_eq!(first.copied, 3);
    let list_path = at(&root, "SLKTR/Playlists/Set.m3u8");
    let old_list = fs::read(&list_path).unwrap();

    let plan = plan_ok(big(), &d, &UsbOptions::default());
    assert_eq!(plan.count(|action| *action == Action::Unchanged), 3);
    assert_eq!(plan.count(|action| *action == Action::Copy), 2);
    let cancel = Cell::new(false);
    let mut progress = |at: UsbProgress| {
        if at.step == UsbStep::Music && at.done == 1 && at.bytes < at.all_bytes {
            cancel.set(true);
        }
    };
    let report = run_with(&plan, &backups, &mut progress, &|| cancel.get(), &id);
    assert_eq!(report.stopped, Some(UsbStop::Cancelled));
    assert_eq!(report.copied, 1);
    assert_eq!(report.remaining, 1);
    assert_eq!(
        fs::read(at(&root, "SLKTR/Music/A/four.mp3")).unwrap(),
        b"four bytes"
    );
    assert!(!at(&root, "SLKTR/Music/A/five.mp3").exists());
    assert_eq!(
        fs::read(&list_path).unwrap(),
        old_list,
        "old lists stay on a cancel"
    );
    assert!(!root.join("SLKTR/.partial").exists());
    assert!(!root.join("SLKTR/.partial/run.txt").exists());
    let saved = manifest_of(&root);
    assert!(
        saved
            .music
            .iter()
            .any(|music| music.key == manifest::key(&four))
    );
    assert!(
        !saved
            .music
            .iter()
            .any(|music| music.key == manifest::key(&five))
    );

    let resume = plan_ok(big(), &d, &UsbOptions::default());
    assert_eq!(resume.count(|action| *action == Action::Unchanged), 4);
    assert_eq!(resume.count(|action| *action == Action::Copy), 1);
    let final_report = run_ok(&resume, &backups);
    assert_eq!((final_report.copied, final_report.stopped), (1, None));
    assert_eq!(
        fs::read(at(&root, "SLKTR/Music/A/five.mp3")).unwrap(),
        b"five bytes"
    );
    let new_list = fs::read_to_string(&list_path).unwrap();
    assert!(new_list.contains("five.mp3"));
    assert_ne!(new_list.as_bytes(), old_list.as_slice());
    assert!(!root.join("SLKTR/.partial").exists());
}

#[test]
fn a_finished_copy_without_a_manifest_is_recognized_by_its_contents() {
    let temp = TempDir::new();
    let song = temp.write("music/Artist/Song.mp3", b"song bytes for the drive");
    let other = temp.write("music/Artist/Other.mp3", b"other bytes");
    let root = temp.join("drive");
    put(
        &root,
        "SLKTR/Music/Artist/Song.mp3",
        b"song bytes for the drive",
    );
    let d = drive(&root, "exFAT");
    let exchange = || {
        library(
            vec![
                track(&song, "Artist", "Song"),
                track(&other, "Artist", "Other"),
            ],
            Vec::new(),
        )
    };
    let plan = plan_ok(exchange(), &d, &UsbOptions::default());
    assert_eq!(plan.tracks[0].action, Action::Unchanged);
    assert_eq!(plan.tracks[1].action, Action::Copy);
    let report = run_ok(&plan, &temp.join("backups"));
    assert_eq!(
        (report.copied, report.unchanged, report.stopped),
        (1, 1, None)
    );
    assert_eq!(
        fs::read(at(&root, "SLKTR/Music/Artist/Song.mp3")).unwrap(),
        b"song bytes for the drive"
    );
    assert_eq!(
        fs::read(at(&root, "SLKTR/Music/Artist/Other.mp3")).unwrap(),
        b"other bytes"
    );

    // A file with the name but other contents is not taken for the track.
    let other_root = temp.join("drive2");
    put(
        &other_root,
        "SLKTR/Music/Artist/Song.mp3",
        b"different bytes on the drive!",
    );
    let plan = plan_ok(
        exchange(),
        &drive(&other_root, "exFAT"),
        &UsbOptions::default(),
    );
    assert_eq!(plan.tracks[0].action, Action::Copy);
    assert!(plan.tracks[0].place.ends_with("/Song (2).mp3"));
    assert_eq!(
        plan.tracks[0].rename_reason(),
        Some(RenameReason::Duplicate)
    );
}

#[test]
fn engine_dj_work_can_resume_and_foreign_or_open_databases_are_left_out() {
    let temp = TempDir::new();
    let song = temp.write("music/Artist/Song.mp3", wav_bytes(44_100, 16));
    let exchange = || {
        library(
            vec![track(&song, "Artist", "Song")],
            vec![list("Set", &[0])],
        )
    };
    let backups = temp.join("backups");
    let opts = options_with(&[UsbList::EngineDj]);
    let root = temp.join("drive");
    fs::create_dir_all(root.join("Engine Library/Database2")).unwrap();
    put(
        &root,
        "SLKTR/slktr-usb.json",
        br#"{"version":1,"engine":["old-id"]}"#,
    );
    let d = drive(&root, "exFAT");
    let plan = plan_ok(exchange(), &d, &opts);
    assert!(plan.left_out.is_empty(), "{:?}", plan.left_out);
    assert!(plan.lists.contains(&UsbList::EngineDj));
    let report = run_ok(&plan, &backups);
    assert_eq!(report.stopped, None);
    let mdb = root.join("Engine Library/Database2/m.db");
    assert!(mdb.is_file());
    let saved = manifest_of(&root);
    assert!(saved.engine.contains(&"old-id".to_owned()));
    let id = engine_dj::database_id(&mdb).unwrap();
    assert!(saved.engine.contains(&id), "the new database is remembered");
    assert_eq!(files_in(mdb.parent().unwrap()), ["m.db"]);
    let mdb_bytes = fs::read(&mdb).unwrap();

    // The database that SLKTR wrote before is recognized.
    let again = plan_ok(exchange(), &d, &opts);
    assert!(again.left_out.is_empty(), "{:?}", again.left_out);

    // Sidecars beside m.db mean that it is in use.
    for suffix in ["-wal", "-journal", "-shm"] {
        let side = root.join(format!("Engine Library/Database2/m.db{suffix}"));
        fs::write(&side, b"busy").unwrap();
        let plan = plan_ok(exchange(), &d, &opts);
        assert!(
            plan.left_out.contains(&(UsbList::EngineDj, LeftOut::InUse)),
            "{suffix}: {:?}",
            plan.left_out
        );
        assert!(!plan.lists.contains(&UsbList::EngineDj));
        let report = run_ok(&plan, &backups);
        assert_eq!(report.stopped, None);
        assert_eq!(
            fs::read(&mdb).unwrap(),
            mdb_bytes,
            "a database in use is not changed"
        );
        assert_eq!(files_in(mdb.parent().unwrap()).len(), 2);
        fs::remove_file(&side).unwrap();
    }

    // A database that is not in the manifest belongs to another library.
    let mut cleared = manifest_of(&root);
    cleared.engine.clear();
    fs::write(at(&root, "SLKTR/slktr-usb.json"), cleared.bytes()).unwrap();
    let plan = plan_ok(exchange(), &d, &opts);
    assert!(
        plan.left_out
            .contains(&(UsbList::EngineDj, LeftOut::OtherLibrary))
    );
    assert_eq!(fs::read(&mdb).unwrap(), mdb_bytes);

    // A folder SLKTR did not make is another library too.
    let foreign_root = temp.join("foreign");
    fs::create_dir_all(foreign_root.join("Engine Library/Database2")).unwrap();
    let plan = plan_ok(exchange(), &drive(&foreign_root, "exFAT"), &opts);
    assert!(
        plan.left_out
            .contains(&(UsbList::EngineDj, LeftOut::OtherLibrary))
    );

    // An unreadable database cannot be identified and is left alone.
    let bad_root = temp.join("bad");
    put(
        &bad_root,
        "Engine Library/Database2/m.db",
        b"not a database",
    );
    let plan = plan_ok(exchange(), &drive(&bad_root, "exFAT"), &opts);
    assert!(
        plan.left_out
            .contains(&(UsbList::EngineDj, LeftOut::Unreadable))
    );
    assert!(!plan.lists.contains(&UsbList::EngineDj));
    let report = run_ok(&plan, &backups);
    assert_eq!(report.stopped, None);
    assert_eq!(
        fs::read(at(&bad_root, "Engine Library/Database2/m.db")).unwrap(),
        b"not a database"
    );
    assert_eq!(
        files_in(&bad_root.join("Engine Library/Database2")),
        ["m.db"]
    );
}

#[test]
fn serato_that_slktr_did_not_make_is_left_out_and_pioneer_is_never_touched() {
    let temp = TempDir::new();
    let song = temp.write("music/Artist/Song.mp3", b"song bytes");
    let exchange = || {
        library(
            vec![track(&song, "Artist", "Song")],
            vec![list("Set", &[0])],
        )
    };
    let opts = options_with(&[UsbList::Serato, UsbList::Rekordbox]);
    let root = temp.join("drive");
    let foreign = put(&root, "_Serato_/database V2", b"their database");
    put(&root, "PIONEER/export.pdb", b"their rekordbox usb database");
    put(&root, "PIONEER/other.txt", b"keep me");
    let pioneer_before = contents(&root.join("PIONEER"));
    let d = drive(&root, "exFAT");
    let plan = plan_ok(exchange(), &d, &opts);
    assert!(
        plan.left_out
            .contains(&(UsbList::Serato, LeftOut::OtherLibrary))
    );
    assert!(!plan.lists.contains(&UsbList::Serato));
    assert!(plan.has_pioneer);
    assert!(
        !plan
            .changed_lists
            .iter()
            .any(|path| path.starts_with("_Serato_"))
    );
    let report = run_ok(&plan, &temp.join("backups"));
    assert_eq!(report.stopped, None);
    assert_eq!(fs::read(&foreign).unwrap(), b"their database");
    assert_eq!(files_in(&root.join("_Serato_")), ["database V2"]);
    assert_eq!(contents(&root.join("PIONEER")), pioneer_before);
    // The formats SLKTR may write are still written.
    assert!(at(&root, "SLKTR/rekordbox.xml").is_file());
    assert!(
        files_in(&root.join("SLKTR/Playlists"))
            .iter()
            .any(|name| name.ends_with(".m3u8"))
    );

    // A `_Serato_` folder that SLKTR made in the manifest can be used.
    let ours = temp.join("ours");
    fs::create_dir_all(ours.join("_Serato_/Subcrates")).unwrap();
    put(
        &ours,
        "SLKTR/slktr-usb.json",
        br#"{"version":1,"serato":true}"#,
    );
    let plan = plan_ok(exchange(), &drive(&ours, "exFAT"), &opts);
    assert!(plan.left_out.is_empty(), "{:?}", plan.left_out);
}

// ── g. Drive identity, removal and the system drive ──────────────────────────────────────────

#[test]
fn plan_refuses_a_drive_without_an_identity() {
    let temp = TempDir::new();
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let error = plan_with(
        library(Vec::new(), Vec::new()),
        &[],
        &d,
        &UsbOptions::default(),
        &mut |_| {},
        &|| false,
        &|_| None,
    )
    .err()
    .expect("the plan should fail");
    match error {
        UsbStop::Failed(text) => assert!(text.contains("which one it is"), "{text}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        drive_identity(&root),
        None,
        "a plain folder has no drive identity"
    );
}

#[test]
fn a_run_stops_when_another_drive_takes_the_place() {
    let temp = TempDir::new();
    let one = temp.write("music/Artist/One.mp3", b"one bytes");
    let two = temp.write("music/Artist/Two.mp3", b"two bytes");
    let exchange = || {
        library(
            vec![track(&one, "Artist", "One"), track(&two, "Artist", "Two")],
            vec![list("Set", &[0, 1])],
        )
    };
    let backups = temp.join("backups");

    // Another drive answers before anything is written.
    let start_root = temp.join("start");
    fs::create_dir_all(&start_root).unwrap();
    let plan = plan_with(
        exchange(),
        &[],
        &drive(&start_root, "exFAT"),
        &UsbOptions::default(),
        &mut |_| {},
        &|| false,
        &|_| Some("drive-A".into()),
    )
    .unwrap();
    assert_eq!(plan.id(), "drive-A");
    let report = run_with(&plan, &backups, &mut |_| {}, &|| false, &|_| {
        Some("drive-B".into())
    });
    assert_eq!(report.stopped, Some(UsbStop::OtherDrive));
    assert!(files_in(&start_root).is_empty(), "nothing was written");

    // The drive is swapped in the middle of the copy.
    let root = temp.join("swap");
    fs::create_dir_all(&root).unwrap();
    let away = temp.join("away");
    let plan = plan_with(
        exchange(),
        &[],
        &drive(&root, "exFAT"),
        &UsbOptions::default(),
        &mut |_| {},
        &|| false,
        &|_| Some("drive-A".into()),
    )
    .unwrap();
    let swapped = Cell::new(false);
    let identity = |_: &Path| {
        if swapped.get() {
            Some("drive-B".into())
        } else {
            Some("drive-A".into())
        }
    };
    let mut progress = |at: UsbProgress| {
        if at.step == UsbStep::Music && at.done == 1 && at.bytes < at.all_bytes && !swapped.get() {
            swapped.set(true);
            fs::rename(&root, &away).unwrap();
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("other-drive.txt"), b"another drive").unwrap();
        }
    };
    let report = run_with(&plan, &backups, &mut progress, &|| false, &identity);
    assert_eq!(report.stopped, Some(UsbStop::OtherDrive));
    assert_eq!(report.copied, 1);
    assert_eq!(files_in(&root), ["other-drive.txt"]);
    assert_eq!(
        fs::read(root.join("other-drive.txt")).unwrap(),
        b"another drive"
    );
    assert!(at(&away, "SLKTR/Music/Artist/One.mp3").is_file());
    assert!(!at(&away, "SLKTR/Music/Artist/Two.mp3").exists());
}

#[test]
fn a_run_stops_with_removed_when_the_drive_goes_away() {
    let temp = TempDir::new();
    let one = temp.write("music/Artist/One.mp3", b"one bytes");
    let two = temp.write("music/Artist/Two.mp3", b"two bytes");
    let exchange = || {
        library(
            vec![track(&one, "Artist", "One"), track(&two, "Artist", "Two")],
            vec![list("Set", &[0, 1])],
        )
    };
    let backups = temp.join("backups");
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let plan = plan_ok(exchange(), &drive(&root, "exFAT"), &UsbOptions::default());
    let gone = Cell::new(false);
    let root_for = root.clone();
    let mut progress = |at: UsbProgress| {
        if at.step == UsbStep::Music && at.done == 1 && at.bytes < at.all_bytes && !gone.get() {
            gone.set(true);
            fs::remove_dir_all(&root_for).unwrap();
        }
    };
    let identity = |_: &Path| {
        if gone.get() {
            None
        } else {
            Some(ID.to_owned())
        }
    };
    let report = run_with(&plan, &backups, &mut progress, &|| false, &identity);
    assert_eq!(report.stopped, Some(UsbStop::Removed));
    assert_eq!(report.copied, 1);
    assert!(!root.exists());

    // The folder was removed before the run: an unknown drive is Removed.
    let root2 = temp.join("drive2");
    fs::create_dir_all(&root2).unwrap();
    let plan2 = plan_ok(exchange(), &drive(&root2, "exFAT"), &UsbOptions::default());
    fs::remove_dir_all(&root2).unwrap();
    let report2 = run_with(&plan2, &backups, &mut |_| {}, &|| false, &|_| None);
    assert_eq!(report2.stopped, Some(UsbStop::Removed));

    // And a missing folder is Removed at the plan too.
    let error = plan_with(
        library(Vec::new(), Vec::new()),
        &[],
        &drive(&root2, "exFAT"),
        &UsbOptions::default(),
        &mut |_| {},
        &|| false,
        &id,
    )
    .err()
    .expect("the plan should fail");
    assert_eq!(error, UsbStop::Removed);
}

#[test]
fn the_system_drive_is_refused_and_listing_takes_only_removable_or_usb_drives() {
    // Pure checks on made-up paths.
    assert!(drives::is_system_drive(
        Path::new("C:\\"),
        Path::new("C:\\Windows")
    ));
    assert!(drives::is_system_drive(
        Path::new("c:/"),
        Path::new("C:\\Windows")
    ));
    assert!(drives::is_system_drive(
        Path::new("C:"),
        Path::new("C:\\Windows")
    ));
    assert!(!drives::is_system_drive(
        Path::new("D:\\"),
        Path::new("C:\\Windows")
    ));
    assert!(!drives::is_system_drive(
        Path::new("C:\\Users\\me\\fake"),
        Path::new("C:\\Windows")
    ));
    assert!(drives::is_system_drive(Path::new("/"), Path::new("/")));
    assert!(!drives::is_system_drive(
        Path::new("/media/usb"),
        Path::new("/")
    ));

    // The engine refuses "/" even when a caller passes a drive root directly.
    let temp = TempDir::new();
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let error = plan_with(
        library(Vec::new(), Vec::new()),
        &[],
        &drive(Path::new("/"), "exFAT"),
        &UsbOptions::default(),
        &mut |_| {},
        &|| false,
        &id,
    )
    .err()
    .expect("the plan should fail");
    match error {
        UsbStop::Failed(text) => assert!(text.contains("operating system"), "{text}"),
        other => panic!("{other:?}"),
    }
    let mut plan = plan_ok(
        library(Vec::new(), Vec::new()),
        &drive(&root, "exFAT"),
        &UsbOptions::default(),
    );
    plan.drive.root = PathBuf::from("/");
    let report = run_ok(&plan, &temp.join("backups"));
    match report.stopped {
        Some(UsbStop::Failed(text)) => assert!(text.contains("operating system"), "{text}"),
        other => panic!("{other:?}"),
    }

    // Only the environment is read, then the pure check.
    if let Some(system) = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("SystemDrive"))
        .map(PathBuf::from)
    {
        let text = system.to_string_lossy().into_owned();
        let first = text.bytes().next();
        if let Some(letter) = first.filter(|byte| byte.is_ascii_alphabetic()) {
            let letter = char::from(letter).to_ascii_uppercase();
            assert!(drives::is_system_drive(
                Path::new(&format!("{letter}:\\")),
                &system
            ));
            let other = if letter == 'Z' { 'Y' } else { 'Z' };
            assert!(!drives::is_system_drive(
                Path::new(&format!("{other}:\\")),
                &system
            ));
        } else {
            assert!(drives::is_system_drive(Path::new("/"), &system));
        }
    }

    // Windows: removable stays, fixed only with USB confirmation, OS and home drives never.
    let answer = [
        "2|0|E:\\|exFAT|100|200|STICK",
        "3|1|F:\\|NTFS|100|200|USB SSD",
        "3|0|D:\\|NTFS|100|200|INTERNAL DATA",
        "3||I:\\|NTFS|100|200|UNKNOWN BUS",
        "3|1|C:\\|NTFS|100|200|USB ON SYSTEM",
        "2|1|G:\\|FAT32|100|200|HOME STICK",
        "2|0|H:\\|FAT32|100|200|My|Stick",
        "end",
    ]
    .join("\n");
    let found = drives::windows(&answer).unwrap();
    let kept = drives::windows_keep(found, "C:\\Windows", "G:\\Users\\Desik");
    let roots: Vec<String> = kept
        .iter()
        .map(|drive| drive.root.to_string_lossy().into_owned())
        .collect();
    assert_eq!(roots, ["E:\\", "F:\\", "H:\\"]);
    assert!(kept[0].removable);
    assert!(!kept[1].removable);
    assert_eq!(kept[2].label, "My|Stick");
    assert!(drives::windows("2|0|E:\\|exFAT|1|2|NO END").is_none());

    // macOS: USB or external fixed disks count, internal ones and the OS volume do not.
    let plist = |mount: &str, bus: &str, internal: bool, removable: bool, uuid: &str| {
        format!(
            "<key>MountPoint</key><string>{mount}</string>\
             <key>VolumeName</key><string>Vol</string>\
             <key>FilesystemType</key><string>exfat</string>\
             <key>FreeSpace</key><integer>1000</integer>\
             <key>TotalSize</key><integer>2000</integer>\
             <key>BusProtocol</key><string>{bus}</string>\
             <key>Internal</key><{internal}/>\
             <key>RemovableMedia</key><{removable}/>\
             <key>RemovableMediaOrExternalDevice</key><{removable}/>\
             <key>VolumeUUID</key><string>{uuid}</string>"
        )
    };
    let mac = |mount: &str, bus: &str, internal: bool, removable: bool, uuid: &str| {
        let text = plist(mount, bus, internal, removable, uuid);
        drives::mac(PathBuf::from(mount), &text).unwrap()
    };
    let found = vec![
        mac("/Volumes/USBSSD", "USB", true, false, "u1"),
        mac("/Volumes/EXT", "SATA", false, false, "u2"),
        mac("/Volumes/SD", "SATA", true, true, "u3"),
        mac("/Volumes/INT", "PCI-Express", true, false, "u4"),
        mac("/Volumes/OS", "USB", false, true, "os"),
        mac("/Volumes/HOME", "SATA", true, true, "u5"),
    ];
    let kept = drives::mac_keep(found, "os", Path::new("/Volumes/HOME/Users/me"));
    let roots: Vec<String> = kept
        .iter()
        .map(|drive| drive.root.to_string_lossy().into_owned())
        .collect();
    assert_eq!(roots, ["/Volumes/USBSSD", "/Volumes/EXT", "/Volumes/SD"]);
    assert!(!kept[0].removable);
    assert!(kept[2].removable);
    assert!(
        drives::mac(
            PathBuf::from("/Volumes/Other"),
            &plist("/Volumes/Elsewhere", "USB", true, false, "x")
        )
        .is_none()
    );
    assert_eq!(
        drives::mac_volume_id("<key>VolumeUUID</key>\n<string>abc-123</string>"),
        Some("abc-123".into())
    );

    // Linux: removable or on USB, never the root device, home, or unknown hardware.
    let mounts = "\
/dev/sda1 / ext4 rw 0 0
/dev/sdb1 /mnt/internal ext4 rw 0 0
/dev/sdc1 /mnt/usbssd exfat rw 0 0
/dev/sdd1 /media/user/stick vfat rw 0 0
/dev/sda1 /mnt/rootbind ext4 rw 0 0
/dev/sde1 /mnt/unknown ext4 rw 0 0
/dev/sdf1 /mnt/removable ext4 rw 0 0
";
    let found = drives::linux_from(mounts, Path::new("/home/user"), |device, _| match device {
        "/dev/sdb1" => Some((100, 200, false, false)),
        "/dev/sdc1" => Some((100, 200, false, true)),
        "/dev/sdd1" => Some((100, 200, true, false)),
        "/dev/sda1" => Some((100, 200, false, true)),
        "/dev/sde1" => None,
        "/dev/sdf1" => Some((100, 200, true, true)),
        _ => None,
    });
    let found: Vec<(String, String, bool)> = found
        .iter()
        .map(|drive| {
            (
                drive.root.to_string_lossy().into_owned(),
                drive.format.clone(),
                drive.removable,
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("/mnt/usbssd".to_owned(), "exFAT".to_owned(), false),
            ("/media/user/stick".to_owned(), "FAT32".to_owned(), true),
            ("/mnt/removable".to_owned(), "ext4".to_owned(), true),
        ]
    );
    let without_home =
        drives::linux_from(
            mounts,
            Path::new("/mnt/usbssd/home/me"),
            |device, _| match device {
                "/dev/sdc1" => Some((100, 200, false, true)),
                "/dev/sdd1" => Some((100, 200, true, false)),
                _ => None,
            },
        );
    let roots: Vec<String> = without_home
        .iter()
        .map(|drive| drive.root.to_string_lossy().into_owned())
        .collect();
    assert_eq!(roots, ["/media/user/stick"]);

    // The drive listing only queries the system: it never formats, cleans or ejects.
    let source = include_str!("drives.rs").to_ascii_lowercase();
    for forbidden in [
        "format-volume",
        "clear-disk",
        "initialize-disk",
        "remove-partition",
        "set-disk",
        "diskpart.exe",
        "cleanmgr",
        "eject",
        "remove-item",
        "fs::write",
        "fs::remove",
        "openoptions",
    ] {
        assert!(
            !source.contains(forbidden),
            "drives.rs must only ask the system: {forbidden}"
        );
    }
}

// ── h. Player warnings ──────────────────────────────────────────────────────────────────────

#[test]
fn player_notes_name_slow_formats_and_copies_bytes_unchanged() {
    let temp = TempDir::new();
    let flac = temp.write("music/Album/one.flac", b"fLaC made-up bytes\x00\x01");
    let opus = temp.write("music/Album/two.opus", b"Opus made-up bytes");
    let ogg = temp.write(
        "music/Album/three.ogg",
        include_bytes!("../serato_tags/fixtures/tone.ogg").as_slice(),
    );
    let alac = temp.write("music/Album/four.m4a", alac_m4a());
    let wav96 = temp.write("music/Album/five.wav", wav_bytes(96_000, 16));
    let wav32 = temp.write("music/Album/six.wav", wav_bytes(44_100, 32));
    let wav_plain = temp.write("music/Album/seven.wav", wav_bytes(44_100, 16));
    let aiff96 = temp.write("music/Album/eight.aiff", aiff_bytes(96_000, 16));
    let aiff32 = temp.write("music/Album/eightb.aif", aiff_bytes(44_100, 32));
    let aiff_plain = temp.write("music/Album/nine.aiff", aiff_bytes(44_100, 16));
    let mp3 = temp.write("music/Album/ten.mp3", b"ID3 mp3 bytes");
    let aac = temp.write("music/Album/eleven.aac", b"aac bytes");
    let rare = temp.write("music/Album/twelve.xyz", b"rare bytes");

    let note = |path: &Path| players::note(path);
    assert_eq!(
        note(&flac),
        Some(PlayerNote {
            format: Some("FLAC"),
            ..PlayerNote::default()
        })
    );
    assert_eq!(note(&opus).and_then(|note| note.format), Some("Opus"));
    assert_eq!(
        note(&ogg),
        Some(PlayerNote {
            format: Some("Ogg"),
            ..PlayerNote::default()
        })
    );
    assert_eq!(
        note(&alac),
        Some(PlayerNote {
            format: Some("ALAC"),
            ..PlayerNote::default()
        })
    );
    assert_eq!(
        note(&wav96),
        Some(PlayerNote {
            format: None,
            sample_rate: Some(96_000),
            bits: None,
        })
    );
    assert_eq!(
        note(&wav32),
        Some(PlayerNote {
            format: None,
            sample_rate: None,
            bits: Some(32),
        })
    );
    assert_eq!(note(&wav_plain), None);
    assert_eq!(
        note(&aiff96),
        Some(PlayerNote {
            format: None,
            sample_rate: Some(96_000),
            bits: None,
        })
    );
    assert_eq!(
        note(&aiff32),
        Some(PlayerNote {
            format: None,
            sample_rate: None,
            bits: Some(32),
        })
    );
    assert_eq!(note(&aiff_plain), None);
    assert_eq!(note(&mp3), None);
    assert_eq!(note(&aac), None);
    assert_eq!(
        note(&rare),
        Some(PlayerNote {
            format: Some("rare format"),
            ..PlayerNote::default()
        })
    );
    assert_eq!(note(&wav96).unwrap().text(), "96 kHz");
    assert_eq!(note(&wav32).unwrap().text(), "32-bit");

    let sources = [
        &flac,
        &opus,
        &ogg,
        &alac,
        &wav96,
        &wav32,
        &wav_plain,
        &aiff96,
        &aiff32,
        &aiff_plain,
        &mp3,
        &aac,
        &rare,
    ];
    let tracks: Vec<ExchangeTrack> = sources.iter().map(|path| track_path(path)).collect();
    let exchange = library(tracks, Vec::new());
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let plan = plan_ok(exchange, &d, &UsbOptions::default());
    assert_eq!(plan.tracks.len(), sources.len());
    for (planned, source) in plan.tracks.iter().zip(sources) {
        assert_eq!(planned.action, Action::Copy);
        assert_eq!(planned.players, note(source), "{}", source.display());
    }
    let report = run_ok(&plan, &temp.join("backups"));
    assert_eq!((report.copied, report.stopped), (sources.len(), None));
    for (planned, source) in plan.tracks.iter().zip(sources) {
        let copy = root.join(&planned.place);
        assert_eq!(
            fs::read(&copy).unwrap(),
            fs::read(source).unwrap(),
            "{}",
            planned.place
        );
        assert_eq!(
            copy.file_name().unwrap().to_string_lossy(),
            source.file_name().unwrap().to_string_lossy(),
            "the file is not converted"
        );
    }
}

// ── i. Lists ────────────────────────────────────────────────────────────────────────────────

#[test]
fn all_kinds_of_lists_are_written_and_read_back() {
    let temp = TempDir::new();
    let one = temp.write("music/Artist B/One.mp3", b"one audio");
    let two = temp.write("music/Artist C/Two.flac", b"two audio");
    let missing = temp.join("music/Artist C/missing.mp3");
    let exchange = || {
        library(
            vec![
                track(&one, "Artist B", "One"),
                track(&two, "Artist C", "Two"),
                track(&missing, "Artist C", "Missing"),
            ],
            vec![
                list("Warm Up", &[1, 0, 2]),
                ExchangePlaylist::folder("Sets", vec![list("Late", &[0, 2])]),
                list("A/B: C?", &[1]),
            ],
        )
    };
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let opts = options_with(&[UsbList::Rekordbox, UsbList::Serato, UsbList::EngineDj]);
    let plan = plan_ok(exchange(), &d, &opts);
    assert_eq!(
        plan.tracks
            .iter()
            .map(|track| track.action)
            .collect::<Vec<_>>(),
        [Action::Copy, Action::Copy, Action::Skip(Missing::NotFound)]
    );
    assert_eq!(plan.playlists, 3);
    assert_eq!(plan.left_out, []);
    assert_eq!(plan.changed_lists, Vec::<String>::new());
    assert!(plan.lists.contains(&UsbList::Rekordbox));
    assert!(plan.lists.contains(&UsbList::Serato));
    assert!(plan.lists.contains(&UsbList::EngineDj));

    // M3U8 is always there, also when no other kind is asked for.
    let plain = plan_ok(exchange(), &d, &UsbOptions::default());
    assert_eq!(plain.playlists, 3);
    assert!(plain.lists.is_empty());

    let backups = temp.join("backups");
    let report = run_ok(&plan, &backups);
    assert_eq!((report.stopped, report.failed.len()), (None, 0));
    let playlist_files: Vec<String> = files_in(&root.join("SLKTR/Playlists"))
        .into_iter()
        .filter(|name| name.ends_with(".m3u8"))
        .collect();
    assert_eq!(
        playlist_files,
        ["A-B- C-.m3u8", "Sets - Late.m3u8", "Warm Up.m3u8"]
    );
    assert_eq!(
        report.lists,
        3 + 1 + 1 + 4,
        "M3U8, Rekordbox, Engine DJ and four crates"
    );
    assert!(report.copies.is_none());

    // M3U8: header, EXTINF and relative paths that find real files on the drive.
    let warm = at(&root, "SLKTR/Playlists/Warm Up.m3u8");
    let text = fs::read_to_string(&warm).unwrap();
    assert!(text.starts_with("#EXTM3U"));
    assert!(text.contains("#EXTINF:"));
    let entries: Vec<&str> = text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    assert_eq!(
        entries,
        ["../Music/Artist C/Two.flac", "../Music/Artist B/One.mp3"]
    );
    for entry in &entries {
        let found = at(&root, "SLKTR/Playlists").join(entry);
        assert!(found.is_file(), "{entry}");
        assert!(found.starts_with(&root));
    }
    let back = m3u8::read(&warm).unwrap();
    assert_eq!(back.tracks.len(), 2);

    // Rekordbox XML: absolute paths on the drive, only the tracks that are there.
    let xml_path = at(&root, "SLKTR/rekordbox.xml");
    let xml = fs::read_to_string(&xml_path).unwrap();
    assert!(xml.trim_start().starts_with("<?xml"));
    let rb = rekordbox::read(&xml_path).unwrap();
    assert_eq!(rb.tracks.len(), 2);
    for track in &rb.tracks {
        assert!(track.path.is_file(), "{}", track.path.display());
        assert!(track.path.starts_with(&root), "{}", track.path.display());
    }

    // Serato crates: non-empty files with sanitized names, readable again.
    let crates: Vec<String> = files_in(&root.join("_Serato_/Subcrates"));
    assert_eq!(
        crates,
        [
            "A-B- C-.crate",
            "Sets%%Late.crate",
            "Sets.crate",
            "Warm Up.crate"
        ]
    );
    for name in &crates {
        let bytes = fs::read(at(&root, &format!("_Serato_/Subcrates/{name}"))).unwrap();
        assert!(!bytes.is_empty(), "{name}");
    }
    let warm_crate = serato::read_crate(&at(&root, "_Serato_/Subcrates/Warm Up.crate")).unwrap();
    assert_eq!(warm_crate.tracks.len(), 2);
    let late_crate = serato::read_crate(&at(&root, "_Serato_/Subcrates/Sets%%Late.crate")).unwrap();
    assert_eq!(late_crate.tracks.len(), 1);

    // Engine DJ: read back through the Phase 6 reader in the written order.
    let mdb = at(&root, "Engine Library/Database2/m.db");
    assert_eq!(files_in(&root.join("Engine Library/Database2")), ["m.db"]);
    let engine = engine_dj::read(&mdb, &|| false).unwrap();
    assert!(engine.complete, "{:?}", engine.warnings);
    assert_eq!(engine.tracks.len(), 2);
    let title = |index: usize| engine.tracks[index].title.clone().unwrap_or_default();
    let lists: Vec<(usize, String, bool, Vec<String>)> = engine
        .walk_playlists()
        .into_iter()
        .map(|(depth, playlist)| {
            let tracks = playlist.tracks.iter().map(|&at| title(at)).collect();
            (depth, playlist.name.clone(), playlist.is_folder, tracks)
        })
        .collect();
    assert_eq!(
        lists,
        [
            (
                0,
                "Warm Up".to_owned(),
                false,
                vec!["Two".to_owned(), "One".to_owned()]
            ),
            (0, "Sets".to_owned(), true, Vec::new()),
            (1, "Late".to_owned(), false, vec!["One".to_owned()]),
            (0, "A/B: C?".to_owned(), false, vec!["Two".to_owned()]),
        ]
    );

    // The desktop Engine DJ database is never opened or changed.
    let desktop = TempDir::new();
    let sentinel = desktop.write("Engine Library/Database2/m.db", b"desktop engine library");
    let desktop_before = contents(desktop.path());
    let second_root = temp.join("drive2");
    fs::create_dir_all(&second_root).unwrap();
    let second = run_ok(
        &plan_ok(exchange(), &drive(&second_root, "exFAT"), &opts),
        &backups,
    );
    assert_eq!(second.stopped, None);
    assert_eq!(contents(desktop.path()), desktop_before);
    assert_eq!(files_in(sentinel.parent().unwrap()), ["m.db"]);
}

#[test]
fn changed_lists_are_copied_to_backups_before_they_are_replaced() {
    let temp = TempDir::new();
    let one = temp.write("music/Artist/One.mp3", b"one bytes");
    let two = temp.write("music/Artist/Two.mp3", b"two bytes");
    let exchange = || {
        library(
            vec![track(&one, "Artist", "One"), track(&two, "Artist", "Two")],
            vec![list("Set", &[0, 1])],
        )
    };
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let backups = temp.join("backups");
    let opts = options_with(&[UsbList::Serato]);
    let first = run_ok(&plan_ok(exchange(), &d, &opts), &backups);
    assert_eq!(first.stopped, None);
    let list_path = "SLKTR/Playlists/Set.m3u8";
    let crate_path = "_Serato_/Subcrates/Set.crate";
    assert_eq!(files_in(&root.join("_Serato_/Subcrates")), ["Set.crate"]);
    assert!(at(&root, list_path).is_file());
    fs::write(at(&root, list_path), b"list from another program").unwrap();
    fs::write(at(&root, crate_path), b"crate from another program").unwrap();

    let plan = plan_ok(exchange(), &d, &opts);
    assert!(
        plan.changed_lists.contains(&list_path.to_owned()),
        "{:?}",
        plan.changed_lists
    );
    assert!(
        plan.changed_lists.contains(&crate_path.to_owned()),
        "{:?}",
        plan.changed_lists
    );

    // Without agreement, the other program's files stay.
    let kept = run_ok(&plan, &backups);
    assert_eq!(kept.stopped, None);
    assert_eq!(
        fs::read(at(&root, list_path)).unwrap(),
        b"list from another program"
    );
    assert_eq!(
        fs::read(at(&root, crate_path)).unwrap(),
        b"crate from another program"
    );
    assert!(kept.copies.is_none());
    let mut kept_lists = kept.kept_lists.clone();
    kept_lists.sort();
    assert_eq!(kept_lists, [list_path, crate_path]);

    // With agreement, old copies are saved first and the lists are replaced.
    let replace = UsbOptions {
        replace_lists: true,
        ..opts.clone()
    };
    let plan = plan_ok(exchange(), &d, &replace);
    assert!(plan.changed_lists.contains(&list_path.to_owned()));
    assert!(plan.changed_lists.contains(&crate_path.to_owned()));
    let report = run_ok(&plan, &backups);
    assert_eq!((report.stopped, report.lists), (None, 2));
    assert!(report.kept_lists.is_empty(), "{:?}", report.kept_lists);
    let copies = report.copies.expect("old lists are copied to the computer");
    let saved: BTreeMap<String, Vec<u8>> = files_in(&copies)
        .into_iter()
        .map(|name| {
            let bytes = fs::read(at(&copies, &name)).unwrap();
            (name.rsplit('/').next().unwrap().to_owned(), bytes)
        })
        .collect();
    assert_eq!(
        saved.get("Set.m3u8").map(Vec::as_slice),
        Some(&b"list from another program"[..])
    );
    assert_eq!(
        saved.get("Set.crate").map(Vec::as_slice),
        Some(&b"crate from another program"[..])
    );
    assert!(
        fs::read_to_string(at(&root, list_path))
            .unwrap()
            .starts_with("#EXTM3U")
    );
    assert_ne!(
        fs::read(at(&root, crate_path)).unwrap(),
        b"crate from another program"
    );
    let plan = plan_ok(exchange(), &d, &replace);
    assert!(plan.changed_lists.is_empty(), "{:?}", plan.changed_lists);
    let again = run_ok(&plan, &backups);
    assert_eq!((again.lists, again.copies.is_some()), (2, false));
}

// ── j. Manifest ─────────────────────────────────────────────────────────────────────────────

#[test]
fn damaged_newer_and_hostile_manifests_are_handled_safely() {
    let temp = TempDir::new();
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let source = temp.write("music/Artist/Song.mp3", b"song bytes");
    let exchange = || {
        library(
            vec![track(&source, "Artist", "Song")],
            vec![list("Set", &[0])],
        )
    };
    let d = drive(&root, "exFAT");
    let backups = temp.join("backups");

    // Malformed JSON counts as no manifest; old music is still found by its contents.
    put(&root, "SLKTR/Music/Artist/Song.mp3", b"song bytes");
    put(&root, "SLKTR/slktr-usb.json", b"{not json");
    assert!(matches!(
        manifest::Manifest::read(&root).unwrap(),
        manifest::Read::Damaged
    ));
    let plan = plan_ok(exchange(), &d, &UsbOptions::default());
    assert_eq!(plan.tracks[0].action, Action::Unchanged);
    assert_eq!(plan.earlier, 0);
    let report = run_ok(&plan, &backups);
    assert_eq!(
        (report.copied, report.unchanged, report.stopped),
        (0, 1, None)
    );
    assert!(matches!(
        manifest::Manifest::read(&root).unwrap(),
        manifest::Read::Good(_)
    ));

    // A newer version asks for an update and writes nothing.
    put(&root, "SLKTR/slktr-usb.json", br#"{"version":2}"#);
    let before = files_in(&root);
    let error = plan_with(
        exchange(),
        &[],
        &d,
        &UsbOptions::default(),
        &mut |_| {},
        &|| false,
        &id,
    )
    .err()
    .expect("the plan should fail");
    match error {
        UsbStop::Failed(text) => {
            assert!(
                text.contains("newer SLKTR") && text.contains("Update SLKTR"),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(files_in(&root), before, "a plan writes nothing");
    fs::remove_file(at(&root, "SLKTR/slktr-usb.json")).unwrap();

    // Hostile paths do not survive the read.
    let outside = put(temp.path(), "outside.mp3", b"song bytes");
    let absolute = outside.to_string_lossy().replace('\\', "/");
    let mut hostile = manifest::Manifest::default();
    let bad_music = [
        "../outside.mp3".to_owned(),
        "SLKTR/Music/../x.mp3".to_owned(),
        absolute.clone(),
        "/tmp/outside.mp3".to_owned(),
        "C:/Windows/win.ini".to_owned(),
        "SLKTR/Other/x.mp3".to_owned(),
        "SLKTR/Music/Artist/x.mp3.".to_owned(),
        "SLKTR/Music/CON/x.mp3".to_owned(),
        "SLKTR/Music/Artist/a:b.mp3".to_owned(),
        "SLKTR/Music/Artist/a\\b.mp3".to_owned(),
        "SLKTR/Music/Artist/x.mp3 ".to_owned(),
        "SLKTR/Music/./x.mp3".to_owned(),
        "SLKTR/Music//x.mp3".to_owned(),
        "SLKTR/Music/Artist/..".to_owned(),
        "slktr/music/Artist/x.mp3".to_owned(),
    ];
    for path in &bad_music {
        hostile.music.push(manifest::Music {
            key: format!("bad-{path}"),
            path: path.clone(),
            size: 1,
            time: 1,
            copy_time: 1,
        });
    }
    hostile.music.push(manifest::Music {
        key: "good".into(),
        path: "SLKTR/Music/Artist/good.mp3".into(),
        size: 1,
        time: 1,
        copy_time: 1,
    });
    let bad_lists = [
        "../outside.m3u8",
        "SLKTR/Playlists/../outside.m3u8",
        "SLKTR/Playlists/sub/x.m3u8",
        "/etc/x.m3u8",
        "SLKTR/Other/x.m3u8",
        "_Serato_/Subcrates/../x.crate",
        "_Serato_/Subcrates/sub/x.crate",
        "_Serato_/Other/x.crate",
        "_Serato_/Subcrates/x.txt",
        "Engine Library/Database2/m.db",
        "SLKTR/Playlists/CON.m3u8",
        "SLKTR/Playlists/x.m3u8.",
    ];
    for path in bad_lists {
        hostile.lists.push(manifest::List {
            path: path.into(),
            made: vec![(1, 2)],
        });
    }
    for path in [
        "SLKTR/Playlists/Set.m3u8",
        "_Serato_/Subcrates/Set.crate",
        "SLKTR/rekordbox.xml",
        "Engine Library/Database2/m.db",
    ] {
        hostile.lists.push(manifest::List {
            path: path.into(),
            made: vec![(3, 4)],
        });
    }
    fs::write(at(&root, "SLKTR/slktr-usb.json"), hostile.bytes()).unwrap();
    let read = match manifest::Manifest::read(&root).unwrap() {
        manifest::Read::Good(manifest) => manifest,
        _ => panic!("hostile entries should leave a good manifest"),
    };
    assert_eq!(
        read.music
            .iter()
            .map(|music| music.path.as_str())
            .collect::<Vec<_>>(),
        ["SLKTR/Music/Artist/good.mp3"]
    );
    assert_eq!(read.lists.len(), 4);
    assert!(read.lists.iter().all(|list| manifest::is_list(&list.path)));

    // A hostile entry for a real track does not send the copy outside SLKTR folders.
    let outside_meta = fs::metadata(&outside).unwrap();
    let mut aimed = manifest::Manifest::default();
    aimed.music.push(manifest::Music {
        key: manifest::key(&source),
        path: "../outside.mp3".into(),
        size: outside_meta.len(),
        time: time_of(&outside_meta),
        copy_time: time_of(&outside_meta),
    });
    let fresh = temp.join("fresh");
    put(&fresh, "SLKTR/slktr-usb.json", aimed.bytes());
    let fresh_drive = drive(&fresh, "exFAT");
    let plan = plan_ok(exchange(), &fresh_drive, &UsbOptions::default());
    assert_eq!(plan.tracks[0].action, Action::Copy);
    assert_eq!(plan.tracks[0].place, "SLKTR/Music/Artist/Song.mp3");
    assert_eq!(plan.earlier, 0);
    let report = run_ok(&plan, &backups);
    assert_eq!(report.stopped, None);
    assert_eq!(fs::read(&outside).unwrap(), b"song bytes");
    assert!(!outside.parent().unwrap().join("SLKTR").exists());
    assert!(at(&fresh, "SLKTR/Music/Artist/Song.mp3").is_file());
}

#[test]
fn manifest_drops_duplicates_and_too_many_entries() {
    let temp = TempDir::new();
    let root = temp.join("drive");
    fs::create_dir_all(root.join("SLKTR")).unwrap();

    let mut music = String::new();
    for at in 0..(manifest::MAX_MUSIC + 5) {
        if at > 0 {
            music.push(',');
        }
        music.push_str(&format!(
            r#"{{"key":"k{at}","path":"SLKTR/Music/A/x{at}.mp3","size":0,"time":0,"copy_time":0}}"#
        ));
    }
    let mut lists = String::new();
    for at in 0..(manifest::MAX_LISTS + 5) {
        if at > 0 {
            lists.push(',');
        }
        lists.push_str(&format!(
            r#"{{"path":"SLKTR/Playlists/l{at}.m3u8","made":[[0,0]]}}"#
        ));
    }
    let json = format!(
        r#"{{"version":1,"music":[{music}],"lists":[{lists}],"engine":["a","a","b"],"crates":[]}}"#
    );
    fs::write(at(&root, "SLKTR/slktr-usb.json"), json).unwrap();
    let read = match manifest::Manifest::read(&root).unwrap() {
        manifest::Read::Good(manifest) => manifest,
        _ => panic!("expected a good manifest"),
    };
    assert_eq!(read.music.len(), manifest::MAX_MUSIC);
    assert_eq!(read.lists.len(), manifest::MAX_LISTS);
    assert_eq!(read.engine, ["a", "b"]);

    // Duplicates count once: the last entry of a key wins, the first of a list path.
    let json = r#"{
        "version": 1,
        "music": [
            {"key":"same","path":"SLKTR/Music/A/first.mp3","size":0,"time":0,"copy_time":0},
            {"key":"same","path":"SLKTR/Music/A/last.mp3","size":0,"time":0,"copy_time":0}
        ],
        "lists": [
            {"path":"SLKTR/Playlists/first.m3u8","made":[[0,0]]},
            {"path":"SLKTR/Playlists/FIRST.M3U8","made":[[1,1]]}
        ],
        "engine": ["a", "a", "b"],
        "crates": ["a", "a", "b"]
    }"#;
    fs::write(at(&root, "SLKTR/slktr-usb.json"), json).unwrap();
    let read = match manifest::Manifest::read(&root).unwrap() {
        manifest::Read::Good(manifest) => manifest,
        _ => panic!("expected a good manifest"),
    };
    assert_eq!(read.music.len(), 1);
    assert_eq!(read.music[0].path, "SLKTR/Music/A/last.mp3");
    assert_eq!(read.lists.len(), 1);
    assert_eq!(read.lists[0].path, "SLKTR/Playlists/first.m3u8");
    assert_eq!(read.engine, ["a", "b"]);
}

#[test]
fn links_on_the_drive_are_never_followed() {
    let temp = TempDir::new();
    let source = temp.write("music/Artist/Song.mp3", b"song bytes");
    let backups = temp.join("backups");
    let exchange = || {
        library(
            vec![track(&source, "Artist", "Song")],
            vec![list("Set", &[0])],
        )
    };

    // A junction for the whole SLKTR folder.
    let outside = temp.join("outside");
    let copy = put(&outside, "Music/Artist/Song.mp3", b"song bytes");
    let meta = fs::metadata(&copy).unwrap();
    let mut fake = manifest::Manifest::default();
    fake.music.push(manifest::Music {
        key: manifest::key(&source),
        path: "SLKTR/Music/Artist/Song.mp3".into(),
        size: meta.len(),
        time: time_of(&meta),
        copy_time: time_of(&meta),
    });
    fs::write(outside.join("slktr-usb.json"), fake.bytes()).unwrap();
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    link(&outside, &root.join("SLKTR"));
    assert!(matches!(
        manifest::Manifest::read(&root).unwrap(),
        manifest::Read::Damaged | manifest::Read::None
    ));
    let before = contents(&outside);
    let plan = plan_ok(exchange(), &drive(&root, "exFAT"), &UsbOptions::default());
    assert_eq!(plan.tracks[0].action, Action::Copy);
    assert_eq!(plan.earlier, 0);
    let report = run_ok(&plan, &backups);
    match report.stopped {
        Some(UsbStop::Failed(text)) => assert!(text.contains("not a folder"), "{text}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(report.copied, 0);
    assert_eq!(contents(&outside), before);

    // A junction for one artist folder.
    let root2 = temp.join("drive2");
    fs::create_dir_all(root2.join("SLKTR/Music")).unwrap();
    let outside2 = temp.join("outside2");
    let borrowed = put(&outside2, "Song.mp3", b"song bytes");
    link(&outside2, &root2.join("SLKTR/Music/Artist"));
    let before2 = contents(&outside2);
    let plan = plan_ok(exchange(), &drive(&root2, "exFAT"), &UsbOptions::default());
    assert_eq!(plan.tracks[0].action, Action::Copy);
    let report = run_ok(&plan, &backups);
    assert_eq!(report.stopped, None);
    assert_eq!(report.copied, 0);
    assert_eq!(report.failed.len(), 1);
    assert!(
        report.failed[0].1.contains("not a folder"),
        "{:?}",
        report.failed
    );
    assert_eq!(contents(&outside2), before2);
    assert_eq!(fs::read(&borrowed).unwrap(), b"song bytes");
}

// ── Review regressions ────────────────────────────────────────────────────────────────────

#[test]
fn a_copy_changed_after_the_check_is_kept_when_an_update_runs() {
    let temp = TempDir::new();
    let source = temp.write("music/A/a.mp3", b"alpha v1");
    let exchange = || library(vec![track(&source, "A", "Alpha")], vec![list("Set", &[0])]);
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let backups = temp.join("backups");
    assert_eq!(
        run_ok(&plan_ok(exchange(), &d, &UsbOptions::default()), &backups).copied,
        1
    );
    let copy = at(&root, "SLKTR/Music/A/a.mp3");

    // The source changes, so the check says Update. Then another program changes the copy.
    fs::write(&source, b"alpha v2 is longer").unwrap();
    let plan = plan_ok(exchange(), &d, &UsbOptions::default());
    assert_eq!(plan.tracks[0].action, Action::Update);
    fs::write(&copy, b"changed by another program after the check").unwrap();
    let report = run_ok(&plan, &backups);
    assert_eq!(report.stopped, None);
    assert_eq!((report.copied, report.kept, report.unchanged), (0, 1, 0));
    assert_eq!(
        fs::read(&copy).unwrap(),
        b"changed by another program after the check"
    );
    // The manifest still has SLKTR's old copy, so the next check sees the change.
    let next = plan_ok(exchange(), &d, &UsbOptions::default());
    assert_eq!(next.tracks[0].action, Action::Changed);
}

#[test]
fn an_unchanged_copy_changed_after_the_check_is_not_recorded_as_ours() {
    let temp = TempDir::new();
    let source = temp.write("music/A/a.mp3", b"alpha v1");
    let exchange = || library(vec![track(&source, "A", "Alpha")], vec![list("Set", &[0])]);
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let backups = temp.join("backups");
    assert_eq!(
        run_ok(&plan_ok(exchange(), &d, &UsbOptions::default()), &backups).copied,
        1
    );
    let copy = at(&root, "SLKTR/Music/A/a.mp3");
    let before = manifest_of(&root).music[0].clone();
    let plan = plan_ok(exchange(), &d, &UsbOptions::default());
    assert_eq!(plan.tracks[0].action, Action::Unchanged);
    // Same size, new bytes and a new time: another program edited the copy after the check.
    fs::write(&copy, b"ALPHA V1").unwrap();
    let future = SystemTime::now() + Duration::from_secs(600);
    fs::File::options()
        .write(true)
        .open(&copy)
        .unwrap()
        .set_modified(future)
        .unwrap();
    let report = run_ok(&plan, &backups);
    assert_eq!(report.stopped, None);
    assert_eq!((report.copied, report.kept, report.unchanged), (0, 1, 0));
    let after = manifest_of(&root).music[0].clone();
    assert_eq!(
        (after.size, after.copy_time),
        (before.size, before.copy_time)
    );
    let next = plan_ok(exchange(), &d, &UsbOptions::default());
    assert_eq!(next.tracks[0].action, Action::Changed);
}

#[test]
fn a_stopped_run_leaves_a_newer_manifest_alone() {
    let temp = TempDir::new();
    let source = temp.write("music/A/a.mp3", b"alpha");
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let backups = temp.join("backups");
    let plan = plan_ok(
        library(vec![track(&source, "A", "Alpha")], vec![]),
        &d,
        &UsbOptions::default(),
    );
    let newer = br#"{"version":2,"music":[],"lists":[]}"#;
    put(&root, "SLKTR/slktr-usb.json", newer);
    let report = run_ok(&plan, &backups);
    match &report.stopped {
        Some(UsbStop::Failed(text)) => assert!(text.contains("newer SLKTR"), "{text}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(report.copied, 0);
    assert_eq!(
        fs::read(at(&root, "SLKTR/slktr-usb.json")).unwrap(),
        newer.as_slice()
    );
}

#[test]
fn the_marker_file_is_never_written_through_a_link_or_folder() {
    let temp = TempDir::new();
    let source = temp.write("music/A/a.mp3", b"alpha");
    let backups = temp.join("backups");
    let make = || library(vec![track(&source, "A", "Alpha")], vec![]);

    // A folder where the run marker goes: the run stops before it writes anything.
    let root = temp.join("drive");
    fs::create_dir_all(at(&root, "SLKTR/.partial/run.txt")).unwrap();
    let plan = plan_ok(make(), &drive(&root, "exFAT"), &UsbOptions::default());
    let report = run_ok(&plan, &backups);
    match &report.stopped {
        Some(UsbStop::Failed(text)) => assert!(text.contains("work folder"), "{text}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(report.copied, 0);
    assert!(at(&root, "SLKTR/.partial/run.txt").is_dir());

    // A link where the run marker goes, to a file outside the drive.
    let root2 = temp.join("drive2");
    fs::create_dir_all(at(&root2, "SLKTR/.partial")).unwrap();
    let victim = temp.write("outside/victim.txt", b"keep me");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&victim, at(&root2, "SLKTR/.partial/run.txt")).unwrap();
    #[cfg(windows)]
    if std::os::windows::fs::symlink_file(&victim, at(&root2, "SLKTR/.partial/run.txt")).is_err() {
        // No right to make file links here. The folder above is still covered.
        return;
    }
    let plan2 = plan_ok(make(), &drive(&root2, "exFAT"), &UsbOptions::default());
    let report2 = run_ok(&plan2, &backups);
    assert!(
        matches!(report2.stopped, Some(UsbStop::Failed(_))),
        "{:?}",
        report2.stopped
    );
    assert_eq!(report2.copied, 0);
    assert_eq!(fs::read(&victim).unwrap(), b"keep me");
}

#[test]
fn a_plan_refuses_a_drive_that_is_not_the_listed_one() {
    let temp = TempDir::new();
    let source = temp.write("music/A/a.mp3", b"alpha");
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let mut listed = drive(&root, "exFAT");
    listed.id = "listed-id".into();
    let exchange = || library(vec![track(&source, "A", "Alpha")], vec![]);
    // The drive at that place now says it is another one.
    let wrong = |_: &Path| Some("other-id".to_owned());
    let refused = plan_with(
        exchange(),
        &[],
        &listed,
        &UsbOptions::default(),
        &mut |_| {},
        &|| false,
        &wrong,
    )
    .err();
    assert_eq!(refused, Some(UsbStop::OtherDrive));
    assert!(!root.join("SLKTR").exists());
    // The same drive that was listed passes.
    let right = |_: &Path| Some("listed-id".to_owned());
    assert!(
        plan_with(
            exchange(),
            &[],
            &listed,
            &UsbOptions::default(),
            &mut |_| {},
            &|| false,
            &right
        )
        .is_ok()
    );
}

#[test]
fn the_windows_script_uses_one_key_form_for_drive_letters() {
    // `[IO.DriveInfo].Name` is `E:\`, while the USB set is filled with `E:`.
    assert!(drives::ASK_WINDOWS.contains(r"TrimEnd('\').ToUpper()"));
    assert!(drives::ASK_WINDOWS.contains("if ($usb.ContainsKey($key)) { $onUsb = 1 }"));
    assert!(drives::ASK_WINDOWS.contains("([string][char]$part.DriveLetter + ':').ToUpper()"));
    let answer = "3|1|E:\\|exFAT|1000|2000|USB SSD\nend";
    let kept = drives::windows_keep(
        drives::windows(answer).unwrap(),
        r"C:\Windows",
        r"C:\Users\DJ",
    );
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].root, Path::new("E:\\"));
    // A fixed disk that is not on USB stays out.
    let answer = "3|0|D:\\|NTFS|1000|2000|Data\n2|0|F:\\|FAT32|1000|2000|Stick\nend";
    let kept = drives::windows_keep(
        drives::windows(answer).unwrap(),
        r"C:\Windows",
        r"C:\Users\DJ",
    );
    assert_eq!(
        kept.iter()
            .map(|drive| drive.root.clone())
            .collect::<Vec<_>>(),
        [PathBuf::from("F:\\")]
    );
}

#[test]
fn a_stopped_run_before_list_writes_does_not_claim_foreign_libraries() {
    let temp = TempDir::new();
    let source = temp.write("music/A/a.mp3", b"alpha");
    let exchange = || library(vec![track(&source, "A", "Alpha")], vec![list("Set", &[0])]);
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let backups = temp.join("backups");
    // First run: only Rekordbox XML. No `_Serato_`, no `Engine Library`.
    let first = run_ok(
        &plan_ok(exchange(), &d, &options_with(&[UsbList::Rekordbox])),
        &backups,
    );
    assert_eq!(first.stopped, None);
    // Another program changes the Rekordbox XML on the drive.
    let xml = at(&root, "SLKTR/rekordbox.xml");
    fs::write(&xml, b"<changed outside SLKTR/>").unwrap();
    let replace = UsbOptions {
        lists: vec![UsbList::Rekordbox, UsbList::Serato, UsbList::EngineDj],
        replace_lists: true,
        ..UsbOptions::default()
    };
    let plan = plan_ok(exchange(), &d, &replace);
    assert_eq!(plan.changed_lists, ["SLKTR/rekordbox.xml"]);
    // The backup folder is a file, so the run stops before the first list is written.
    let blocked = temp.write("blocked-backups", b"not a folder");
    let report = run_ok(&plan, &blocked);
    assert!(
        matches!(report.stopped, Some(UsbStop::Failed(_))),
        "{:?}",
        report.stopped
    );
    assert!(report.replaced_lists.is_empty());
    let manifest = manifest_of(&root);
    assert!(!manifest.serato, "SLKTR made no `_Serato_`");
    assert!(
        manifest.engine.is_empty() && manifest.engine_pending.is_empty(),
        "{manifest:?}"
    );
    // Another program makes its own `_Serato_` and Engine DJ library. Both stay out.
    fs::create_dir_all(at(&root, "_Serato_/Subcrates")).unwrap();
    put(&root, "Engine Library/Database2/m.db", b"not sqlite");
    let after = plan_ok(
        exchange(),
        &d,
        &options_with(&[UsbList::Serato, UsbList::EngineDj]),
    );
    assert!(
        after
            .left_out
            .contains(&(UsbList::Serato, LeftOut::OtherLibrary)),
        "{:?}",
        after.left_out
    );
    assert!(
        after
            .left_out
            .contains(&(UsbList::EngineDj, LeftOut::Unreadable)),
        "{:?}",
        after.left_out
    );
}

#[test]
fn a_pending_engine_id_lets_an_interrupted_database_resume() {
    use crate::exchange::engine_dj_write;
    let temp = TempDir::new();
    let source = temp.write("music/A/a.mp3", b"alpha");
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let exchange = library(vec![track(&source, "A", "Alpha")], vec![list("Set", &[0])]);
    let db = at(&root, "Engine Library/Database2/m.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let written = engine_dj_write::write(
        &exchange,
        &[Some("SLKTR/Music/A/a.mp3".into())],
        &[5],
        &[None],
        &db,
        &|| false,
    )
    .unwrap();
    let mut fake = manifest::Manifest::default();
    fake.engine_pending.push(written.uuid.clone());
    put(&root, "SLKTR/slktr-usb.json", fake.bytes());
    let plan = plan_ok(exchange.clone(), &d, &options_with(&[UsbList::EngineDj]));
    assert!(plan.left_out.is_empty(), "{:?}", plan.left_out);
    assert!(plan.lists.contains(&UsbList::EngineDj));
    // Another ID in the manifest does not make the database SLKTR's.
    let mut other = manifest::Manifest::default();
    other.engine.push("someone-else".into());
    put(&root, "SLKTR/slktr-usb.json", other.bytes());
    let plan = plan_ok(exchange, &d, &options_with(&[UsbList::EngineDj]));
    assert_eq!(plan.left_out, [(UsbList::EngineDj, LeftOut::OtherLibrary)]);
}

#[test]
fn playlist_and_crate_names_get_safe_file_names() {
    let temp = TempDir::new();
    let source = temp.write("music/A/a.mp3", b"alpha");
    let exchange = || {
        library(
            vec![track(&source, "A", "Alpha")],
            vec![
                list("CON", &[0]),
                list("con", &[0]),
                list("CONIN$", &[0]),
                list("Set", &[0]),
            ],
        )
    };
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let backups = temp.join("backups");
    let options = options_with(&[UsbList::Serato]);
    let plan = plan_ok(exchange(), &d, &options);
    let report = run_ok(&plan, &backups);
    assert_eq!(report.stopped, None, "{:?}", report.stopped);
    let playlists = files_in(&at(&root, "SLKTR/Playlists"));
    assert!(playlists.contains(&"_CON.m3u8".to_owned()), "{playlists:?}");
    assert!(
        playlists.contains(&"_con (2).m3u8".to_owned()),
        "{playlists:?}"
    );
    assert!(
        playlists.contains(&"CONIN$_.m3u8".to_owned()),
        "{playlists:?}"
    );
    let crates = files_in(&at(&root, "_Serato_/Subcrates"));
    assert!(crates.contains(&"_CON.crate".to_owned()), "{crates:?}");
    assert!(crates.contains(&"CONIN$_.crate".to_owned()), "{crates:?}");
    assert!(crates.contains(&"_con (2).crate".to_owned()), "{crates:?}");
    // The manifest keeps every list, so the next check finds them all as SLKTR's own.
    let manifest = manifest_of(&root);
    for name in ["_CON.m3u8", "_con (2).m3u8", "CONIN$_.m3u8", "Set.m3u8"] {
        assert!(
            manifest
                .lists
                .iter()
                .any(|list| list.path == format!("SLKTR/Playlists/{name}")),
            "{name}: {manifest:?}"
        );
    }
    let next = plan_ok(exchange(), &d, &options);
    assert!(next.changed_lists.is_empty(), "{:?}", next.changed_lists);
}

#[test]
fn a_mount_of_the_root_file_system_is_refused() {
    let mounts = "/dev/sda1 / ext4 rw 0 0\n/dev/sdb1 /media/usb vfat rw 0 0\n/dev/sda1 /mnt/rootbind ext4 rw 0 0\n";
    assert!(drives::linux_same_device(
        mounts,
        Path::new("/mnt/rootbind")
    ));
    assert!(!drives::linux_same_device(mounts, Path::new("/media/usb")));
    // A plain folder inside the root file system is not a mount of it. Tests use such folders.
    assert!(!drives::linux_same_device(
        mounts,
        Path::new("/tmp/slktr-usb-export-1/drive")
    ));
    let mac = "/dev/disk3s1s1 on / (apfs, sealed, local)\n/dev/disk3s1s1 on /Volumes/Macintosh HD (apfs, local)\n/dev/disk4s1 on /Volumes/STICK (msdos, local)\n";
    assert!(drives::mount_same_device(
        mac,
        Path::new("/Volumes/Macintosh HD")
    ));
    assert!(!drives::mount_same_device(mac, Path::new("/Volumes/STICK")));
    assert!(!drives::mount_same_device(
        mac,
        Path::new("/private/tmp/slktr-usb-export-1/drive")
    ));
}

/// The rules of Windows, macOS, Linux, FAT32 and exFAT, written apart from the code that is tested.
fn name_works_everywhere(name: &str) -> bool {
    let base = name.split('.').next().unwrap().trim_end().to_uppercase();
    let port = base.strip_prefix("COM").or(base.strip_prefix("LPT"));
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&&*base)
        || port.is_some_and(|n| "0123456789¹²³".contains(n) && n.chars().count() == 1);
    !name.is_empty()
        && !device
        && !name.starts_with(['.', ' '])
        && !name.ends_with(['.', ' '])
        && name.encode_utf16().count() <= 255
        && name.len() <= 255
        && !name
            .chars()
            .any(|c| (c as u32) < 32 || r#"<>:"/\|?*"#.contains(c))
}

#[test]
fn no_name_can_break_a_drive() {
    // Parts that cause trouble, put together in many ways. The same ones in every run.
    let parts = [
        "CON",
        "nul",
        "COM1",
        "lpt9",
        "COM¹",
        "aux",
        "CONIN$",
        ".",
        "..",
        " ",
        "/",
        "\\",
        "../",
        "..\\",
        ":",
        "C:",
        "*",
        "?",
        "\"",
        "<",
        ">",
        "|",
        "\0",
        "\n",
        "\u{7f}",
        "\u{202e}",
        "\u{200d}",
        "é",
        "e\u{301}",
        "Σ",
        "ς",
        "ß",
        "İ",
        "ı",
        "日本語",
        "😀",
        "👩\u{200d}🎤",
        "عربي",
        "a",
        "B",
        "1",
        " (2)",
        "mp3",
        "~1",
        "$",
        "%",
        "track",
    ];
    let mut seed = 0x2545_F491_u32;
    let mut pick = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % below
    };
    for _ in 0..20_000 {
        let mut made = || -> String {
            let count = pick(9) * if pick(20) == 0 { 30 } else { 1 };
            (0..count).map(|_| parts[pick(parts.len())]).collect()
        };
        let (artist, stem, extension) = (made(), made(), made());
        let folder = names::folder(&artist);
        assert!(name_works_everywhere(&folder), "{artist:?} gave {folder:?}");
        for number in [1, 2, 10_000] {
            let file = names::file(&stem, &extension, number);
            assert!(
                name_works_everywhere(&file),
                "{stem:?} . {extension:?} gave {file:?}"
            );
            let path = format!("SLKTR/Music/{folder}/{file}");
            assert!(path.encode_utf16().count() < 200, "{path:?}");
            // The next run must still see it as SLKTR's own.
            assert!(manifest::is_music(&path), "{path:?}");
        }
    }
}

#[test]
fn names_that_one_drive_sees_as_equal_all_arrive() {
    let temp = TempDir::new();
    let long = "x".repeat(120);
    let stems = [
        "ΟΔΟΣ",
        "οδος",
        "οδοσ",
        "SONG",
        "song",
        "Song (2)",
        "Straße",
        "STRASSE",
        "😀",
        "👩\u{200d}🎤",
        "Caf\u{e9}",
        "Cafe\u{301}",
        "CAFÉ",
        "日本語",
        &long,
    ];
    let mut tracks = Vec::new();
    for (at, stem) in stems.iter().enumerate() {
        // Each in a folder of its own, because this drive may see them as equal too.
        let file = temp.write(&format!("music/{at}/{stem}.mp3"), format!("sound {at}"));
        tracks.push(track(&file, "Artist", stem));
    }
    let everything: Vec<usize> = (0..tracks.len()).collect();
    let lists = || {
        vec![
            list("ΣΑΣ", &everything),
            list("σας", &everything),
            list("σασ", &[0]),
        ]
    };
    let root = temp.join("drive");
    fs::create_dir_all(&root).unwrap();
    let d = drive(&root, "exFAT");
    let options = options_with(&[UsbList::Serato]);
    // macOS sees the two forms of é as equal. SLKTR notices it during the copy, so the second run
    // gives that track a number.
    let runs = if cfg!(target_os = "macos") { 2 } else { 1 };
    let mut report = UsbReport::default();
    for _ in 0..runs {
        let plan = plan_ok(library(tracks.clone(), lists()), &d, &options);
        report = run_ok(&plan, &temp.join("backups"));
        assert_eq!(report.stopped, None);
    }
    assert!(report.failed.is_empty(), "{:?}", report.failed);

    let manifest = manifest_of(&root);
    assert_eq!(manifest.music.len(), stems.len());
    for (at, track) in tracks.iter().enumerate() {
        let key = manifest::key(&track.path);
        let music = manifest.music.iter().find(|m| m.key == key).unwrap();
        let copy = fs::read_to_string(super::place(&root, &music.path)).unwrap();
        assert_eq!(copy, format!("sound {at}"), "{}", music.path);
    }
    for (folder, count) in [("SLKTR/Playlists", 3), ("_Serato_/Subcrates", 3)] {
        assert_eq!(files_in(&at(&root, folder)).len(), count, "{folder}");
    }
}
