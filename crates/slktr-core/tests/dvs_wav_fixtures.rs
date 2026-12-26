//! Optional harness for recorded real-vinyl DVS fixtures.
//!
//! These tests are ignored by default because they need WAV recordings that are not shipped in
//! the repository. Point `SLKTR_DVS_FIXTURE_DIR` at a folder that holds them (or place them in
//! `target/dvs-fixtures/`), then run:
//!
//! ```text
//! cargo test -p slktr-core --test dvs_wav_fixtures -- --ignored --nocapture
//! ```
//!
//! Expected files: `clean_playback.wav`, `scratch.wav`, `needle_drop.wav`, `worn_noisy.wav`
//! (stereo 44.1/48/88.2/96 kHz PCM or 32-bit float WAV).

#![forbid(unsafe_code)]

use slktr_core::audio::deck::DeckDrive;
use slktr_core::audio::dvs::{
    DvsBlock, DvsDeckSettings, DvsDecoder, DvsDriveAction, DvsMachine, DvsMachineState, DvsMode,
    DvsStepInput, LfsrTable, LockState, PhonoEq, TimecodeId,
};
use std::path::{Path, PathBuf};

/// The DVS state machine measures block lengths in 48 kHz engine frames.
const ENGINE_RATE: u32 = 48_000;
/// Analysis block length. 10 ms is one typical audio callback and divides every allowed rate.
const BLOCK_MS: u32 = 10;
/// Rates the harness accepts. 44.1 and 48 kHz are the documented targets.
const ACCEPTED_RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];

// ── Fixture location and settings ──────────────────────────────────────────────────────────

fn fixture_dir() -> PathBuf {
    match std::env::var_os("SLKTR_DVS_FIXTURE_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("dvs-fixtures"),
    }
}

fn env_trimmed(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn timecode_id() -> TimecodeId {
    let Some(value) = env_trimmed("SLKTR_DVS_FORMAT") else {
        return TimecodeId::SeratoVinylA;
    };
    match value.to_ascii_lowercase().replace(['-', ' '], "_").as_str() {
        "serato_vinyl_a" | "serato_a" | "serato" => TimecodeId::SeratoVinylA,
        "serato_vinyl_b" | "serato_b" => TimecodeId::SeratoVinylB,
        "serato_cd" => TimecodeId::SeratoCd,
        "traktor_vinyl_a" | "traktor_a" => TimecodeId::TraktorVinylA,
        "traktor_vinyl_b" | "traktor_b" => TimecodeId::TraktorVinylB,
        "traktor_mk2" => TimecodeId::TraktorMk2,
        "mixvibes_vinyl" | "mixvibes" => TimecodeId::MixvibesVinyl,
        other => panic!(
            "SLKTR_DVS_FORMAT={other:?} is not a known timecode format; use serato_vinyl_a \
             (default), serato_vinyl_b, serato_cd, traktor_vinyl_a, traktor_vinyl_b or \
             mixvibes_vinyl"
        ),
    }
}

/// Deck settings for a fixture run, with optional environment overrides so phono-level,
/// software-RIAA or swapped-channel recordings work without editing the test.
fn base_settings(mode: DvsMode) -> DvsDeckSettings {
    let mut settings = DvsDeckSettings {
        mode,
        format: timecode_id(),
        ..DvsDeckSettings::default()
    };
    if let Some(value) = env_trimmed("SLKTR_DVS_PHONO") {
        settings.riaa = match value.to_ascii_lowercase().as_str() {
            "line" => PhonoEq::Line,
            "riaa" | "riia" | "phono" => PhonoEq::Riaa,
            other => {
                panic!("SLKTR_DVS_PHONO={other:?} is not valid; use 'line' (default) or 'riaa'")
            }
        };
    }
    if let Some(value) = env_trimmed("SLKTR_DVS_GAIN_DB") {
        let db: f32 = value
            .parse()
            .unwrap_or_else(|_| panic!("SLKTR_DVS_GAIN_DB={value:?} is not a number"));
        settings.set_input_gain_db(db);
    }
    if let Some(value) = env_trimmed("SLKTR_DVS_SWAP_CHANNELS") {
        settings.swap_channels = match value.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => true,
            "0" | "false" | "no" | "off" => false,
            other => panic!("SLKTR_DVS_SWAP_CHANNELS={other:?} must be 1/0 or true/false"),
        };
    }
    settings
}

// ── WAV loading ─────────────────────────────────────────────────────────────────────────────

struct Fixture {
    path: PathBuf,
    sample_rate: u32,
    bits_per_sample: u16,
    float: bool,
    duration_seconds: f64,
    frames: usize,
    /// Interleaved stereo samples, normalised to -1.0..=1.0.
    samples: Vec<f32>,
}

const README_HINT: &str = "Expected a stereo 44.1/48/88.2/96 kHz PCM or 32-bit float WAV fixture.";

/// Loads `name` from the fixture folder. A missing file prints a clear skip message and returns
/// `None`, so running the ignored tests without recordings passes with guidance instead of
/// failing. A file that exists but has the wrong format fails with a clear hint.
fn load_fixture(name: &str) -> Option<Fixture> {
    let path = fixture_dir().join(name);
    if !path.is_file() {
        eprintln!(
            "SKIP {name}: no fixture at {}.\n  Set SLKTR_DVS_FIXTURE_DIR to the folder that \
             holds your recorded control-vinyl WAV fixtures.",
            path.display()
        );
        return None;
    }
    let mut reader = hound::WavReader::open(&path).unwrap_or_else(|error| {
        panic!(
            "cannot open fixture {}: {error}. {README_HINT}",
            path.display()
        )
    });
    let spec = reader.spec();
    assert_eq!(
        spec.channels,
        2,
        "fixture {} has {} channel(s); DVS captures must be stereo. {README_HINT}",
        path.display(),
        spec.channels
    );
    assert!(
        ACCEPTED_RATES.contains(&spec.sample_rate),
        "fixture {} is {} Hz; record at 44.1 or 48 kHz (88.2 or 96 kHz also works). {README_HINT}",
        path.display(),
        spec.sample_rate
    );
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .map(|sample| {
                sample.unwrap_or_else(|error| {
                    panic!(
                        "cannot read samples from {}: {error}. {README_HINT}",
                        path.display()
                    )
                })
            })
            .collect(),
        hound::SampleFormat::Int => {
            assert!(
                (8..=32).contains(&spec.bits_per_sample),
                "fixture {} is {}-bit PCM; use 16-bit or 24-bit PCM or 32-bit float. {README_HINT}",
                path.display(),
                spec.bits_per_sample
            );
            let scale = 1.0 / (1_u64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|sample| {
                    sample.unwrap_or_else(|error| {
                        panic!(
                            "cannot read samples from {}: {error}. {README_HINT}",
                            path.display()
                        )
                    }) as f32
                        * scale
                })
                .collect()
        }
    };
    assert_eq!(
        samples.len() % 2,
        0,
        "fixture {} ends with half a stereo frame. {README_HINT}",
        path.display()
    );
    let frames = samples.len() / 2;
    assert!(
        frames > 0,
        "fixture {} contains no audio frames. {README_HINT}",
        path.display()
    );
    let fixture = Fixture {
        path,
        sample_rate: spec.sample_rate,
        bits_per_sample: spec.bits_per_sample,
        float: spec.sample_format == hound::SampleFormat::Float,
        duration_seconds: frames as f64 / f64::from(spec.sample_rate),
        frames,
        samples,
    };
    eprintln!(
        "Loaded {}: {} Hz, stereo, {}-bit {}, {:.2} s",
        fixture.path.display(),
        fixture.sample_rate,
        fixture.bits_per_sample,
        if fixture.float { "float" } else { "PCM" },
        fixture.duration_seconds
    );
    Some(fixture)
}

// ── Decoder + machine run ───────────────────────────────────────────────────────────────────

struct BlockOutcome {
    start_seconds: f64,
    dvs: DvsBlock,
    action: DvsDriveAction,
    /// Simulated deck playhead after this block, in 48 kHz track frames.
    playhead_frames: f64,
}

struct FixtureRun {
    fixture_name: String,
    blocks: Vec<BlockOutcome>,
}

/// Feeds the whole fixture through `DvsDecoder` and `DvsMachine` in 10 ms blocks, like one
/// output callback. The machine runs in the requested mode with a simulated deck playhead that
/// follows the drive rate and lands on `seek_to_frame`, so ABS tracking can be checked too.
fn run_fixture(fixture: &Fixture, settings: DvsDeckSettings) -> FixtureRun {
    let format = settings.format.format();
    let table = LfsrTable::generate(&format);
    let mut decoder = DvsDecoder::with_config(
        fixture.sample_rate,
        &format,
        table,
        settings.to_dvs_config(),
    );
    let mut machine = DvsMachine::new(settings);
    let block_frames = (fixture.sample_rate as usize * BLOCK_MS as usize) / 1_000;
    assert!(
        block_frames > 0,
        "sample rate {} is too low",
        fixture.sample_rate
    );
    // Control records encode minutes of absolute position, so make the simulated track long
    // enough that ABS never clamps the playhead at its end.
    let track_frames = u64::from(ENGINE_RATE) * 60 * 60;
    let mut playhead_frames = 0.0_f64;
    let mut blocks = Vec::with_capacity(fixture.frames.div_ceil(block_frames));
    for start in (0..fixture.frames).step_by(block_frames) {
        let end = (start + block_frames).min(fixture.frames);
        let stereo = &fixture.samples[start * 2..end * 2];
        let dvs = decoder.process_stereo_block(stereo);
        let engine_frames = (((end - start) as u64 * u64::from(ENGINE_RATE)) as f64
            / f64::from(fixture.sample_rate))
        .round() as u32;
        let action = machine.step(&DvsStepInput {
            block: Some(dvs),
            frames: engine_frames,
            playhead_frames,
            track_frames,
            internal_rate: 1.0,
        });
        if let Some(seek) = action.seek_to_frame {
            playhead_frames = seek as f64;
        }
        match action.drive {
            DeckDrive::Internal => playhead_frames += f64::from(engine_frames),
            DeckDrive::Timecode { rate } => {
                playhead_frames = (playhead_frames + f64::from(engine_frames) * rate)
                    .clamp(0.0, track_frames as f64);
            }
        }
        blocks.push(BlockOutcome {
            start_seconds: start as f64 / f64::from(fixture.sample_rate),
            dvs,
            action,
            playhead_frames,
        });
    }
    FixtureRun {
        fixture_name: fixture
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("fixture")
            .to_owned(),
        blocks,
    }
}

fn assert_block_finite(block: &DvsBlock, context: &str) {
    let finite = block.velocity.is_finite()
        && block.position_seconds.is_none_or(f64::is_finite)
        && block.confidence.is_finite()
        && block.signal_quality.is_finite()
        && block.phase_radians.is_finite()
        && block.phase_error.is_finite()
        && block.level_db.iter().all(|level| level.is_finite());
    assert!(
        finite,
        "{context}: decoder produced a non-finite value: {block:?}"
    );
    assert!(
        (0.0..=1.0).contains(&block.confidence) && (0.0..=1.0).contains(&block.signal_quality),
        "{context}: confidence or quality outside 0..=1: {block:?}"
    );
    assert!(
        block.velocity.abs() <= 100.0,
        "{context}: implausible velocity {}: {block:?}",
        block.velocity
    );
}

fn assert_action_finite(action: &DvsDriveAction, context: &str) {
    if let DeckDrive::Timecode { rate } = action.drive {
        assert!(rate.is_finite(), "{context}: non-finite drive rate {rate}");
        assert!(
            rate.abs() <= 16.5,
            "{context}: drive rate {rate} outside the machine limit"
        );
    }
    if let Some(rate) = action.fallback_rate {
        assert!(
            rate.is_finite(),
            "{context}: non-finite fallback rate {rate}"
        );
    }
}

fn assert_run_finite(run: &FixtureRun) {
    assert!(
        !run.blocks.is_empty(),
        "{}: no blocks decoded",
        run.fixture_name
    );
    for block in &run.blocks {
        let context = format!("{} at {:.2} s", run.fixture_name, block.start_seconds);
        assert_block_finite(&block.dvs, &context);
        assert_action_finite(&block.action, &context);
    }
}

fn assert_min_duration(fixture: &Fixture, minimum_seconds: f64, advice: &str) {
    assert!(
        fixture.duration_seconds >= minimum_seconds,
        "{} is only {:.2} s; record {advice}. {README_HINT}",
        fixture.path.display(),
        fixture.duration_seconds
    );
}

fn panic_without_lock(fixture: &Fixture, run: &FixtureRun, settings: &DvsDeckSettings) -> ! {
    let best_confidence = run
        .blocks
        .iter()
        .map(|block| block.dvs.confidence)
        .fold(0.0_f32, f32::max);
    panic!(
        "{} never locked (best PLL confidence {best_confidence:.2}). Check SLKTR_DVS_FORMAT \
         (now {:?}), the input level and SLKTR_DVS_PHONO / SLKTR_DVS_GAIN_DB. {README_HINT}",
        fixture.path.display(),
        settings.format
    );
}

// ── Ignored fixture tests ───────────────────────────────────────────────────────────────────

#[test]
#[ignore = "needs clean_playback.wav in SLKTR_DVS_FIXTURE_DIR"]
fn clean_playback_locks_and_tracks_nominal_pitch() {
    let Some(fixture) = load_fixture("clean_playback.wav") else {
        return;
    };
    let settings = base_settings(DvsMode::Abs);
    let run = run_fixture(&fixture, settings);
    assert_run_finite(&run);
    assert_min_duration(
        &fixture,
        3.0,
        "at least 5 s of steady forward playback at the record's nominal speed",
    );

    let Some(first_lock) = run
        .blocks
        .iter()
        .position(|block| block.dvs.lock == LockState::Locked)
    else {
        panic_without_lock(&fixture, &run, &settings);
    };
    let lock_seconds = run.blocks[first_lock].start_seconds;
    assert!(
        lock_seconds <= 3.0,
        "{} took {lock_seconds:.2} s to lock; clean playback should lock within 3 s. {README_HINT}",
        fixture.path.display()
    );

    // Skip the first second after lock while the PLL and bitstream settle.
    let settled: Vec<&BlockOutcome> = run
        .blocks
        .iter()
        .filter(|block| block.start_seconds >= lock_seconds + 1.0)
        .collect();
    assert!(
        settled.len() >= 20,
        "{} has too little audio after lock ({:.2} s total); record at least 5 s. {README_HINT}",
        fixture.path.display(),
        fixture.duration_seconds
    );
    let locked = settled
        .iter()
        .filter(|block| block.dvs.lock == LockState::Locked)
        .count();
    let locked_ratio = locked as f64 / settled.len() as f64;
    let mean_velocity =
        settled.iter().map(|block| block.dvs.velocity).sum::<f64>() / settled.len() as f64;
    let accurate = settled
        .iter()
        .filter(|block| (block.dvs.velocity - 1.0).abs() <= 0.05)
        .count();
    let mean_confidence = settled
        .iter()
        .map(|block| f64::from(block.dvs.confidence))
        .sum::<f64>()
        / settled.len() as f64;
    let mean_quality = settled
        .iter()
        .map(|block| f64::from(block.dvs.signal_quality))
        .sum::<f64>()
        / settled.len() as f64;
    println!(
        "{}: locked after {lock_seconds:.2} s, {:.1}% locked after settling, mean velocity \
         {mean_velocity:.4}, mean confidence {mean_confidence:.2}, mean quality {mean_quality:.2}",
        fixture.path.display(),
        locked_ratio * 100.0,
    );

    assert!(
        locked_ratio >= 0.9,
        "{}: lock held in only {:.1}% of blocks after settling; clean playback should stay \
         locked. {README_HINT}",
        fixture.path.display(),
        locked_ratio * 100.0
    );
    assert!(
        (mean_velocity - 1.0).abs() <= 0.03,
        "{}: mean velocity {mean_velocity:.4} is not nominal speed 1.0 (pitch error {:.1}%). \
         Check the turntable is at the record's nominal speed and the format matches.",
        fixture.path.display(),
        (mean_velocity - 1.0) * 100.0
    );
    assert!(
        accurate * 10 >= settled.len() * 9,
        "{}: only {accurate} of {} blocks were within 5% of nominal velocity.",
        fixture.path.display(),
        settled.len()
    );
    assert!(
        mean_confidence >= 0.5 && mean_quality >= 0.5,
        "{}: weak signal (confidence {mean_confidence:.2}, quality {mean_quality:.2}); check \
         recording gain and the RIAA setting. {README_HINT}",
        fixture.path.display()
    );

    // Decoded absolute position must advance with real time.
    let tracked: Vec<&BlockOutcome> = settled
        .iter()
        .copied()
        .filter(|block| block.dvs.lock == LockState::Locked && block.dvs.position_seconds.is_some())
        .collect();
    assert!(
        tracked.len() >= 10,
        "{}: too few locked position readings after settling. {README_HINT}",
        fixture.path.display()
    );
    let mut previous: Option<f64> = None;
    for block in &tracked {
        let position = block.dvs.position_seconds.unwrap_or_default();
        if let Some(previous) = previous {
            assert!(
                position >= previous - 0.02,
                "{}: position went backwards from {previous:.3} s to {position:.3} s at {:.2} s",
                fixture.path.display(),
                block.start_seconds
            );
        }
        previous = Some(position);
    }
    let first = tracked.first().unwrap();
    let last = tracked.last().unwrap();
    let elapsed = last.start_seconds - first.start_seconds;
    let advanced = last.dvs.position_seconds.unwrap_or_default()
        - first.dvs.position_seconds.unwrap_or_default();
    assert!(
        elapsed > 0.4 && (advanced - elapsed).abs() <= (0.05_f64).max(elapsed * 0.03),
        "{}: decoded position advanced {advanced:.3} s over {elapsed:.3} s of playback; expected \
         about 1:1.",
        fixture.path.display()
    );

    // The ABS machine follows the needle and keeps the playhead on the decoded position.
    let Some(machine_lock) = run
        .blocks
        .iter()
        .find(|block| block.action.state == DvsMachineState::Locked)
    else {
        panic!(
            "{}: ABS machine never reached Locked (final state {:?}). {README_HINT}",
            fixture.path.display(),
            run.blocks.last().unwrap().action.state
        );
    };
    assert!(
        machine_lock.start_seconds <= 3.5,
        "{}: ABS machine took {:.2} s to lock; clean playback should lock within about 3 s.",
        fixture.path.display(),
        machine_lock.start_seconds
    );
    let final_block = run.blocks.last().unwrap();
    assert_eq!(
        final_block.action.state,
        DvsMachineState::Locked,
        "{}: ABS machine lost lock on steady playback",
        fixture.path.display()
    );
    assert_eq!(
        final_block.action.effective_mode,
        DvsMode::Abs,
        "{}: ABS machine unexpectedly left ABS mode",
        fixture.path.display()
    );
    match final_block.action.drive {
        DeckDrive::Timecode { rate } => assert!(
            (rate - 1.0).abs() <= 0.05,
            "{}: ABS drive rate {rate:.3} at the end, expected near 1.0.",
            fixture.path.display()
        ),
        other => panic!(
            "{}: expected timecode drive at the end, got {other:?}",
            fixture.path.display()
        ),
    }
    let needle_frames = last.dvs.position_seconds.unwrap_or_default() * f64::from(ENGINE_RATE);
    let tracking_error_seconds =
        (final_block.playhead_frames - needle_frames).abs() / f64::from(ENGINE_RATE);
    println!(
        "{}: ABS playhead is {:.3} s from the decoded needle position at the end",
        fixture.path.display(),
        tracking_error_seconds
    );
    assert!(
        tracking_error_seconds <= 0.2,
        "{}: ABS playhead is {tracking_error_seconds:.3} s away from the decoded needle \
         position after steady playback.",
        fixture.path.display()
    );
}

#[test]
#[ignore = "needs scratch.wav in SLKTR_DVS_FIXTURE_DIR"]
fn scratch_recovers_lock_and_returns_to_nominal_speed() {
    let Some(fixture) = load_fixture("scratch.wav") else {
        return;
    };
    let settings = base_settings(DvsMode::Rel);
    let run = run_fixture(&fixture, settings);
    assert_run_finite(&run);
    assert_min_duration(
        &fixture,
        3.0,
        "about 1 s of steady playback, several back-and-forth scratches, then at least 2 s of \
         steady forward playback",
    );

    let slowest = run
        .blocks
        .iter()
        .map(|block| block.dvs.velocity)
        .fold(f64::INFINITY, f64::min);
    let fastest = run
        .blocks
        .iter()
        .map(|block| block.dvs.velocity)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        slowest < -0.1,
        "{}: no backward motion detected (velocity range {slowest:.2}..{fastest:.2}); record \
         real back-and-forth scratches. {README_HINT}",
        fixture.path.display()
    );
    assert!(
        fastest - slowest > 0.5,
        "{}: needle speed barely changed ({slowest:.2}..{fastest:.2}); record a real scratch. \
         {README_HINT}",
        fixture.path.display()
    );

    // The recording must end with steady forward playback, so the decoder and the REL machine
    // must both have recovered by the final half second.
    let tail_start = (fixture.duration_seconds - 0.5).max(0.0);
    let tail: Vec<&BlockOutcome> = run
        .blocks
        .iter()
        .filter(|block| block.start_seconds >= tail_start)
        .collect();
    assert!(
        !tail.is_empty(),
        "{}: no blocks at the end",
        fixture.path.display()
    );
    let locked_tail: Vec<&BlockOutcome> = tail
        .iter()
        .copied()
        .filter(|block| block.dvs.lock == LockState::Locked)
        .collect();
    let tail_ratio = locked_tail.len() as f64 / tail.len() as f64;
    assert!(
        tail_ratio >= 0.8,
        "{}: only {:.0}% of blocks in the final 0.5 s are locked; end the recording with at \
         least 2 s of steady forward playback after the scratch. {README_HINT}",
        fixture.path.display(),
        tail_ratio * 100.0
    );
    let mean_tail_velocity = locked_tail
        .iter()
        .map(|block| block.dvs.velocity)
        .sum::<f64>()
        / locked_tail.len() as f64;
    println!(
        "{}: velocity range {slowest:.2}..{fastest:.2}, final 0.5 s mean velocity \
         {mean_tail_velocity:.4} ({:.0}% locked)",
        fixture.path.display(),
        tail_ratio * 100.0
    );
    assert!(
        (mean_tail_velocity - 1.0).abs() <= 0.15,
        "{}: final velocity is {mean_tail_velocity:.3}, expected near 1.0 after the scratch; \
         return the record to steady forward playback at the end. {README_HINT}",
        fixture.path.display()
    );
    let final_block = run.blocks.last().unwrap();
    assert_eq!(
        final_block.action.state,
        DvsMachineState::Locked,
        "{}: REL machine did not recover to Locked after the scratch (final state {:?}). \
         {README_HINT}",
        fixture.path.display(),
        final_block.action.state
    );
    match final_block.action.drive {
        DeckDrive::Timecode { rate } => assert!(
            (rate - 1.0).abs() <= 0.25,
            "{}: REL drive rate {rate:.3} at the end, expected near 1.0 after recovery.",
            fixture.path.display()
        ),
        other => panic!(
            "{}: expected timecode drive at the end, got {other:?}",
            fixture.path.display()
        ),
    }
}

#[test]
#[ignore = "needs needle_drop.wav in SLKTR_DVS_FIXTURE_DIR"]
fn needle_drop_relocks_after_position_jump_and_abs_seeks() {
    let Some(fixture) = load_fixture("needle_drop.wav") else {
        return;
    };
    let settings = base_settings(DvsMode::Abs);
    let run = run_fixture(&fixture, settings);
    assert_run_finite(&run);
    assert_min_duration(
        &fixture,
        3.0,
        "about 1 s of steady playback, a needle lift and drop at least 5 s away, then at least \
         2 s of steady playback",
    );

    // Find consecutive locked positions where the needle jumped to another groove.
    let mut jumps = 0_usize;
    let mut last_jump_block = 0_usize;
    let mut previous: Option<(usize, f64)> = None;
    for (index, block) in run.blocks.iter().enumerate() {
        if block.dvs.lock != LockState::Locked {
            continue;
        }
        let Some(position) = block.dvs.position_seconds else {
            continue;
        };
        if let Some((previous_index, previous_position)) = previous {
            let elapsed = block.start_seconds - run.blocks[previous_index].start_seconds;
            if (position - previous_position - elapsed).abs() > 0.3 {
                jumps += 1;
                last_jump_block = index;
            }
        }
        previous = Some((index, position));
    }
    assert!(
        jumps > 0,
        "{}: no needle drop (position jump over 0.3 s) was found; lift and drop the needle at \
         least 5 s away from the first groove, then play at least 2 s. {README_HINT}",
        fixture.path.display()
    );

    // A drop to a new groove must count as a relock in the bitstream decoder.
    let relocks_before = run.blocks[..last_jump_block]
        .iter()
        .map(|block| block.dvs.relocks)
        .max()
        .unwrap_or(0);
    let relocks_after = run.blocks[last_jump_block..]
        .iter()
        .map(|block| block.dvs.relocks)
        .max()
        .unwrap_or(0);
    assert!(
        relocks_after > relocks_before,
        "{}: decoder relock counter did not advance after the needle drop ({relocks_before} -> \
         {relocks_after}). {README_HINT}",
        fixture.path.display()
    );

    // After the last drop the decoder holds lock near nominal speed for the rest of the file.
    let tail_start =
        (fixture.duration_seconds - 0.5).max(run.blocks[last_jump_block].start_seconds);
    let tail: Vec<&BlockOutcome> = run
        .blocks
        .iter()
        .filter(|block| block.start_seconds >= tail_start)
        .collect();
    assert!(
        !tail.is_empty(),
        "{}: no audio after the needle drop",
        fixture.path.display()
    );
    let locked_tail: Vec<&BlockOutcome> = tail
        .iter()
        .copied()
        .filter(|block| block.dvs.lock == LockState::Locked)
        .collect();
    let tail_ratio = locked_tail.len() as f64 / tail.len() as f64;
    assert!(
        tail_ratio >= 0.8,
        "{}: only {:.0}% of blocks in the final 0.5 s are locked; play at least 2 s steadily \
         after the last drop. {README_HINT}",
        fixture.path.display(),
        tail_ratio * 100.0
    );
    let mean_tail_velocity = locked_tail
        .iter()
        .map(|block| block.dvs.velocity)
        .sum::<f64>()
        / locked_tail.len() as f64;
    assert!(
        (mean_tail_velocity - 1.0).abs() <= 0.1,
        "{}: final velocity is {mean_tail_velocity:.3}, expected near 1.0 after the drop.",
        fixture.path.display()
    );

    // In ABS mode the machine must seek to the new groove and end with the playhead there.
    let seeks_after_jump = run.blocks[last_jump_block..]
        .iter()
        .filter(|block| block.action.seek_to_frame.is_some())
        .count();
    let final_block = run.blocks.last().unwrap();
    let last_locked_position = run
        .blocks
        .iter()
        .rev()
        .find_map(|block| {
            (block.dvs.lock == LockState::Locked)
                .then_some(block.dvs.position_seconds)
                .flatten()
        })
        .unwrap_or_default();
    let tracking_error_seconds =
        (final_block.playhead_frames - last_locked_position * f64::from(ENGINE_RATE)).abs()
            / f64::from(ENGINE_RATE);
    println!(
        "{}: {jumps} position jump(s), relocks {relocks_before} -> {relocks_after}, {seeks_after_jump} \
         ABS seek(s) after the last drop, final playhead error {tracking_error_seconds:.3} s",
        fixture.path.display()
    );
    assert!(
        seeks_after_jump > 0,
        "{}: ABS machine did not seek to the new groove after the needle drop; drop the needle \
         further away than 0.5 s. {README_HINT}",
        fixture.path.display()
    );
    assert_eq!(
        final_block.action.state,
        DvsMachineState::Locked,
        "{}: ABS machine is {:?} at the end instead of Locked. {README_HINT}",
        fixture.path.display(),
        final_block.action.state
    );
    assert!(
        tracking_error_seconds <= 0.25,
        "{}: ABS playhead ended {tracking_error_seconds:.3} s away from the new needle \
         position; play at least 2 s steadily after the drop. {README_HINT}",
        fixture.path.display()
    );
}

#[test]
#[ignore = "needs worn_noisy.wav in SLKTR_DVS_FIXTURE_DIR"]
fn worn_noisy_fixture_is_handled_gracefully() {
    let Some(fixture) = load_fixture("worn_noisy.wav") else {
        return;
    };
    let settings = base_settings(DvsMode::Rel);
    let run = run_fixture(&fixture, settings);
    assert_run_finite(&run);

    let total = run.blocks.len();
    let locked: Vec<&BlockOutcome> = run
        .blocks
        .iter()
        .filter(|block| block.dvs.lock == LockState::Locked)
        .collect();
    let lock_ratio = locked.len() as f64 / total as f64;
    let peak_velocity = run
        .blocks
        .iter()
        .map(|block| block.dvs.velocity.abs())
        .fold(0.0_f64, f64::max);
    let mean_locked_velocity = if locked.is_empty() {
        0.0
    } else {
        locked.iter().map(|block| block.dvs.velocity).sum::<f64>() / locked.len() as f64
    };
    let max_relocks = run
        .blocks
        .iter()
        .map(|block| block.dvs.relocks)
        .max()
        .unwrap_or(0);
    println!(
        "{}: {:.1}% of blocks locked, mean locked velocity {mean_locked_velocity:.4}, peak \
         |velocity| {peak_velocity:.2}, relocks {max_relocks}",
        fixture.path.display(),
        lock_ratio * 100.0
    );

    // Graceful means the decoder never goes unstable on worn or noisy grooves: every block is
    // finite (already checked), velocity stays in a plausible platter range, and the machine
    // keeps producing bounded drive actions.
    assert!(
        peak_velocity <= 20.0,
        "{}: decoder velocity ran away to {peak_velocity:.2} on worn/noisy audio.",
        fixture.path.display()
    );
    for block in &run.blocks {
        if let DeckDrive::Timecode { rate } = block.action.drive {
            assert!(
                rate.abs() <= 16.5,
                "{}: machine drive rate {rate:.2} at {:.2} s exceeded its limit.",
                fixture.path.display(),
                block.start_seconds
            );
        }
    }

    // If it locks most of the time, the record was steady and the tracked pitch should be right.
    if lock_ratio >= 0.5 {
        assert!(
            mean_locked_velocity.is_finite() && (mean_locked_velocity - 1.0).abs() <= 0.25,
            "{}: locked velocity averages {mean_locked_velocity:.3} on a steady worn record; \
             check the turntable speed and recording gain. {README_HINT}",
            fixture.path.display()
        );
    }
}
