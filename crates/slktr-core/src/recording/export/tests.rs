use super::*;
use flacenc::source::{Context, Fill};
use std::f64::consts::TAU;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::atomic::AtomicU32;
use std::time::Instant;

/// Stands for the take header, which the export never reads.
const HEAD: usize = 16;

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "slktr-export-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("out")).unwrap();
        Self(path)
    }

    fn out(&self) -> PathBuf {
        self.0.join("out")
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.out())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn take(&self, sample_rate: u32, channels: u16, samples: &[f32]) -> TakeSource {
        let path = self.0.join("take.raw");
        let mut bytes = vec![0; HEAD];
        bytes.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        fs::write(&path, bytes).unwrap();
        TakeSource {
            path,
            format: TakeFormat {
                sample_rate,
                channels,
            },
            data_offset: HEAD as u64,
            frames: (samples.len() / usize::from(channels)) as u64,
            log: TakeLog::default(),
        }
    }

    fn request(&self, choices: ExportChoices) -> ExportRequest {
        ExportRequest {
            folder: self.out(),
            name: "x".into(),
            choices,
            encoder: Mp3Encoder::default(),
            replace: false,
        }
    }

    fn export(&self, source: &TakeSource, choices: ExportChoices) -> ExportReport {
        export(source, &self.request(choices), &ExportControl::new()).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// No trim and no tracklist, so that a test sees only the audio.
fn choices(main: MainFormat, mp3: Option<Mp3Preset>) -> ExportChoices {
    ExportChoices {
        main,
        mp3,
        trim_silence: false,
        tracklist: TracklistFiles {
            cue: false,
            txt: false,
            json: false,
        },
        ..ExportChoices::default()
    }
}

/// A rising tone, different left and right, so that a delay cannot be mistaken.
fn chirp(sample_rate: u32, frames: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|frame| {
            let t = frame as f64 / f64::from(sample_rate);
            [
                (0.5 * (TAU * (200.0 * t + 300.0 * t * t)).sin()) as f32,
                (0.4 * (TAU * (330.0 * t + 200.0 * t * t)).sin()) as f32,
            ]
        })
        .collect()
}

/// Six channels: master, music and mic, each a tone of its own.
fn stems(sample_rate: u32, frames: usize, levels: [f64; 3]) -> Vec<f32> {
    (0..frames)
        .flat_map(|frame| {
            let t = frame as f64 / f64::from(sample_rate);
            [(0, 220.0), (1, 330.0), (2, 440.0)]
                .into_iter()
                .flat_map(move |(stem, pitch)| {
                    let value = (levels[stem] * (TAU * pitch * t).sin()) as f32;
                    [value, value]
                })
        })
        .collect()
}

fn rounded(samples: &[f32], full: f64) -> Vec<i32> {
    samples
        .iter()
        .map(|&v| (f64::from(v) * full).round().clamp(-full, full - 1.0) as i32)
        .collect()
}

fn wav_ints(path: &Path) -> Vec<i32> {
    let mut reader = hound::WavReader::open(path).unwrap();
    reader.samples::<i32>().map(Result::unwrap).collect()
}

fn wav_floats(path: &Path) -> Vec<f32> {
    let mut reader = hound::WavReader::open(path).unwrap();
    reader.samples::<f32>().map(Result::unwrap).collect()
}

fn flac_ints(path: &Path) -> Vec<i32> {
    let mut all = Vec::new();
    flac_file::decode(path, |samples| {
        all.extend_from_slice(samples);
        Ok(())
    })
    .unwrap();
    all
}

fn mp3_floats(path: &Path) -> Vec<f32> {
    let mut decoder = rusty_mp3::Mp3Decoder::new();
    decoder.push(&fs::read(path).unwrap());
    decoder.flush();
    let mut all = Vec::new();
    while let Ok(frame) = decoder.next_frame() {
        all.extend_from_slice(&frame.samples);
    }
    all
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |peak, v| peak.max(v.abs()))
}

/// Signal to noise in dB, after removing the delay of the codec.
fn mp3_snr(source: &[f32], decoded: &[f32]) -> f64 {
    let frames = source.len() / 2;
    assert!(decoded.len() / 2 >= frames);
    assert!(decoded.len() / 2 <= frames + 3 * 1152);
    let error = |delay: usize, from: usize, to: usize| -> f64 {
        (from * 2..to * 2)
            .map(|i| f64::from(decoded[i + delay * 2] - source[i]).powi(2))
            .sum()
    };
    let spare = decoded.len() / 2 - frames;
    let delay = (0..=spare)
        .min_by(|&a, &b| error(a, 4000, 6000).total_cmp(&error(b, 4000, 6000)))
        .unwrap();
    let signal: f64 = source.iter().map(|&v| f64::from(v).powi(2)).sum();
    10.0 * (signal / error(delay, 0, frames)).log10()
}

#[test]
fn every_format_matches_its_source() {
    for rate in [44_100, 48_000] {
        let folder = Folder::new();
        let samples = chirp(rate, rate as usize);
        let source = folder.take(rate, 2, &samples);
        let out = folder.out();

        folder.export(
            &source,
            choices(MainFormat::Wav16, Some(Mp3Preset::Kbps320)),
        );
        for (got, want) in wav_ints(&out.join("x.wav")).iter().zip(&samples) {
            assert!((f64::from(*got) - f64::from(*want) * 32_768.0).abs() <= 2.0);
        }
        let cbr = fs::read(out.join("x.mp3")).unwrap();
        assert!(cbr[..200].windows(4).any(|w| w == b"Info"));
        // One second at 320 kbps, and a few frames of delay, padding and tag.
        assert!((40_000..45_000).contains(&cbr.len()));
        assert!(mp3_snr(&samples, &mp3_floats(&out.join("x.mp3"))) > 20.0);
        fs::remove_file(out.join("x.wav")).unwrap();
        fs::remove_file(out.join("x.mp3")).unwrap();

        folder.export(&source, choices(MainFormat::Wav24, Some(Mp3Preset::V0)));
        assert_eq!(wav_ints(&out.join("x.wav")), rounded(&samples, 8_388_608.0));
        let vbr = fs::read(out.join("x.mp3")).unwrap();
        assert!(vbr[..200].windows(4).any(|w| w == b"Xing"));
        assert!(mp3_snr(&samples, &mp3_floats(&out.join("x.mp3"))) > 20.0);
        fs::remove_file(out.join("x.wav")).unwrap();
        fs::remove_file(out.join("x.mp3")).unwrap();

        folder.export(&source, choices(MainFormat::Wav32Float, None));
        let floats = wav_floats(&out.join("x.wav"));
        assert_eq!(floats.len(), samples.len());
        assert!(
            floats
                .iter()
                .zip(&samples)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );

        folder.export(&source, choices(MainFormat::Flac, None));
        assert_eq!(
            flac_ints(&out.join("x.flac")),
            rounded(&samples, 8_388_608.0)
        );
    }
}

#[test]
fn flac_stream_info_is_complete() {
    for frames in [1, 100, 4096, 2 * 4096 + 5] {
        let folder = Folder::new();
        let samples = chirp(48_000, frames);
        let source = folder.take(48_000, 2, &samples);
        folder.export(&source, choices(MainFormat::Flac, None));

        let path = folder.out().join("x.flac");
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], b"fLaC\x80\x00\x00\x22");
        let number = |range: std::ops::Range<usize>| {
            bytes[range]
                .iter()
                .fold(0_u64, |n, &b| n << 8 | u64::from(b))
        };
        assert_eq!((number(8..10), number(10..12)), (4096, 4096));
        let (low, high) = (number(12..15), number(15..18));
        assert!(low > 0 && low <= high);
        assert_eq!(number(18..26) & ((1 << 36) - 1), frames as u64);

        let ints = rounded(&samples, 8_388_608.0);
        let mut context = Context::new(24, 2);
        context.fill_interleaved(&ints).unwrap();
        assert_eq!(bytes[26..42], context.md5_digest());
        assert_eq!(flac_ints(&path), ints);
    }
}

#[test]
fn stems_share_the_trim_and_a_mic_intro_stays() {
    let folder = Folder::new();
    let rate = 48_000_usize;
    let mut samples = vec![0.0_f32; 5 * rate * 6];
    // Mic alone from 1.0 s, then music from 2.0 s to 2.5 s.
    for frame in rate..rate + rate / 5 {
        samples[frame * 6 + 4] = 0.3;
    }
    for frame in 2 * rate..5 * rate / 2 {
        samples[frame * 6 + 2] = 0.2;
    }
    let source = folder.take(48_000, 6, &samples);
    let report = folder.export(
        &source,
        ExportChoices {
            trim_silence: true,
            ..choices(MainFormat::Wav24, None)
        },
    );
    assert_eq!(
        (report.trimmed_start, report.frames, report.trimmed_end),
        (36_000, 132_000, 72_000)
    );
    assert!(!report.silent);
    assert_eq!(
        folder.files(),
        ["x - Master.wav", "x - Mic.wav", "x - Music Only.wav"]
    );
    let stems: Vec<Stem> = report.full_quality.iter().map(|(stem, _)| *stem).collect();
    assert_eq!(stems, [Stem::Master, Stem::MusicOnly, Stem::Mic]);
    for name in folder.files() {
        assert_eq!(wav_ints(&folder.out().join(name)).len(), 132_000 * 2);
    }
    let mic = wav_ints(&folder.out().join("x - Mic.wav"));
    assert_eq!(mic[12_000 * 2 - 2], 0);
    assert_eq!(mic[12_000 * 2], rounded(&[0.3], 8_388_608.0)[0]);
}

#[test]
fn a_silent_take_is_not_trimmed() {
    let folder = Folder::new();
    let source = folder.take(48_000, 2, &vec![1e-4; 96_000]);
    let report = folder.export(
        &source,
        ExportChoices {
            trim_silence: true,
            normalize: Normalize::Off,
            ..choices(MainFormat::Wav16, None)
        },
    );
    assert!(report.silent);
    assert_eq!((report.frames, report.trimmed_start), (48_000, 0));
    // The file has the whole length, not nothing.
    assert_eq!(wav_ints(&folder.out().join("x.wav")).len(), 96_000);
}

#[test]
fn normalize_reaches_its_target() {
    let folder = Folder::new();
    let source = folder.take(44_100, 2, &chirp(44_100, 22_050));
    let report = folder.export(
        &source,
        ExportChoices {
            normalize: Normalize::Minus1,
            ..choices(MainFormat::Wav32Float, None)
        },
    );
    let got = peak(&wav_floats(&folder.out().join("x.wav")));
    assert!((got - 10f32.powf(-0.05)).abs() < 1e-5);
    assert_eq!(report.master_gain_db, None);
}

#[test]
fn loud_stems_do_not_clip_and_keep_their_balance() {
    let folder = Folder::new();
    let samples = stems(44_100, 44_100, [1.4, 1.5, 0.75]);
    let source = folder.take(44_100, 6, &samples);
    let report = folder.export(
        &source,
        choices(MainFormat::Wav16, Some(Mp3Preset::Kbps320)),
    );
    assert!((report.master_gain_db.unwrap() + 2.92).abs() < 0.02);
    assert!((report.stem_gain_db.unwrap() + 3.52).abs() < 0.02);
    assert!(report.mp3_gain_db.unwrap() <= report.stem_gain_db.unwrap());

    let wav = |name: &str| wav_ints(&folder.out().join(name)).into_iter();
    let music = wav("x - Music Only.wav").map(i32::abs).max().unwrap();
    let mic = wav("x - Mic.wav").map(i32::abs).max().unwrap();
    // Just below full scale, not clamped to it.
    assert!((32_760..=32_767).contains(&music));
    assert!((f64::from(music) / f64::from(mic) - 2.0).abs() < 0.01);

    let mp3 = |name: &str| peak(&mp3_floats(&folder.out().join(name)));
    for name in ["x - Master.mp3", "x - Music Only.mp3", "x - Mic.mp3"] {
        assert!(mp3(name) <= 1.0, "{name}");
    }
    let ratio = mp3("x - Music Only.mp3") / mp3("x - Mic.mp3");
    assert!((ratio - 2.0).abs() < 0.1, "{ratio}");

    // Float keeps every sample, whatever its level.
    let float_folder = Folder::new();
    let report = float_folder.export(&source, choices(MainFormat::Wav32Float, None));
    assert_eq!((report.master_gain_db, report.stem_gain_db), (None, None));
    let master: Vec<f32> = samples
        .chunks(6)
        .flat_map(|frame| [frame[0], frame[1]])
        .collect();
    assert_eq!(
        wav_floats(&float_folder.out().join("x - Master.wav")),
        master
    );
}

#[test]
fn an_mp3_of_a_clipped_signal_decodes_within_full_scale() {
    let folder = Folder::new();
    let samples: Vec<f32> = chirp(48_000, 48_000)
        .iter()
        .map(|v| (v * 8.0).clamp(-1.0, 1.0))
        .collect();
    let source = folder.take(48_000, 2, &samples);
    let report = folder.export(&source, choices(MainFormat::Off, Some(Mp3Preset::Kbps320)));
    assert!(peak(&mp3_floats(&folder.out().join("x.mp3"))) <= 1.0);
    assert!(report.mp3_gain_db.unwrap() < 0.0);
}

#[test]
fn cancel_and_failures_leave_nothing_behind() {
    let folder = Folder::new();
    let source = folder.take(48_000, 2, &chirp(48_000, 96_000));
    let before = fs::read(&source.path).unwrap();
    let both = || choices(MainFormat::Wav24, Some(Mp3Preset::Kbps320));

    let control = ExportControl::new();
    control.cancel_at.store(500, Ordering::Relaxed);
    let result = export(&source, &folder.request(both()), &control);
    assert_eq!(result.unwrap_err(), ExportError::Cancelled);
    assert!(folder.files().is_empty());

    // A folder has the name of the second file, so its rename fails after the first one.
    fs::create_dir(folder.out().join("x.mp3")).unwrap();
    let mut request = folder.request(both());
    request.replace = true;
    let result = export(&source, &request, &ExportControl::new());
    assert!(matches!(result, Err(ExportError::Failed(_))));
    assert_eq!(folder.files(), ["x.mp3"]);
    fs::remove_dir(folder.out().join("x.mp3")).unwrap();

    fs::write(folder.out().join("x.wav"), b"mine").unwrap();
    let result = export(&source, &folder.request(both()), &ExportControl::new());
    assert_eq!(
        result.unwrap_err(),
        ExportError::Exists(vec![folder.out().join("x.wav")])
    );
    assert_eq!(fs::read(folder.out().join("x.wav")).unwrap(), b"mine");
    assert_eq!(folder.files(), ["x.wav"]);
    assert_eq!(unused_name(&folder.request(both()), 2), "x (2)");

    let mut request = folder.request(both());
    request.folder = folder.0.join("missing");
    let result = export(&source, &request, &ExportControl::new());
    assert!(matches!(result, Err(ExportError::Failed(_))));
    assert_eq!(fs::read(&source.path).unwrap(), before);
}

#[test]
fn tracklist_files_go_with_the_audio() {
    let folder = Folder::new();
    let source = folder.take(48_000, 2, &chirp(48_000, 4800));
    let mut request = folder.request(ExportChoices {
        tracklist: TracklistFiles {
            cue: true,
            txt: true,
            json: true,
        },
        ..choices(MainFormat::Flac, None)
    });
    request.name = "Set 1.2".into();
    let planned = planned_files(&request, 2);
    let control = ExportControl::gentle();
    assert_eq!(control.file_stage(0), FileStage::Waiting);
    let report = export(&source, &request, &control).unwrap();
    assert_eq!(control.file_stage(0), FileStage::Checked);
    assert_eq!(report.files, planned);
    assert_eq!(
        folder.files(),
        ["Set 1.2.cue", "Set 1.2.flac", "Set 1.2.json", "Set 1.2.txt"]
    );
    let cue = fs::read_to_string(folder.out().join("Set 1.2.cue")).unwrap();
    assert!(cue.starts_with('\u{feff}'));
    assert!(cue.contains("FILE \"Set 1.2.flac\" WAVE"));
}

#[test]
fn mp3_is_refused_before_any_file_at_other_rates() {
    let folder = Folder::new();
    let source = folder.take(96_000, 2, &chirp(96_000, 960));
    let request = folder.request(choices(MainFormat::Wav24, Some(Mp3Preset::V0)));
    let result = export(&source, &request, &ExportControl::new());
    assert_eq!(
        result.unwrap_err(),
        ExportError::Failed(
            "MP3 supports 32, 44.1 and 48 kHz. This recording is 96 kHz. Choose WAV or FLAC."
                .into()
        )
    );
    assert!(folder.files().is_empty());
}

#[test]
fn wav_becomes_rf64_above_four_gigabytes() {
    let frames = 800_000_000_u64;
    let data = frames * 6;
    let head = wave::header(Depth::Int24, 48_000, frames);
    let u64_at = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().unwrap());
    assert_eq!(&head[..4], b"RF64");
    assert_eq!(head[4..8], [0xFF; 4]);
    assert_eq!(&head[12..16], b"ds64");
    assert_eq!(u64_at(20), head.len() as u64 - 8 + data);
    assert_eq!(u64_at(28), data);
    assert_eq!(u64_at(36), frames);
    assert_eq!(head[head.len() - 4..], [0xFF; 4]);

    let small = wave::header(Depth::Int24, 48_000, 10);
    assert_eq!(&small[..4], b"RIFF");
    assert_eq!(small.len(), 44);
}

#[test]
fn names_are_safe_on_every_system() {
    assert_eq!(files::clean_name("CON"), "_CON");
    assert_eq!(files::clean_name("lpt1.mix"), "_lpt1.mix");
    assert_eq!(files::clean_name("Dub: a/b. . "), "Dub_ a_b");
    assert_eq!(files::clean_name(" .. "), "SLKTR recording");
    assert_eq!(files::clean_name("Séance 1.2"), "Séance 1.2");
}

std::thread_local! {
    /// How the fake encoder behaves for the test on this thread.
    static FAKE: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
}
const FAKE_MODE: &str = "SLKTR_FAKE_ENCODER";

/// This test program stands in for LAME and FFmpeg, so that no test needs the real ones. Nothing
/// else uses this path, and every other path starts as it is.
pub(super) fn fake_command(program: &Path) -> Option<std::process::Command> {
    let this = std::env::current_exe().ok()?;
    if program != this || FAKE.get().is_empty() {
        return None;
    }
    let mut command = std::process::Command::new(this);
    command.env(FAKE_MODE, FAKE.get()).args([
        "--nocapture",
        "--ignored",
        "--exact",
        "recording::export::tests::fake_encoder",
        // What follows only names tests that do not exist.
        "--",
    ]);
    Some(command)
}

#[test]
#[ignore = "only the tests of external encoders start it"]
fn fake_encoder() {
    use std::io::Read;
    let Ok(mode) = std::env::var(FAKE_MODE) else {
        return;
    };
    let words: Vec<String> = std::env::args().skip_while(|word| word != "--").collect();
    let is = |word: &str| words.iter().any(|other| other == word);
    if is("--version") {
        println!("LAME 64bits version 3.100 (fake)");
        return;
    }
    if is("-encoders") {
        println!("Encoders:\n A....D libmp3lame");
        return;
    }
    let after = |word: &str| {
        let at = words.iter().position(|other| other == word)?;
        words.get(at + 1).cloned()
    };
    let rate = after("-ar").map_or_else(
        || (after("-s").unwrap().parse::<f64>().unwrap() * 1000.0).round() as u32,
        |rate| rate.parse().unwrap(),
    );
    let target = words.last().unwrap();
    let target = target.strip_prefix("file:").unwrap_or(target);
    let mut input = std::io::stdin().lock();
    let mut bytes = Vec::new();
    match &*mode {
        "hangs" => loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
        },
        "stops" => {
            input.take(20_000).read_to_end(&mut bytes).unwrap();
            fs::write(target, "half a file").unwrap();
            std::process::exit(1);
        }
        _ => {
            input.read_to_end(&mut bytes).unwrap();
        }
    }
    if mode == "garbage" {
        fs::write(target, "not an MP3").unwrap();
        return;
    }
    let sound: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| (f64::from(i32::from_le_bytes(*b)) / 2_147_483_648.0) as f32)
        .collect();
    let mut encoder = rusty_mp3::Mp3Encoder::new(rusty_mp3::Mp3EncoderConfig {
        // Not a rate that SLKTR offers, so a test can tell who made the file.
        bitrate_kbps: 256,
        vbr_quality: None,
    });
    encoder.push_pcm_f32(&sound, 2, rate).unwrap();
    encoder.finish();
    let mut made = Vec::new();
    while let Ok(packet) = encoder.next_packet() {
        made.extend(packet);
    }
    fs::write(target, made).unwrap();
}

fn fake(mode: &'static str, program: Mp3Program) -> Mp3Encoder {
    FAKE.set(mode);
    let mut encoder = Mp3Encoder {
        program,
        ..Mp3Encoder::default()
    };
    encoder.choose(std::env::current_exe().unwrap());
    encoder
}

#[test]
fn an_external_program_makes_every_mp3() {
    for (program, rate) in [(Mp3Program::Lame, 44_100), (Mp3Program::Ffmpeg, 48_000)] {
        let folder = Folder::new();
        let samples = chirp(rate, rate as usize);
        let six: Vec<f32> = samples
            .chunks(2)
            .flat_map(|pair| [pair[0], pair[1], pair[0], pair[1], pair[0], pair[1]])
            .collect();
        let source = folder.take(rate, 6, &six);
        let mut request = folder.request(choices(MainFormat::Wav24, Some(Mp3Preset::Kbps320)));
        request.encoder = fake("good", program);
        let report = export(&source, &request, &ExportControl::new()).unwrap();
        assert_eq!(report.mp3_fallback, None);
        assert_eq!(folder.files().len(), 6);
        for name in ["x - Master.mp3", "x - Music Only.mp3", "x - Mic.mp3"] {
            let path = folder.out().join(name);
            // One second at the 256 kbps of the fake.
            let size = fs::metadata(&path).unwrap().len();
            assert!((32_000..36_000).contains(&size), "{size}");
            assert!(mp3_snr(&samples, &mp3_floats(&path)) > 20.0);
        }
    }
}

#[test]
fn a_program_that_fails_leaves_the_work_to_the_built_in_encoder() {
    for mode in ["stops", "garbage", "hangs", "missing"] {
        let folder = Folder::new();
        let samples = chirp(48_000, 96_000);
        let source = folder.take(48_000, 2, &samples);
        let mut request = folder.request(choices(MainFormat::Off, Some(Mp3Preset::Kbps320)));
        request.encoder = fake(mode, Mp3Program::Lame);
        if mode == "missing" {
            request.encoder.choose(folder.0.join("no-lame"));
        }
        let control = ExportControl::new();
        let report = export(&source, &request, &control).unwrap();
        let fallback = EncoderFallback {
            program: Mp3Program::Lame,
            missing: mode == "missing",
        };
        assert_eq!(report.mp3_fallback, Some(fallback), "{mode}");
        assert_eq!(control.file_stage(0), FileStage::Checked);
        assert_eq!(folder.files(), ["x.mp3"], "{mode}");
        let path = folder.out().join("x.mp3");
        assert!(mp3_snr(&samples, &mp3_floats(&path)) > 20.0, "{mode}");
    }
}

#[test]
fn a_loud_mp3_of_a_program_is_made_again_at_a_lower_level() {
    let folder = Folder::new();
    let samples: Vec<f32> = chirp(48_000, 48_000)
        .iter()
        .map(|v| (v * 8.0).clamp(-1.0, 1.0))
        .collect();
    let source = folder.take(48_000, 2, &samples);
    let mut request = folder.request(choices(MainFormat::Off, Some(Mp3Preset::V0)));
    request.encoder = fake("good", Mp3Program::Ffmpeg);
    let report = export(&source, &request, &ExportControl::new()).unwrap();
    assert_eq!(report.mp3_fallback, None);
    assert!(report.mp3_gain_db.unwrap() < 0.0);
    assert!(peak(&mp3_floats(&folder.out().join("x.mp3"))) <= 1.0);
}

#[test]
fn cancel_stops_the_program_and_keeps_the_old_file() {
    let folder = Folder::new();
    // Much more than a pipe holds, so the export waits for a program that reads nothing.
    let source = folder.take(48_000, 2, &chirp(48_000, 480_000));
    fs::write(folder.out().join("x.mp3"), "mine").unwrap();
    let mut request = folder.request(choices(MainFormat::Off, Some(Mp3Preset::Kbps320)));
    request.replace = true;
    request.encoder = fake("hangs", Mp3Program::Lame);
    let control = ExportControl::new();
    let started = Instant::now();
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            while control.file_stage(0) != FileStage::Writing {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            control.cancel();
        });
        export(&source, &request, &control)
    });
    assert_eq!(result.unwrap_err(), ExportError::Cancelled);
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    assert_eq!(folder.files(), ["x.mp3"]);
    assert_eq!(fs::read(folder.out().join("x.mp3")).unwrap(), b"mine");
}

/// `SLKTR_REAL_ENCODER=lame` or `ffmpeg` tries the program that is on this computer, or the one at
/// `SLKTR_REAL_ENCODER_FILE`.
#[test]
#[ignore = "needs a real program"]
fn a_real_program_makes_good_files() {
    let mut encoder = Mp3Encoder {
        program: match std::env::var("SLKTR_REAL_ENCODER").as_deref() {
            Ok("lame") => Mp3Program::Lame,
            Ok("ffmpeg") => Mp3Program::Ffmpeg,
            _ => return,
        },
        ..Mp3Encoder::default()
    };
    if let Some(file) = std::env::var_os("SLKTR_REAL_ENCODER_FILE") {
        encoder.choose(file.into());
    }
    println!("{:?}", encoder.find());
    assert!(matches!(encoder.find(), Some(EncoderState::Ready(_))));
    let make = |source: &TakeSource, folder: &Folder, preset| {
        let mut request = folder.request(choices(MainFormat::Off, Some(preset)));
        request.name = "Séance 1.2 %d".into();
        request.encoder = encoder.clone();
        let report = export(source, &request, &ExportControl::new()).unwrap();
        assert_eq!(report.mp3_fallback, None);
        report
    };
    for rate in [32_000, 44_100, 48_000] {
        for preset in [Mp3Preset::Kbps320, Mp3Preset::V0] {
            let folder = Folder::new();
            let samples = hard_music(rate);
            let source = folder.take(rate, 2, &samples);
            let report = make(&source, &folder, preset);
            let path = &report.files[0];
            let bytes = fs::read(path).unwrap();
            let tag: &[u8] = match preset {
                Mp3Preset::Kbps320 => b"Info",
                Mp3Preset::V0 => b"Xing",
            };
            assert!(bytes[..200].windows(4).any(|word| word == tag));
            let mut decoder = rusty_mp3::Mp3Decoder::new();
            decoder.push(&bytes);
            let frame = decoder.next_frame().unwrap();
            assert_eq!((frame.sample_rate, frame.channels), (rate, 2));
            let sound = mp3_floats(path);
            let noise = mp3_snr(&samples, &sound);
            assert!(noise > 20.0, "{noise}");
            println!(
                "{rate} {preset:?}: {:.2} s, {:.0} kbit/s, signal to noise {noise:.1} dB, gain {:?}",
                sound.len() as f64 / 2.0 / f64::from(rate),
                bytes.len() as f64 * 8.0 / 30.0 / 1_000.0,
                report.mp3_gain_db
            );

            // Left and right are very different here, so swapped sides cannot pass.
            let folder = Folder::new();
            let samples = chirp(rate, rate as usize);
            let report = make(&folder.take(rate, 2, &samples), &folder, preset);
            let sound = mp3_floats(&report.files[0]);
            let swapped: Vec<f32> = samples.chunks(2).flat_map(|p| [p[1], p[0]]).collect();
            assert!(mp3_snr(&samples, &sound) > 20.0);
            assert!(mp3_snr(&swapped, &sound) < 3.0);
        }
    }

    // A level that clips is lowered.
    let folder = Folder::new();
    let loud: Vec<f32> = chirp(48_000, 48_000)
        .iter()
        .map(|v| (v * 8.0).clamp(-1.0, 1.0))
        .collect();
    let report = make(&folder.take(48_000, 2, &loud), &folder, Mp3Preset::V0);
    println!("loud: gain {:?}", report.mp3_gain_db);
    assert!(peak(&mp3_floats(&report.files[0])) <= 1.0);

    // Cancel in the middle of ten minutes.
    let folder = Folder::new();
    let source = music_take(&folder);
    let mut request = folder.request(choices(MainFormat::Off, Some(Mp3Preset::Kbps320)));
    request.encoder = encoder;
    let control = ExportControl::new();
    control.cancel_at.store(300, Ordering::Relaxed);
    let started = Instant::now();
    let result = export(&source, &request, &control);
    assert_eq!(result.unwrap_err(), ExportError::Cancelled);
    assert_eq!(control.stage(), ExportStage::Writing);
    assert!(folder.files().is_empty());
    println!("cancelled after {:?}, nothing left", started.elapsed());
}

/// Writes 10 minutes of kick, bass, chords and hiss without holding them in memory.
fn music_take(folder: &Folder) -> TakeSource {
    let rate = 48_000_u32;
    let frames = u64::from(rate) * 600;
    let path = folder.0.join("long.raw");
    let mut out = BufWriter::new(File::create(&path).unwrap());
    out.write_all(&[0; HEAD]).unwrap();
    let mut noise = 0x2545_F491_u32;
    for frame in 0..frames {
        let t = frame as f64 / f64::from(rate);
        let beat = t * 2.0;
        let kick = (TAU * 55.0 * t).sin() * (-8.0 * beat.fract()).exp();
        let bass = (TAU * 82.4 * t).sin() * 0.5;
        let chord = [329.6, 392.0, 493.9]
            .iter()
            .map(|pitch| (TAU * pitch * t).sin())
            .sum::<f64>()
            * (-3.0 * (beat + 0.5).fract()).exp();
        for channel in 0..2 {
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let hiss = f64::from(noise) / f64::from(u32::MAX) - 0.5;
            let wide = chord * (0.08 + 0.02 * f64::from(channel));
            let value = (0.4 * kick + 0.2 * bass + wide + 0.03 * hiss) as f32;
            out.write_all(&value.to_le_bytes()).unwrap();
        }
    }
    out.flush().unwrap();
    TakeSource {
        path,
        format: TakeFormat {
            sample_rate: rate,
            channels: 2,
        },
        data_offset: HEAD as u64,
        frames,
        log: TakeLog::default(),
    }
}

#[test]
#[ignore = "a measurement, not a check"]
fn measure_export_speed() {
    let folder = Folder::new();
    let source = music_take(&folder);
    for (label, wanted) in [
        ("WAV24", choices(MainFormat::Wav24, None)),
        ("FLAC", choices(MainFormat::Flac, None)),
        (
            "MP3 320",
            choices(MainFormat::Off, Some(Mp3Preset::Kbps320)),
        ),
        ("MP3 V0", choices(MainFormat::Off, Some(Mp3Preset::V0))),
    ] {
        let started = Instant::now();
        let mut request = folder.request(wanted);
        request.name = label.into();
        export(&source, &request, &ExportControl::new()).unwrap();
        let seconds = started.elapsed().as_secs_f64();
        println!("{label}: {seconds:.1} s, {:.0}x real time", 600.0 / seconds);
    }
}

/// 30 seconds with what is hard for MP3: sharp drums and hats on silence, a sub bass that slides,
/// and chords that differ left and right.
fn hard_music(rate: u32) -> Vec<f32> {
    let mut noise = 0x2545_F491_u32;
    let mut hiss = move || {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        f64::from(noise) / f64::from(u32::MAX) * 2.0 - 1.0
    };
    let mut sub = 0.0;
    let mut samples = Vec::new();
    for frame in 0..rate as usize * 30 {
        let t = frame as f64 / f64::from(rate);
        let beat = t * 2.4;
        let part = beat.fract() / 2.4;
        sub += (45.0 + 15.0 * (TAU * 0.13 * t).sin()) / f64::from(rate);
        // The drums play alone for the first of every four bars.
        let alone = ((beat / 4.0) as u64).is_multiple_of(4);
        let low = if alone { 0.0 } else { 0.22 * (TAU * sub).sin() };
        let kick = 0.3
            * (TAU * (50.0 * part + 6.0 * (1.0 - (-40.0 * part).exp()))).sin()
            * (-14.0 * part).exp();
        let clap = if beat as u64 % 2 == 1 { 0.18 } else { 0.0 } * (-28.0 * part).exp();
        let hat = 0.10 * (-90.0 * ((beat * 4.0).fract() / 9.6)).exp();
        for side in 0..2 {
            let shift = 1.0 + 0.004 * f64::from(side);
            let chord: f64 = [220.0, 277.2, 329.6, 440.0, 1_318.5]
                .iter()
                .zip([0.0, 1.3, 2.1, 0.7, 2.9])
                .map(|(pitch, phase)| {
                    let phase = phase * f64::from(side);
                    // Every tone has overtones, as a saw wave has.
                    (1..12)
                        .map(|n| {
                            (TAU * pitch * shift * t * f64::from(n) + phase).sin() / f64::from(n)
                        })
                        .sum::<f64>()
                })
                .sum();
            let chord = if alone { 0.0 } else { 0.022 * chord };
            samples.push((low + kick + chord + (clap + hat) * hiss()) as f32);
        }
    }
    samples
}

/// Keeps its files in `SLKTR_EXPORT_KEEP` when that is set, to compare them with another encoder
/// or by ear.
#[test]
#[ignore = "a measurement, not a check"]
fn measure_mp3_quality() {
    let folder = Folder::new();
    let samples = hard_music(48_000);
    println!("peak {:.2}", peak(&samples));
    let source = folder.take(48_000, 2, &samples);
    for (label, wanted) in [
        ("source", choices(MainFormat::Wav32Float, None)),
        ("320", choices(MainFormat::Off, Some(Mp3Preset::Kbps320))),
        ("v0", choices(MainFormat::Off, Some(Mp3Preset::V0))),
    ] {
        let mut request = folder.request(wanted);
        request.name = label.into();
        let report = export(&source, &request, &ExportControl::new()).unwrap();
        let path = &report.files[0];
        if label != "source" {
            let bits = fs::metadata(path).unwrap().len() as f64 * 8.0;
            println!(
                "{label}: {:.0} kbit/s, signal to noise {:.1} dB, gain {:?}",
                bits / 30.0 / 1_000.0,
                mp3_snr(&samples, &mp3_floats(path)),
                report.mp3_gain_db
            );
        }
        if let Some(keep) = std::env::var_os("SLKTR_EXPORT_KEEP") {
            fs::copy(path, Path::new(&keep).join(path.file_name().unwrap())).unwrap();
        }
    }
}

/// Three hours and eight minutes, more than 4 GB, as every kind of file. It needs 9 GB of space.
/// `scripts/verify.ps1 -Package slktr-core -Filter measure_an_export_past_four_gigabytes -Measure`
#[test]
#[ignore = "needs 9 GB and some minutes, run it with -Measure"]
fn measure_an_export_past_four_gigabytes() {
    let folder = Folder::new();
    let mut source = folder.take(48_000, 2, &[0.0; 2]);
    let frames = (1_u64 << 29) + 4_800_000;
    // Silence with a second of tone every ten minutes and at the end.
    let tone: Vec<u8> = (0..48_000)
        .flat_map(|n| {
            let sample = (0.5 * (TAU * 440.0 * f64::from(n) / 48_000.0).sin()) as f32;
            [sample, -sample]
        })
        .flat_map(f32::to_le_bytes)
        .collect();
    {
        use std::io::{Seek, SeekFrom};
        let mut file = File::options().write(true).open(&source.path).unwrap();
        let starts = (0..frames - 48_000).step_by(48_000 * 600);
        for start in starts.chain([frames - 48_000]) {
            file.seek(SeekFrom::Start(HEAD as u64 + start * 8)).unwrap();
            file.write_all(&tone).unwrap();
        }
    }
    source.frames = frames;
    for (label, wanted) in [
        ("WAV float", choices(MainFormat::Wav32Float, None)),
        ("FLAC", choices(MainFormat::Flac, None)),
        ("MP3 V0", choices(MainFormat::Off, Some(Mp3Preset::V0))),
    ] {
        let started = Instant::now();
        let mut request = folder.request(wanted);
        request.name = label.into();
        // The export reads each file back and compares its length.
        let report = export(&source, &request, &ExportControl::new()).unwrap();
        let size = fs::metadata(&report.files[0]).unwrap().len();
        println!(
            "{label}: {:.0} s, {size} bytes",
            started.elapsed().as_secs_f64()
        );
        if label == "WAV float" {
            use std::io::{Read, Seek, SeekFrom};
            let mut file = File::open(&report.files[0]).unwrap();
            let info = crate::recording::wav::read_header(&mut file).unwrap();
            assert!(info.rf64);
            assert_eq!(info.data_bytes, frames * 8);
            file.seek(SeekFrom::Start(info.data_offset + (frames - 48_000) * 8))
                .unwrap();
            let mut end = Vec::new();
            file.read_to_end(&mut end).unwrap();
            assert!(end == tone, "the last second");
        }
        fs::remove_file(&report.files[0]).unwrap();
    }
}
