//! Every file here is made by the test, except `fixtures/tone.ogg`, a made-up tone from ffmpeg.

use super::*;
use crate::exchange::{CueKind, ExchangeFormat};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "slktr-serato-tags-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn count(&self) -> usize {
        std::fs::read_dir(&self.0).unwrap().count()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ── Made-up files ─────────────────────────────────────────────────────────────────────────

const RATE: u32 = 44_100;

fn tone() -> Vec<i16> {
    (0..RATE as usize)
        .flat_map(|frame| {
            let phase = frame as f64 * 440.0 * std::f64::consts::TAU / f64::from(RATE);
            let value = (phase.sin() * 9000.0) as i16;
            [value, value / 2]
        })
        .collect()
}

fn mpeg() -> Vec<u8> {
    let mut encoder = rusty_mp3::Mp3Encoder::new(rusty_mp3::Mp3EncoderConfig {
        bitrate_kbps: 192,
        vbr_quality: None,
    });
    let samples: Vec<f32> = tone().iter().map(|s| f32::from(*s) / 32768.0).collect();
    let mut packets = Vec::new();
    encoder.push_pcm_f32(&samples, 2, RATE).unwrap();
    while let Ok(packet) = encoder.next_packet() {
        packets.push(packet);
    }
    encoder.finish();
    while let Ok(packet) = encoder.next_packet() {
        packets.push(packet);
    }
    if let Some(tag) = encoder.lame_tag_frame() {
        packets[0] = tag.to_vec();
    }
    packets.concat()
}

fn frame(id: &[u8; 4], body: &[u8], version: u8) -> Vec<u8> {
    let size = body.len() as u32;
    let size = if version == 4 {
        [21, 14, 7, 0].map(|shift| (size >> shift & 0x7F) as u8)
    } else {
        size.to_be_bytes()
    };
    [&id[..], &size, &[0, 0], body].concat()
}

fn geob(name: &str, data: &[u8], version: u8) -> Vec<u8> {
    let head = format!("\0application/octet-stream\0\0{name}\0");
    frame(b"GEOB", &[head.as_bytes(), data].concat(), version)
}

fn id3(frames: &[Vec<u8>], version: u8, padding: usize) -> Vec<u8> {
    let body = frames.concat();
    let size = body.len() + padding;
    let mut tag = vec![b'I', b'D', b'3', version, 0, 0];
    tag.extend([21, 14, 7, 0].map(|shift| (size >> shift & 0x7F) as u8));
    tag.extend(body);
    tag.resize(size + 10, 0);
    tag
}

/// Entries that SLKTR does not know, a locked loop, and one cue.
fn markers2() -> Vec<u8> {
    let mut inner = vec![1, 1];
    let mut push = |name: &[u8], body: &[u8]| {
        inner.extend(name);
        inner.push(0);
        inner.extend((body.len() as u32).to_be_bytes());
        inner.extend(body);
    };
    push(b"COLOR", &[0, 0x99, 0xFF, 0x99]);
    push(b"CUE", b"\0\x02\0\0\x01\x2C\0\x12\x34\x56\0\0Theirs\0");
    push(
        b"LOOP",
        b"\0\x01\0\0\0\x64\0\0\x01\x90\xFF\xFF\xFF\xFF\0\x27\xAA\xE1\0\x01Round\0",
    );
    push(b"FLIP", b"\0made up\0\xFF");
    push(b"BPMLOCK", &[1]);
    inner.push(0);
    let mut out = vec![1, 1];
    out.extend(marks::test_base64(&inner));
    out.resize(470, 0);
    out
}

/// The older table with the same cue and loop.
fn markers_old() -> Vec<u8> {
    let mut out = vec![2, 5, 0, 0, 0, 14];
    let unset = [0x7F; 5];
    let filler = [0, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F];
    for index in 0..14 {
        match index {
            2 => {
                out.extend([0, 0, 0, 2, 0x2C]);
                out.extend(unset);
                out.extend(filler);
                out.extend([0, 0x48, 0x68, 0x56, 1, 0]);
            }
            6 => {
                out.extend([0, 0, 0, 0, 0x64, 0, 0, 0, 3, 0x10]);
                out.extend(filler);
                out.extend([1, 0x1E, 0x55, 0x61, 3, 1]);
            }
            _ => {
                out.extend(unset);
                out.extend(unset);
                out.extend(filler);
                out.extend([0, 0, 0, 0, if index < 5 { 0 } else { 3 }, 0]);
            }
        }
    }
    out.extend([7, 0x7F, 0x7F, 0x7F]);
    out
}

fn picture() -> Vec<u8> {
    [&b"\0image/png\0\x03\0\x89PNG\r\n\x1A\n"[..], &[7; 300]].concat()
}

fn rich_id3(version: u8, padding: usize) -> Vec<u8> {
    let frames = [
        frame(b"TIT2", b"\0Made up", version),
        frame(b"APIC", &picture(), version),
        geob("Serato Overview", &[1, 5, 9, 9], version),
        geob("Serato Markers_", &markers_old(), version),
        geob("Serato Markers2", &markers2(), version),
        frame(b"ZZZZ", b"unknown to all", version),
        frame(b"PRIV", b"other\0\x01\x02\x03", version),
        frame(b"TIT2", b"\0A second title", version),
    ];
    id3(&frames, version, padding)
}

fn chunk(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = [&name[..], &(data.len() as u32).to_be_bytes(), data].concat();
    if out.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn aiff(tag: Option<Vec<u8>>, tag_first: bool) -> Vec<u8> {
    aiff_kind(b"AIFF", tag, tag_first)
}

fn aiff_kind(kind: &[u8; 4], tag: Option<Vec<u8>>, tag_first: bool) -> Vec<u8> {
    let samples = tone();
    let mut common = vec![0, 2];
    common.extend((samples.len() as u32 / 2).to_be_bytes());
    common.extend([0, 16]);
    // 44100 as an 80-bit float.
    common.extend([0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0]);
    if kind == b"AIFC" {
        common.extend(b"NONE\x0Enot compressed\0");
    }
    let mut sound = vec![0; 8];
    sound.extend(samples.iter().flat_map(|sample| sample.to_be_bytes()));
    let mut body = kind.to_vec();
    let tag = tag.map(|tag| chunk(b"ID3 ", &tag));
    if tag_first {
        body.extend(tag.iter().flatten());
    }
    body.extend(chunk(b"COMM", &common));
    body.extend(chunk(b"ANNO", b"odd"));
    body.extend(chunk(b"SSND", &sound));
    if !tag_first {
        body.extend(tag.iter().flatten());
    }
    body.extend(chunk(b"APPL", b"last"));
    [&b"FORM"[..], &(body.len() as u32).to_be_bytes(), &body].concat()
}

fn comment_list(comments: &[&[u8]]) -> Vec<u8> {
    let mut out = 4u32.to_le_bytes().to_vec();
    out.extend(b"Tone");
    out.extend((comments.len() as u32).to_le_bytes());
    for comment in comments {
        out.extend((comment.len() as u32).to_le_bytes());
        out.extend(*comment);
    }
    out
}

fn flac(comments: Option<Vec<u8>>) -> Vec<u8> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    let samples: Vec<i32> = tone().iter().map(|sample| i32::from(*sample)).collect();
    let config = flacenc::config::Encoder::default().into_verified().unwrap();
    let source = flacenc::source::MemSource::from_samples(&samples, 2, 16, RATE as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, 4096).unwrap();
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).unwrap();
    let mut plain = sink.as_slice().to_vec();
    // The encoder counts the short last block, and then the file claims mixed block sizes.
    plain[8..10].copy_from_slice(&4096u16.to_be_bytes());
    let Some(comments) = comments else {
        return plain;
    };
    // The encoder writes one block, so the audio starts at byte 42.
    assert_eq!(plain[4], 0x80);
    let mut out = plain[..42].to_vec();
    out[4] = 0;
    for (kind, data) in [
        (2, b"madeup data".to_vec()),
        (4, comments),
        (1, vec![0; 40]),
    ] {
        let last = if kind == 1 { 0x80 } else { 0 };
        out.push(kind | last);
        out.extend(&(data.len() as u32).to_be_bytes()[1..]);
        out.extend(data);
    }
    out.extend(&plain[42..]);
    out
}

fn rich_flac() -> Vec<u8> {
    let markers = [
        &b"serato_markers_v2="[..],
        &marks::to_flac_text(&markers2()),
    ]
    .concat();
    flac(Some(comment_list(&[
        b"TITLE=Made up",
        b"ARTIST=One",
        b"ARTIST=Two",
        &markers,
        b"SERATO_OVERVIEW=abc",
        b"UNKNOWN THING=x",
    ])))
}

const OGG: &[u8] = include_bytes!("fixtures/tone.ogg");

fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let audio = mpeg();
    let mp3 = |tag: Vec<u8>| [tag, audio.clone()].concat();
    vec![
        ("tight.mp3", mp3(rich_id3(3, 0))),
        ("roomy.mp3", mp3(rich_id3(4, 2000))),
        ("plain.mp3", audio.clone()),
        ("rich.aiff", aiff(Some(rich_id3(4, 1)), false)),
        ("front.aif", aiff(Some(rich_id3(3, 0)), true)),
        ("plain.aiff", aiff(None, false)),
        ("rich.aifc", aiff_kind(b"AIFC", Some(rich_id3(3, 0)), false)),
        ("rich.flac", rich_flac()),
        ("plain.flac", flac(None)),
        ("tone.ogg", OGG.to_vec()),
    ]
}

// ── Helpers ───────────────────────────────────────────────────────────────────────────────

fn cue(slot: u8, position: f64, label: &str) -> ExchangeCue {
    ExchangeCue {
        slot: Some(slot),
        position,
        label: Some(label.into()),
        color: Some(0xAB_CD_EF),
        kind: CueKind::Cue,
    }
}

fn saved(slot: Option<u8>, start: f64, end: f64) -> SavedLoop {
    SavedLoop {
        start,
        end,
        slot,
        label: Some("Again".into()),
        color: None,
    }
}

const GO: WriteOptions = WriteOptions {
    mode: WriteMode::Merge,
    in_use: &[],
    cancelled: &|| false,
};

fn read(path: &Path) -> Marks {
    let (marks, warnings) = read_marks(path).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    marks.unwrap_or_default()
}

fn contains(all: &[u8], part: &[u8]) -> bool {
    all.windows(part.len()).any(|window| window == part)
}

/// The write must fail and leave the folder exactly as it was.
fn refused(dir: &TempDir, name: &str, bytes: &[u8], options: &WriteOptions) -> String {
    let path = dir.write(name, bytes);
    let files = dir.count();
    let error = write_marks(&path, &[cue(0, 0.1, "New")], &[], options).unwrap_err();
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}: {error}");
    assert_eq!(dir.count(), files, "{name} left a file behind");
    error
}

// ── Tests ─────────────────────────────────────────────────────────────────────────────────

#[test]
fn cues_and_loops_read_back_from_every_container() {
    let dir = TempDir::new();
    for (name, bytes) in samples() {
        let path = dir.write(name, &bytes);
        let before = read(&path);
        let rich = !name.starts_with("plain") && name != "tone.ogg";
        assert_eq!(before.cues.len(), usize::from(rich), "{name}");
        if rich {
            assert_eq!(before.cues[0].position_seconds, 0.3);
            assert_eq!(before.cues[0].label.as_deref(), Some("Theirs"));
            assert_eq!(before.cues[0].color, Some(0x12_34_56));
            assert_eq!((before.loops[0].start, before.loops[0].end), (0.1, 0.4));
            assert_eq!(before.color, Some(0x33_99_33));
        }
        let cues = [cue(0, 0.123_4, "Río ⚡"), cue(7, 0.9, "")];
        let report = write_marks(&path, &cues, &[saved(None, 0.5, 0.75)], &GO)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(report.changed);
        assert!(report.fingerprint.matches(&path));
        let after = read(&path);
        assert_eq!(after, report.marks, "{name}");
        let slots: Vec<u8> = after.cues.iter().map(|cue| cue.index).collect();
        assert_eq!(slots, if rich { vec![0, 2, 7] } else { vec![0, 7] });
        assert_eq!(after.cues[0].position_seconds, 0.123);
        assert_eq!(after.cues[0].label.as_deref(), Some("Río ⚡"));
        assert_eq!(after.loops.len(), if rich { 2 } else { 1 });
        assert_eq!(after.loops[0].slot, Some(0));
        assert_eq!(after.color, before.color);

        // The library scan sees them too.
        let scanned = crate::analysis::tags::read_tags(&path).unwrap();
        assert_eq!(scanned.analysis.hot_cues, after.cues, "{name}");

        // Writing the same again does not touch the file.
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let again = write_marks(&path, &cues, &[saved(None, 0.5, 0.75)], &GO).unwrap();
        assert!(!again.changed, "{name}");
        let now = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(now, modified);

        // An empty replacement removes the cues and nothing else.
        let options = WriteOptions {
            mode: WriteMode::Replace,
            ..GO
        };
        let report = write_marks(&path, &[], &[], &options).unwrap();
        assert!(report.changed && report.marks.cues.is_empty());
        assert!(read(&path).loops.is_empty(), "{name}");
        assert_eq!(dir.count(), 1, "{name}");
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn everything_else_in_the_file_keeps_its_bytes() {
    let dir = TempDir::new();
    let audio = mpeg();
    for (version, padding) in [(3, 0), (4, 2000)] {
        let tag = rich_id3(version, padding);
        let path = dir.write("song.mp3", &[tag.clone(), audio.clone()].concat());
        write_marks(&path, &[cue(0, 0.5, "New")], &[], &GO).unwrap();
        let new = std::fs::read(&path).unwrap();
        assert!(new.ends_with(&audio));
        // With enough room the audio does not even move.
        assert_eq!(new.len(), tag.len() + audio.len());
        for part in [
            frame(b"TIT2", b"\0Made up", version),
            frame(b"APIC", &picture(), version),
            geob("Serato Overview", &[1, 5, 9, 9], version),
            frame(b"ZZZZ", b"unknown to all", version),
            frame(b"TIT2", b"\0A second title", version),
        ] {
            assert!(contains(&new, &part));
        }
        // Both Serato tags agree, and the parts SLKTR does not know are still there.
        let raw = read_raw(&path, &mut Vec::new()).unwrap();
        let old = OldTable::read(&raw.old.unwrap()).unwrap();
        let only_old = marks_of(&[], Some(&old), &mut Vec::new());
        assert_eq!(only_old.cues.len(), 2);
        assert_eq!(only_old.cues[0].position_seconds, 0.5);
        let inner = marks::from_base64(&raw.markers.unwrap()[2..]).unwrap();
        assert!(contains(&inner, b"FLIP\0\0\0\0\x0A\0made up\0\xFF"));
        assert!(
            contains(&inner, b"\x27\xAA\xE1\0\x01Round\0"),
            "still locked"
        );

        let name = "x".repeat(50);
        let cues: Vec<_> = (0..8).map(|i| cue(i, f64::from(i) / 20.0, &name)).collect();
        write_marks(&path, &cues, &[], &GO).unwrap();
        let grown = std::fs::read(&path).unwrap();
        assert!(grown.ends_with(&audio));
        assert_eq!(grown.len() > new.len(), padding == 0);
    }

    let path = dir.write("song.flac", &rich_flac());
    write_marks(&path, &[cue(0, 0.5, "New")], &[], &GO).unwrap();
    let new = std::fs::read(&path).unwrap();
    for part in [&b"madeup data"[..], b"UNKNOWN THING=x", b"ARTIST=Two"] {
        assert!(contains(&new, part));
    }
    assert!(new.ends_with(&flac(None)[42..]));

    // Enough cues for a second comment page, so that every later page gets a new number.
    let path = dir.write("song.ogg", OGG);
    let name = "x".repeat(50);
    let cues: Vec<_> = (0..8).map(|i| cue(i, f64::from(i) / 20.0, &name)).collect();
    write_marks(&path, &cues, &[], &GO).unwrap();
    assert_eq!(read(&path).cues.len(), 8);
}

#[test]
fn an_ogg_header_that_needs_more_pages_renumbers_the_audio() {
    let dir = TempDir::new();
    // A long comment by hand: the page limit is about 65 000 bytes.
    let path = dir.write("long.ogg", OGG);
    let file = File::open(&path).unwrap();
    let layout = Layout::read(&file, Kind::OggVorbis).unwrap();
    let entry = marks::test_entry(b"MADEUP", &vec![9; 90_000]);
    let pieces = layout.with(&file, &[entry], None).unwrap();
    let mut new = Vec::new();
    container::write(&file, &pieces, &mut new).unwrap();
    let long = dir.write("new.ogg", &new);
    let new_file = File::open(&long).unwrap();
    let new_layout = Layout::read(&new_file, Kind::OggVorbis).unwrap();
    assert!(container::same_rest((&file, &layout), (&new_file, &new_layout), &|| false).unwrap());
    same_tags(&path, &long).unwrap();
    same_sound(&path, &long, None, &|| false).unwrap();
    // And back to one page.
    write_marks(&long, &[cue(0, 0.1, "A")], &[], &GO).unwrap();
    assert_eq!(read(&long).cues.len(), 1);
}

#[test]
fn unsafe_files_are_refused_and_stay_as_they_are() {
    let dir = TempDir::new();
    let audio = mpeg();
    let mp3 = |tag: Vec<u8>| [tag, audio.clone()].concat();
    let changed = |at: usize, value: u8| {
        let mut bytes = mp3(rich_id3(4, 100));
        bytes[at] = value;
        bytes
    };
    let mut flagged = mp3(id3(&[geob("Serato Markers2", &markers2(), 4)], 4, 0));
    flagged[19] = 2;
    let twice = [
        geob("Serato Markers2", &markers2(), 3),
        geob("Serato Markers2", &markers2(), 3),
    ];
    let mut damaged_ogg = OGG.to_vec();
    let last = damaged_ogg.len() - 1;
    damaged_ogg[last] ^= 1;
    let mut cut_aiff = aiff(None, false);
    cut_aiff.truncate(cut_aiff.len() - 6);
    let mut wav = Vec::new();
    {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::new(std::io::Cursor::new(&mut wav), spec).unwrap();
        tone().iter().for_each(|s| writer.write_sample(*s).unwrap());
        writer.finalize().unwrap();
    }
    let id3v1 = [&audio[..], b"TAG", &[b' '; 125]].concat();
    let cases = [
        ("version2.mp3", changed(3, 2)),
        ("unsynchronised.mp3", changed(5, 0x80)),
        ("extended.mp3", changed(5, 0x40)),
        ("flagged.mp3", flagged),
        ("twice.mp3", mp3(id3(&twice, 3, 0))),
        (
            "two-tags.mp3",
            mp3([rich_id3(3, 0), rich_id3(3, 0)].concat()),
        ),
        ("old-tag.mp3", id3v1),
        ("damaged.ogg", damaged_ogg),
        ("chained.ogg", [OGG, OGG].concat()),
        ("junk.ogg", [OGG, b"junk"].concat()),
        ("cut.aiff", cut_aiff),
        ("tone.wav", wav),
        ("front.flac", [rich_id3(3, 0), flac(None)].concat()),
        ("not-audio.mp3", b"nothing at all".to_vec()),
        ("empty.flac", Vec::new()),
    ];
    for (name, bytes) in cases {
        refused(&dir, name, &bytes, &GO);
    }

    // Damaged markers could hold cues that SLKTR would then remove.
    let broken = [
        geob("Serato Markers_", &markers_old()[..300], 3),
        geob("Serato Markers2", &markers2(), 3),
    ];
    refused(&dir, "broken.mp3", &mp3(id3(&broken, 3, 0)), &GO);

    let bytes = mp3(rich_id3(3, 0));
    let deck = [dir.0.join("deck.mp3")];
    let options = WriteOptions {
        in_use: &deck,
        ..GO
    };
    assert!(refused(&dir, "deck.mp3", &bytes, &options).contains("on a deck"));

    let locked = dir.write("locked.mp3", &bytes);
    let mut rights = std::fs::metadata(&locked).unwrap().permissions();
    let open = rights.clone();
    rights.set_readonly(true);
    std::fs::set_permissions(&locked, rights).unwrap();
    assert!(write_marks(&locked, &[cue(0, 0.1, "New")], &[], &GO).is_err());
    assert_eq!(std::fs::read(&locked).unwrap(), bytes);
    std::fs::set_permissions(&locked, open).unwrap();
}

#[test]
fn a_failed_check_leaves_the_file_alone() {
    let dir = TempDir::new();
    for (name, bytes) in samples() {
        // Stop at every point where the check asks.
        for stop_at in [0, 1, 2, 5] {
            let asked = Cell::new(0);
            let options = WriteOptions {
                cancelled: &|| {
                    asked.set(asked.get() + 1);
                    asked.get() > stop_at
                },
                ..GO
            };
            refused(&dir, name, &bytes, &options);
        }
    }

    // Another program saves the file while the new one is checked.
    let bytes = [rich_id3(3, 0), mpeg()].concat();
    let path = dir.write("busy.mp3", &bytes);
    let mut other = bytes.clone();
    *other.last_mut().unwrap() ^= 0x55;
    other.push(0);
    let done = Cell::new(false);
    let options = WriteOptions {
        cancelled: &|| {
            if !done.replace(true) {
                std::fs::write(&path, &other).unwrap();
            }
            false
        },
        ..GO
    };
    write_marks(&path, &[cue(0, 0.1, "New")], &[], &options).unwrap_err();
    assert_eq!(std::fs::read(&path).unwrap(), other);
}

#[test]
fn the_checks_notice_any_other_change() {
    let dir = TempDir::new();
    let audio = mpeg();
    let good = [rich_id3(4, 50), audio.clone()].concat();
    let path = dir.write("good.mp3", &good);
    let file = File::open(&path).unwrap();
    let layout = Layout::read(&file, Kind::Mp3).unwrap();
    let title = good.windows(7).position(|w| w == b"Made up").unwrap();
    let picture = good.windows(4).position(|w| w == b"\x89PNG").unwrap() + 20;
    for at in [title, picture, good.len() - 200] {
        let mut bytes = good.clone();
        bytes[at] ^= 1;
        let other = dir.write("other.mp3", &bytes);
        let other_file = File::open(&other).unwrap();
        let other_layout = Layout::read(&other_file, Kind::Mp3).unwrap();
        let new = (&other_file, &other_layout);
        assert!(!container::same_rest((&file, &layout), new, &|| false).unwrap());
        // The library keeps only one of the two titles.
        if at == picture {
            assert!(same_tags(&path, &other).is_err());
        }
    }
    let quiet = aiff(None, false);
    let mut loud = quiet.clone();
    let middle = loud.len() / 2;
    loud[middle] ^= 1;
    let (quiet, loud) = (dir.write("a.aiff", &quiet), dir.write("b.aiff", &loud));
    assert!(same_sound(&quiet, &loud, None, &|| false).is_err());
    let samples = container::aiff_samples(&File::open(&quiet).unwrap());
    assert_eq!(samples, Some(tone().len() as u64));
    assert!(same_sound(&quiet, &loud, samples, &|| false).is_err());
}

/// The decoder also reads what follows the sound, which is the new tag here.
#[test]
fn an_aiff_that_ends_with_its_sound_takes_cues() {
    let dir = TempDir::new();
    let last = chunk(b"APPL", b"last").len();
    let mut plain = aiff(None, false);
    plain.truncate(plain.len() - last);
    let mut tagged = aiff(Some(rich_id3(3, 0)), false);
    tagged.truncate(tagged.len() - last);
    for (name, mut bytes) in [("plain.aiff", plain), ("tagged.aiff", tagged)] {
        let size = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&size.to_be_bytes());
        let path = dir.write(name, &bytes);
        for slot in 0..2 {
            let wanted = cue(slot, 0.25, "In");
            let report = write_marks(&path, &[wanted], &[], &GO).unwrap();
            assert!(report.changed, "{name}");
        }
    }
}

#[test]
fn cut_off_and_damaged_files_never_panic() {
    let dir = TempDir::new();
    for (name, bytes) in samples() {
        let head = bytes.len().min(3000);
        for at in (0..head).step_by(37) {
            let mut changed = bytes.clone();
            changed[at] ^= 0xFF;
            for bytes in [&bytes[..at], &changed] {
                let path = dir.write(name, bytes);
                let file = File::open(&path).unwrap();
                for kind in [Kind::Mp3, Kind::Aiff, Kind::Flac, Kind::OggVorbis] {
                    let _ = Layout::read(&file, kind);
                }
                let _ = read_marks(&path);
            }
        }
    }
}

#[test]
fn what_serato_cannot_hold_is_counted() {
    let mut warnings = Warnings::default();
    let mut memory = cue(0, 1.0, "");
    memory.slot = None;
    let mut fade = cue(1, 1.0, "");
    fade.kind = CueKind::FadeIn;
    let long = "ü".repeat(40);
    let cues = [
        memory,
        fade,
        cue(8, 1.0, ""),
        cue(3, f64::NAN, ""),
        cue(4, 1.0e9, ""),
        cue(5, 2.0, &long),
    ];
    let mut colored = saved(Some(3), 1.0, 2.0);
    colored.color = Some(1);
    let mut loops = vec![saved(None, 2.0, 2.0), colored];
    loops.extend((0..8).map(|i| saved(None, f64::from(i), 100.0)));
    let marks = merged(
        &Marks::default(),
        &cues,
        &loops,
        WriteMode::Merge,
        &mut warnings,
    );
    assert_eq!(marks.cues.len(), 1);
    assert_eq!(marks.cues[0].label.as_deref(), Some(&*"ü".repeat(25)));
    assert_eq!(marks.loops.len(), 8);
    assert_eq!(warnings.count(WarningKind::NotInFormat), 6);
    assert_eq!(warnings.count(WarningKind::InvalidCue), 2);
    assert_eq!(warnings.count(WarningKind::InvalidLoop), 1);
}

#[test]
fn an_exchange_gets_its_cues_from_the_files() {
    let dir = TempDir::new();
    let good = dir.write("good.mp3", &[rich_id3(3, 0), mpeg()].concat());
    let broken = [geob("Serato Markers2", b"\x01\x01!!", 3)];
    let broken = dir.write("broken.mp3", &[id3(&broken, 3, 0), mpeg()].concat());
    let mut exchange = LibraryExchange::new(crate::exchange::ExchangeFormat::Serato, "Test");
    for path in [good, broken, dir.0.join("missing.mp3")] {
        exchange.tracks.push(crate::exchange::ExchangeTrack {
            path,
            marks_unread: true,
            ..Default::default()
        });
    }
    add_file_marks(&mut exchange, &[], &|| false).unwrap();
    let unread: Vec<bool> = exchange.tracks.iter().map(|t| t.marks_unread).collect();
    assert_eq!(unread, [false, true, true]);
    assert_eq!(exchange.tracks[0].cues.len(), 1);
    assert_eq!(exchange.tracks[0].loops.len(), 1);
    assert_eq!(exchange.warnings.count(WarningKind::UnreadableMarks), 2);

    // The cues of other programs are not in the file, so it says nothing about them.
    exchange.format = crate::exchange::ExchangeFormat::EngineDj;
    exchange.tracks[0].marks_unread = true;
    add_file_marks(&mut exchange, &[], &|| false).unwrap();
    assert!(exchange.tracks[0].marks_unread);
}

#[test]
fn an_export_changes_free_files_only_and_the_library_keeps_their_analysis() {
    use crate::exchange::{
        ExchangeTrack, LibraryExchange, MarkResult, plan_marks, write_file_marks,
    };
    use crate::track_meta::TrackAnalysis;
    let dir = TempDir::new();
    let paths = ["free.mp3", "loaded.mp3", "stopped.mp3"].map(|name| dir.write(name, &mpeg()));
    let mut exchange = LibraryExchange::new(ExchangeFormat::Slktr, "SLKTR");
    let mut db = crate::db::LibraryDb::open_in_memory().unwrap();
    for path in &paths {
        exchange.tracks.push(ExchangeTrack {
            path: path.clone(),
            cues: vec![cue(0, 0.5, "Drop")],
            ..ExchangeTrack::default()
        });
        let analysis = TrackAnalysis {
            bpm: Some(120.0),
            ..TrackAnalysis::default()
        };
        let known = FileFingerprint::from_path(path).unwrap();
        db.merge_analysis(path, known, &analysis).unwrap();
    }
    let before = paths.clone().map(|path| std::fs::read(path).unwrap());
    let plan = plan_marks(&exchange, &[0, 1, 2], &[]);
    let seen = Cell::new(0);
    // A deck loads the second file after the plan was made, and the user cancels at the third.
    let finished = write_file_marks(
        &plan.ready,
        &|| vec![paths[1].clone()],
        &|| seen.get() == 2,
        &mut |outcome| {
            seen.set(seen.get() + 1);
            match outcome.result {
                MarkResult::Written { before, after } => {
                    assert_eq!(outcome.path, paths[0]);
                    // A file that the library knew in another state stays a changed one.
                    let other = FileFingerprint::default();
                    assert!(!db.replace_fingerprint(&outcome.path, other, after).unwrap());
                    assert!(
                        db.replace_fingerprint(&outcome.path, before, after)
                            .unwrap()
                    );
                }
                MarkResult::NotChanged(why) => assert!(why.contains("on a deck"), "{why}"),
                MarkResult::UpToDate => panic!("{outcome:?}"),
            }
        },
    );
    assert!(!finished);
    assert_eq!(read_marks(&paths[0]).unwrap().0.unwrap().cues.len(), 1);
    for index in [1, 2] {
        assert_eq!(std::fs::read(&paths[index]).unwrap(), before[index]);
    }
    let stored = db.load().unwrap().analysis;
    let now = FileFingerprint::from_path(&paths[0]).unwrap();
    assert!(stored.is_current(&paths[0], now));
    assert_eq!(stored.get(&paths[0]).unwrap().bpm, Some(120.0));
}
