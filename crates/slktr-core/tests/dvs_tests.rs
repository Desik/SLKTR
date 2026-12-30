//! Integration tests for the DVS timecode decoder (`slktr_core::audio::dvs`).
//!
//! Every signal is synthesised here from the published record format, so ground truth is exact.
//! Noise comes from a fixed-seed generator, so every run is identical.

#![forbid(unsafe_code)]

use slktr_core::audio::dvs::{
    DvsBlock, DvsConfig, DvsDecoder, DvsTelemetryBus, LfsrTable, LockState, PhonoEq,
    TimecodeFormat, TimecodeId,
};
use std::f64::consts::{PI, TAU};
use std::sync::{Arc, OnceLock};

const SAMPLE_RATE: u32 = 48_000;
const RATE: f64 = SAMPLE_RATE as f64;
/// 5.3 ms, a typical low-latency device buffer.
const BLOCK: usize = 256;
/// Enough groove for 48 s of the fastest (2.5 kHz) carrier.
const MAX_BITS: usize = 120_000;
/// Peak level of a `1` bit. A `0` bit is 6 dB lower.
const AMPLITUDE: f64 = 0.5;

// ── Shared helpers ────────────────────────────────────────────────────────────────────────

struct Record {
    format: TimecodeFormat,
    table: Arc<LfsrTable>,
    bits: Vec<bool>,
}

/// Tables are large, so each one is built once and shared by all tests.
fn record(id: TimecodeId) -> &'static Record {
    static RECORDS: [OnceLock<Record>; 7] = [const { OnceLock::new() }; 7];
    let slot = TimecodeId::ALL
        .iter()
        .position(|&other| other == id)
        .expect("every format is listed in TimecodeId::ALL");
    RECORDS[slot].get_or_init(|| {
        let format = id.format();
        let mut word = format.seed;
        let bits = (0..MAX_BITS.min(format.length as usize))
            .map(|_| {
                let bit = word & 1 != 0;
                word = LfsrTable::step_forward(word, format.bits, format.taps);
                bit
            })
            .collect();
        let table = LfsrTable::generate(&format);
        Record {
            format,
            table,
            bits,
        }
    })
}

fn config() -> DvsConfig {
    DvsConfig {
        lead_in_seconds: 0.0,
        ..DvsConfig::default()
    }
}

fn decoder(id: TimecodeId, config: DvsConfig) -> DvsDecoder {
    let record = record(id);
    DvsDecoder::with_config(
        SAMPLE_RATE,
        &record.format,
        Arc::clone(&record.table),
        config,
    )
}

/// A needle on a timecode record. `theta` is the absolute carrier phase since the start of side.
struct Needle {
    record: &'static Record,
    theta: f64,
    amplitude: f64,
}

impl Needle {
    fn new(id: TimecodeId, seconds: f64) -> Self {
        let mut needle = Self {
            record: record(id),
            theta: 0.0,
            amplitude: AMPLITUDE,
        };
        needle.drop_at(seconds);
        needle
    }

    fn carrier_hz(&self) -> f64 {
        f64::from(self.record.format.carrier_hz)
    }

    fn drop_at(&mut self, seconds: f64) {
        // The extra 0.3 of a cycle keeps tests from relying on a zero starting phase.
        self.theta = ((seconds * self.carrier_hz()).floor() + 0.3) * TAU;
    }

    fn seconds(&self) -> f64 {
        self.theta / TAU / self.carrier_hz()
    }

    fn frame(&mut self, velocity: f64) -> [f32; 2] {
        let index = (self.theta / TAU).floor() as usize;
        let one = *self
            .record
            .bits
            .get(index)
            .expect("test ran off the synthesised part of the record");
        let envelope = self.amplitude * if one { 1.0 } else { 0.5 };
        let (sin, cos) = self.theta.sin_cos();
        self.theta += TAU * self.carrier_hz() * velocity / RATE;
        [(envelope * cos) as f32, (envelope * sin) as f32]
    }

    fn block(&mut self, velocity: f64) -> Vec<f32> {
        self.frames(BLOCK, velocity)
    }

    fn frames(&mut self, frames: usize, velocity: f64) -> Vec<f32> {
        (0..frames).flat_map(|_| self.frame(velocity)).collect()
    }
}

/// Fixed-seed xorshift64 noise source.
struct Xorshift64(u64);

impl Xorshift64 {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Uniform in `-1.0..1.0`.
    fn bipolar(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
    }
}

fn blocks(seconds: f64) -> usize {
    (seconds * RATE / BLOCK as f64).ceil() as usize
}

fn assert_finite(block: &DvsBlock, context: &str) {
    let finite = block.velocity.is_finite()
        && block.position_seconds.is_none_or(f64::is_finite)
        && block.confidence.is_finite()
        && block.signal_quality.is_finite()
        && block.phase_radians.is_finite()
        && block.phase_error.is_finite()
        && block.level_db.iter().all(|level| level.is_finite());
    assert!(finite, "{context}: non-finite output {block:?}");
    assert!(
        (0.0..=1.0).contains(&block.confidence) && (0.0..=1.0).contains(&block.signal_quality),
        "{context}: confidence or quality outside 0..=1 {block:?}"
    );
}

fn assert_velocity(block: &DvsBlock, expected: f64, tolerance: f64, context: &str) {
    assert!(
        (block.velocity - expected).abs() <= tolerance,
        "{context}: expected velocity {expected} ± {tolerance}, got {block:?}"
    );
}

fn position_matches(block: &DvsBlock, expected: f64, tolerance: f64) -> bool {
    block
        .position_seconds
        .is_some_and(|seconds| (seconds - expected).abs() <= tolerance)
}

fn assert_locked_at(block: &DvsBlock, expected: f64, tolerance: f64, context: &str) {
    assert_eq!(block.lock, LockState::Locked, "{context}: {block:?}");
    assert!(
        position_matches(block, expected, tolerance),
        "{context}: expected {expected} s ± {tolerance}, got {block:?}"
    );
}

/// Plays steadily and discards the results, to get past acquisition.
fn settle(decoder: &mut DvsDecoder, needle: &mut Needle, velocity: f64, seconds: f64) {
    for _ in 0..blocks(seconds) {
        assert_finite(
            &decoder.process_stereo_block(&needle.block(velocity)),
            "settling",
        );
    }
}

/// Plays steadily until the decoder is locked at the true position, and returns the seconds taken.
fn seconds_to_lock(
    decoder: &mut DvsDecoder,
    needle: &mut Needle,
    velocity: f64,
    limit: f64,
    context: &str,
) -> f64 {
    let mut last = None;
    for count in 1..=(limit * RATE / BLOCK as f64) as usize {
        let block = decoder.process_stereo_block(&needle.block(velocity));
        assert_finite(&block, context);
        if block.lock == LockState::Locked && position_matches(&block, needle.seconds(), 0.05) {
            return (count * BLOCK) as f64 / RATE;
        }
        last = Some(block);
    }
    panic!(
        "{context}: no correct lock within {limit} s, needle at {} s, last {last:?}",
        needle.seconds()
    );
}

// ── Steady playback ───────────────────────────────────────────────────────────────────────

#[test]
fn timecode_locks_and_tracks_every_format_and_pitch() {
    {
        // Steady playback locks and tracks every format in both directions.
        for &id in TimecodeId::ALL {
            for (speed, start, position_error, speed_error) in
                [(1.0, 5.0, 0.03, 0.01), (-1.0, 20.0, 0.05, 0.015)]
            {
                let context = format!("{id:?} at speed {speed}");
                let mut decoder = decoder(id, config());
                let mut needle = Needle::new(id, start);
                settle(&mut decoder, &mut needle, speed, 0.5);

                let mut previous = None;
                for _ in 0..blocks(0.5) {
                    let block = decoder.process_stereo_block(&needle.block(speed));
                    assert_finite(&block, &context);
                    assert_locked_at(&block, needle.seconds(), position_error, &context);
                    assert_velocity(&block, speed, speed_error, &context);
                    assert!(block.confidence > 0.7, "{context}: {block:?}");
                    assert!(block.signal_quality > 0.7, "{context}: {block:?}");
                    let seconds = block.position_seconds.unwrap();
                    if let Some(previous) = previous {
                        assert!(
                            (seconds - previous) * speed > 0.0,
                            "{context}: position went from {previous} to {seconds}"
                        );
                    }
                    previous = Some(seconds);
                }
            }
        }
    }
    {
        // Serato locks and tracks eight percent pitch at 44 1 and 48 khz.
        let id = TimecodeId::SeratoVinylA;
        let rec = record(id);
        let block_frames = 256usize;
        for capture_rate in [44_100u32, 48_000] {
            let rate = f64::from(capture_rate);
            let context = format!("Serato at {capture_rate} Hz capture");
            let mut decoder = DvsDecoder::with_config(
                capture_rate,
                &rec.format,
                Arc::clone(&rec.table),
                config(),
            );
            let mut theta = (5.0 * f64::from(rec.format.carrier_hz)).floor() * TAU + 0.3 * TAU;
            let blocks = capture_rate as usize / block_frames;
            let mut velocity_sum = 0.0;
            let mut velocity_count = 0usize;
            let mut last = DvsBlock::default();
            for index in 0..blocks {
                let mut audio = Vec::with_capacity(block_frames * 2);
                for _ in 0..block_frames {
                    let bit_index = (theta / TAU).floor() as usize;
                    let one = *rec
                        .bits
                        .get(bit_index)
                        .expect("test ran off the synthesised record");
                    let envelope = AMPLITUDE * if one { 1.0 } else { 0.5 };
                    let (sin, cos) = theta.sin_cos();
                    audio.push((envelope * cos) as f32);
                    audio.push((envelope * sin) as f32);
                    theta += TAU * f64::from(rec.format.carrier_hz) * 1.08 / rate;
                }
                last = decoder.process_stereo_block(&audio);
                assert_finite(&last, &context);
                if index >= blocks * 3 / 4 {
                    velocity_sum += last.velocity;
                    velocity_count += 1;
                }
            }
            assert_eq!(last.lock, LockState::Locked, "{context}: {last:?}");
            assert_locked_at(
                &last,
                theta / TAU / f64::from(rec.format.carrier_hz),
                0.05,
                &context,
            );
            let mean = velocity_sum / velocity_count as f64;
            assert!(
                (mean - 1.08).abs() <= 1.08 * 0.002,
                "{context}: mean velocity {mean}, expected +8%"
            );
        }
    }
    {
        // Pitch sweep minus 50 to plus 50 percent.
        let id = TimecodeId::SeratoVinylA;
        let mut decoder = decoder(id, config());
        let mut needle = Needle::new(id, 5.0);
        settle(&mut decoder, &mut needle, 0.5, 0.5);

        let count = blocks(4.0);
        for index in 0..=count {
            let velocity = 0.5 + index as f64 / count as f64;
            let block = decoder.process_stereo_block(&needle.block(velocity));
            let context = format!("sweep at {velocity:.3}");
            assert_finite(&block, &context);
            assert_velocity(&block, velocity, velocity * 0.03, &context);
            assert_locked_at(&block, needle.seconds(), 0.05, &context);
        }
    }
}

// ── Scratching and needle drops ───────────────────────────────────────────────────────────

/// Counts how often the decoded direction agrees with the hand.
#[derive(Default)]
struct DirectionScore {
    correct: usize,
    total: usize,
}

impl DirectionScore {
    fn add(&mut self, block: &DvsBlock, truth: f64) {
        self.total += 1;
        self.correct += usize::from(block.velocity * truth > 0.0);
    }

    fn assert_at_least(&self, ratio: f64, context: &str) {
        assert!(self.total > 0, "{context}: nothing was scored");
        assert!(
            self.correct as f64 >= ratio * self.total as f64,
            "{context}: direction right in only {} of {} blocks",
            self.correct,
            self.total
        );
    }
}

#[test]
fn scratches_and_needle_drops_relock() {
    {
        // Rapid baby and chirp scratches.
        let id = TimecodeId::SeratoVinylA;

        // Baby scratches: the hand moves back and forth without a cut.
        type Wave = fn(f64) -> f64;
        let sine: Wave = |cycles| (cycles * TAU).sin();
        let triangle: Wave = |cycles| (cycles * TAU).sin().asin() / (PI / 2.0);
        for (name, wave, hz) in [
            ("sine 4 Hz", sine, 4.0),
            ("sine 6 Hz", sine, 6.0),
            ("triangle 5 Hz", triangle, 5.0),
        ] {
            let mut decoder = decoder(id, config());
            let mut needle = Needle::new(id, 10.0);
            settle(&mut decoder, &mut needle, 1.0, 0.3);

            let (mut forward, mut backward) =
                (DirectionScore::default(), DirectionScore::default());
            let (mut fastest, mut slowest) = (0.0_f64, 0.0_f64);
            for index in 0..blocks(1.5) {
                let hand = |frame: usize| {
                    let seconds = (index * BLOCK + frame) as f64 / RATE;
                    2.5 * wave(seconds * hz)
                };
                let audio: Vec<f32> = (0..BLOCK)
                    .flat_map(|frame| needle.frame(hand(frame)))
                    .collect();
                let block = decoder.process_stereo_block(&audio);
                assert_finite(&block, name);
                fastest = fastest.max(block.velocity);
                slowest = slowest.min(block.velocity);
                // Near the turning points the direction is ambiguous, so score only firm movement.
                let truth = hand(BLOCK / 2);
                if truth > 1.25 {
                    forward.add(&block, truth);
                } else if truth < -1.25 {
                    backward.add(&block, truth);
                }
            }
            forward.assert_at_least(0.95, &format!("{name}, forward strokes"));
            backward.assert_at_least(0.95, &format!("{name}, backward strokes"));
            assert!(
                (1.8..3.2).contains(&fastest) && (-3.2..-1.8).contains(&slowest),
                "{name}: stroke peaks were {slowest}..{fastest}, expected about ±2.5"
            );
            seconds_to_lock(&mut decoder, &mut needle, 1.0, 0.25, name);
        }

        // Chirps: fast strokes in alternating directions, separated by silent cuts.
        let mut decoder = decoder(id, config());
        let mut needle = Needle::new(id, 10.0);
        settle(&mut decoder, &mut needle, 1.0, 0.3);
        let mut score = DirectionScore::default();
        for stroke in 0..12 {
            let velocity = if stroke % 2 == 0 { 2.5 } else { -2.5 };
            let stroke_blocks = blocks(0.08);
            for index in 0..stroke_blocks {
                let block = decoder.process_stereo_block(&needle.block(velocity));
                assert_finite(&block, "chirp stroke");
                // Allow the first quarter of the stroke (about 20 ms) to pick up the signal again.
                if index >= stroke_blocks / 4 {
                    score.add(&block, velocity);
                }
            }
            for _ in 0..blocks(0.03) {
                let block = decoder.process_stereo_block(&[0.0; BLOCK * 2]);
                assert_finite(&block, "chirp cut");
            }
        }
        score.assert_at_least(0.95, "chirp strokes");
        seconds_to_lock(&mut decoder, &mut needle, 1.0, 0.25, "after chirps");
    }
    {
        // Needle drop relocks to new absolute position.
        let id = TimecodeId::SeratoVinylA;
        let mut decoder = decoder(id, config());
        let mut needle = Needle::new(id, 5.0);
        settle(&mut decoder, &mut needle, 1.0, 0.5);
        let before = decoder.process_stereo_block(&needle.block(1.0));
        assert_locked_at(&before, needle.seconds(), 0.05, "before the first drop");

        let mut relocks = before.relocks;
        for target in [35.0, 12.0] {
            let context = format!("needle drop to {target} s");
            needle.drop_at(target);
            seconds_to_lock(&mut decoder, &mut needle, 1.0, 0.15, &context);

            // The new position must hold, not just flash past the right value.
            let mut last = relocks;
            for _ in 0..blocks(0.3) {
                let block = decoder.process_stereo_block(&needle.block(1.0));
                assert_locked_at(&block, needle.seconds(), 0.05, &context);
                last = block.relocks;
            }
            assert!(last > relocks, "{context}: relocks stayed at {relocks}");
            relocks = last;
        }
    }
}

// ── Imperfect signals ─────────────────────────────────────────────────────────────────────

#[test]
fn noisy_miswired_and_riaa_signals_are_handled() {
    {
        // Dc offset vinyl rumble and crackle resilience.
        let id = TimecodeId::SeratoVinylA;
        let mut decoder = decoder(id, config());
        let mut needle = Needle::new(id, 5.0);
        let mut noise = Xorshift64(0x9E37_79B9_7F4A_7C15);
        // Uniform noise has an RMS of peak / √3. This puts it 28 dB below the carrier peak.
        let noise_peak = AMPLITUDE * 10.0_f64.powf(-28.0 / 20.0) * 3.0_f64.sqrt();

        let mut frame_index = 0_usize;
        let mut next_crackle = 1_500_usize;
        let mut crackle = 0.0_f64;
        let mut dirty_block = |needle: &mut Needle| -> Vec<f32> {
            (0..BLOCK)
                .flat_map(|_| {
                    let [left, right] = needle.frame(1.0);
                    let rumble = 0.08 * (TAU * 25.0 * frame_index as f64 / RATE).sin();
                    if frame_index == next_crackle {
                        crackle = if noise.next() & 1 == 0 { 0.6 } else { -0.6 };
                        next_crackle += 2_400 + (noise.next() % 2_400) as usize;
                    }
                    let click = crackle;
                    crackle *= 0.4;
                    frame_index += 1;
                    [
                        (f64::from(left) + 0.2 + rumble + click + noise_peak * noise.bipolar())
                            as f32,
                        (f64::from(right) - 0.15 + 0.7 * rumble - 0.8 * click
                            + noise_peak * noise.bipolar()) as f32,
                    ]
                })
                .collect()
        };

        for _ in 0..blocks(1.0) {
            let block = decoder.process_stereo_block(&dirty_block(&mut needle));
            assert_finite(&block, "dirty signal, settling");
        }

        let count = blocks(2.0);
        let mut velocity_sum = 0.0;
        let mut accurate = 0;
        for _ in 0..count {
            let block = decoder.process_stereo_block(&dirty_block(&mut needle));
            assert_finite(&block, "dirty signal");
            assert_locked_at(&block, needle.seconds(), 0.05, "dirty signal");
            // These clicks are louder than the carrier, so one may jolt a single 5 ms block.
            assert_velocity(&block, 1.0, 0.35, "dirty signal, worst block");
            accurate += usize::from((block.velocity - 1.0).abs() <= 0.02);
            velocity_sum += block.velocity;
        }
        let mean = velocity_sum / count as f64;
        assert!(
            (mean - 1.0).abs() <= 0.02,
            "dirty signal: mean velocity {mean}"
        );
        assert!(
            accurate * 10 >= count * 9,
            "dirty signal: only {accurate} of {count} blocks within 2%"
        );
    }
    {
        // Software riaa preamp deemphasis recovery.
        // A cartridge plugged straight into a line input: 28 dB quieter and still pre-emphasised.
        let gain_db = 28.0_f32;
        for id in [TimecodeId::SeratoVinylA, TimecodeId::TraktorVinylA] {
            let context = format!("{id:?} through software RIAA");
            let mut decoder = decoder(
                id,
                DvsConfig {
                    phono_eq: PhonoEq::Riaa,
                    input_gain_db: gain_db,
                    ..config()
                },
            );
            let mut needle = Needle::new(id, 5.0);
            needle.amplitude = AMPLITUDE / 10.0_f64.powf(f64::from(gain_db) / 20.0);
            let mut recording = RecordingEq::new();

            for index in 0..blocks(1.5) {
                let mut audio = needle.block(1.0);
                recording.process(&mut audio);
                let block = decoder.process_stereo_block(&audio);
                assert_finite(&block, &context);
                if index >= blocks(1.0) {
                    assert_locked_at(&block, needle.seconds(), 0.05, &context);
                    assert_velocity(&block, 1.0, 0.01, &context);
                }
            }
        }
    }
    {
        // Wiring faults mono inverted and swapped channels.
        let id = TimecodeId::SeratoVinylA;

        // Runs one wiring for 1 s. Returns the mean |phase_error| and the last half second of blocks.
        let run = |config: DvsConfig, wire: fn(f32, f32) -> [f32; 2]| {
            let mut decoder = decoder(id, config);
            let mut needle = Needle::new(id, 5.0);
            let mut tail = Vec::new();
            for index in 0..blocks(1.0) {
                let mut audio = needle.block(1.0);
                for frame in audio.as_chunks_mut::<2>().0 {
                    *frame = wire(frame[0], frame[1]);
                }
                let block = decoder.process_stereo_block(&audio);
                assert_finite(&block, "wiring fault");
                if index >= blocks(0.5) {
                    tail.push(block);
                }
            }
            let error = tail
                .iter()
                .map(|block| f64::from(block.phase_error.abs()))
                .sum::<f64>()
                / tail.len() as f64;
            (error, tail, needle.seconds())
        };

        let (healthy_error, _, _) = run(config(), |left, right| [left, right]);
        type Wire = fn(f32, f32) -> [f32; 2];
        let faults: [(&str, Wire); 3] = [
            ("mono", |left, _| [left, left]),
            ("inverted", |left, _| [left, -left]),
            ("missing right", |left, _| [left, 0.0]),
        ];
        for (name, wire) in faults {
            let (error, tail, _) = run(config(), wire);
            assert!(
                error > 0.25 && error > 3.0 * healthy_error,
                "{name}: mean phase error {error}, healthy {healthy_error}"
            );
            for block in &tail {
                assert!(block.confidence < 0.4, "{name}: {block:?}");
                assert_ne!(block.lock, LockState::Locked, "{name}: {block:?}");
            }
        }

        // Swapped plugs look like a record that spins backwards, until the user corrects them.
        let swap: Wire = |left, right| [right, left];
        let (_, tail, _) = run(config(), swap);
        for block in &tail {
            assert_velocity(block, -1.0, 0.02, "swapped, uncorrected");
        }
        let (_, tail, seconds) = run(
            DvsConfig {
                swap_channels: true,
                ..config()
            },
            swap,
        );
        for block in &tail {
            assert_velocity(block, 1.0, 0.01, "swapped, corrected");
            assert_eq!(block.lock, LockState::Locked, "swapped, corrected");
        }
        assert_locked_at(tail.last().unwrap(), seconds, 0.03, "swapped, corrected");
    }
}

/// RIAA recording curve (bass cut, treble boost), unity gain at 1 kHz.
struct RecordingEq {
    b: [f64; 3],
    a: [f64; 2],
    state: [[f64; 2]; 2],
}

impl RecordingEq {
    fn new() -> Self {
        // Time constants of the RIAA curve, plus a 50 kHz pole so the treble boost is finite.
        let k = 2.0 * RATE;
        let section = |seconds: f64| [1.0 + k * seconds, 1.0 - k * seconds];
        let product =
            |x: [f64; 2], y: [f64; 2]| [x[0] * y[0], x[0] * y[1] + x[1] * y[0], x[1] * y[1]];
        let b = product(section(3_180e-6), section(75e-6));
        let a = product(section(318e-6), section(1.0 / (TAU * 50_000.0)));

        let magnitude = |c: [f64; 3]| {
            let w = TAU * 1_000.0 / RATE;
            let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
            let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
            re.hypot(im)
        };
        let gain = magnitude(a) / magnitude(b);
        Self {
            b: b.map(|c| c * gain / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            state: [[0.0; 2]; 2],
        }
    }

    fn process(&mut self, audio: &mut [f32]) {
        for frame in audio.as_chunks_mut::<2>().0 {
            for (sample, state) in frame.iter_mut().zip(&mut self.state) {
                let x = f64::from(*sample);
                let y = self.b[0] * x + state[0];
                state[0] = self.b[1] * x - self.a[0] * y + state[1];
                state[1] = self.b[2] * x - self.a[1] * y;
                *sample = y as f32;
            }
        }
    }
}

// ── Telemetry and robustness ──────────────────────────────────────────────────────────────

#[test]
fn telemetry_bus_and_lissajous_scope_ring() {
    let id = TimecodeId::SeratoVinylA;
    let mut decoder = decoder(id, config());
    let mut needle = Needle::new(id, 5.0);
    let bus = DvsTelemetryBus::new();
    let (mut producer, mut consumer) = rtrb::RingBuffer::<[f32; 2]>::new(2048);

    let mut sequence = bus.snapshot().sequence;
    let mut step = |scope: &mut rtrb::Producer<[f32; 2]>| {
        let block = decoder.process_stereo_block_with_telemetry(
            &needle.block(1.0),
            Some(&bus),
            Some(scope),
        );
        let snapshot = bus.snapshot();
        assert!(
            snapshot.sequence > sequence,
            "sequence stuck at {}",
            snapshot.sequence
        );
        sequence = snapshot.sequence;

        assert_eq!(snapshot.lock, block.lock);
        assert_eq!(snapshot.relocks, block.relocks);
        assert_eq!(
            snapshot.position_seconds.is_some(),
            block.position_seconds.is_some()
        );
        if let (Some(sent), Some(seen)) = (block.position_seconds, snapshot.position_seconds) {
            assert!((sent - seen).abs() < 1e-4, "position {sent} became {seen}");
        }
        assert!((snapshot.velocity - block.velocity).abs() < 1e-5);
        for (seen, sent) in [
            (snapshot.confidence, block.confidence),
            (snapshot.signal_quality, block.signal_quality),
            (snapshot.phase_radians, block.phase_radians),
            (snapshot.phase_error, block.phase_error),
            (snapshot.level_db[0], block.level_db[0]),
            (snapshot.level_db[1], block.level_db[1]),
        ] {
            assert!((seen - sent).abs() < 1e-4, "{sent} became {seen}");
        }
        block
    };

    // Nobody reads the scope here, so a full ring must not stop the decoder.
    let mut last = None;
    for _ in 0..blocks(1.0) {
        last = Some(step(&mut producer));
    }
    assert_eq!(last.unwrap().lock, LockState::Locked);
    while consumer.pop().is_ok() {}

    // Then read a fresh, locked trace.
    for _ in 0..blocks(0.2) {
        step(&mut producer);
    }
    let points: Vec<[f32; 2]> = std::iter::from_fn(|| consumer.pop().ok()).collect();
    assert!(points.len() >= 32, "only {} scope points", points.len());
    let mut quadrants = [false; 4];
    let mut on_circle = 0;
    for &[x, y] in &points {
        assert!(x.is_finite() && y.is_finite(), "scope point {x}, {y}");
        // A `0` bit is 6 dB lower, so an unnormalised trace has a second ring at half radius.
        on_circle += usize::from((0.4..=1.25).contains(&x.hypot(y)));
        quadrants[usize::from(x < 0.0) + 2 * usize::from(y < 0.0)] = true;
    }
    assert!(
        on_circle * 10 >= points.len() * 9,
        "{on_circle} of {} scope points near the unit circle",
        points.len()
    );
    assert_eq!(quadrants, [true; 4], "the trace must go all the way round");
}

#[test]
fn hostile_and_silent_input_stays_safe() {
    {
        // Nan inf and arbitrary block sizes are safe.
        let id = TimecodeId::SeratoVinylA;
        let mut decoder = decoder(id, config());
        let mut needle = Needle::new(id, 5.0);

        assert_finite(&decoder.process(&[]), "empty before any audio");
        settle(&mut decoder, &mut needle, 1.0, 0.5);

        // Isolated bad samples, then whole blocks of them.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let context = format!("{bad} input");
            let mut audio = needle.block(1.0);
            for sample in audio.iter_mut().step_by(37) {
                *sample = bad;
            }
            assert_finite(&decoder.process_stereo_block(&audio), &context);
            assert_finite(
                &decoder.process_stereo_block(&[bad; BLOCK * 2]),
                &format!("{context}, whole block"),
            );
            seconds_to_lock(&mut decoder, &mut needle, 1.0, 0.3, &context);
        }

        // Awkward sizes. An odd trailing sample is half a frame and must not swap the channels.
        assert_finite(&decoder.process_stereo_block(&[]), "empty");
        assert_finite(&decoder.process_stereo_block(&[0.1]), "half a frame");
        for frames in [1, 7, 63, 441, 5_120] {
            let audio = needle.frames(frames, 1.0);
            let context = format!("{frames} frames");
            assert_finite(&decoder.process_stereo_block(&audio), &context);
        }
        let mut odd = needle.frames(101, 1.0);
        odd.push(0.25);
        assert_finite(&decoder.process_stereo_block(&odd), "odd length");
        seconds_to_lock(&mut decoder, &mut needle, 1.0, 0.3, "after odd sizes");
        let block = decoder.process_stereo_block(&needle.frames(5_120, 1.0));
        assert_locked_at(&block, needle.seconds(), 0.03, "5,120-frame block");
        assert_velocity(&block, 1.0, 0.01, "5,120-frame block");

        // Finite but absurd samples must not overflow. `reset` then gives a clean start.
        for extreme in [f32::MAX, f32::MIN] {
            let block = decoder.process_stereo_block(&[extreme; BLOCK * 2]);
            assert_finite(&block, "extreme samples");
        }
        decoder.reset();
        seconds_to_lock(&mut decoder, &mut needle, 1.0, 0.3, "after reset");

        // A dropped capture block is reported, and decoding carries on.
        needle.frames(960, 1.0);
        decoder.notify_discontinuity();
        let block = decoder.process_stereo_block(&needle.block(1.0));
        assert_finite(&block, "after a dropped block");
        assert!(block.discontinuity, "gap was not reported: {block:?}");
        seconds_to_lock(&mut decoder, &mut needle, 1.0, 0.3, "after a gap");
    }
    {
        // Repeated decay without a flush sticks at a subnormal value, which slows every later sample.
        let id = TimecodeId::SeratoVinylA;
        let mut decoder = decoder(id, config());
        let mut needle = Needle::new(id, 5.0);
        settle(&mut decoder, &mut needle, 1.0, 0.5);

        let mut block = DvsBlock::default();
        for _ in 0..blocks(4.0) {
            block = decoder.process_stereo_block(&[0.0; BLOCK * 2]);
            assert_finite(&block, "silence");
            assert!(
                !block.velocity.is_subnormal()
                    && !block.confidence.is_subnormal()
                    && !block.signal_quality.is_subnormal(),
                "subnormal output {block:?}"
            );
        }
        assert_eq!(block.lock, LockState::Unlocked);
        assert_eq!(block.velocity, 0.0);
        assert_eq!(block.confidence, 0.0);
        assert_eq!(block.signal_quality, 0.0);

        seconds_to_lock(&mut decoder, &mut needle, 1.0, 0.3, "after long silence");
    }
    {
        // Riaa at full gain survives hostile input and relocks.
        let id = TimecodeId::SeratoVinylA;
        let mut decoder = decoder(
            id,
            DvsConfig {
                phono_eq: PhonoEq::Riaa,
                input_gain_db: 48.0,
                ..config()
            },
        );
        let mut needle = Needle::new(id, 5.0);
        needle.amplitude = AMPLITUDE / 251.0;
        let mut recording = RecordingEq::new();
        let hostile = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            f32::from_bits(1),
            -f32::MIN_POSITIVE / 2.0,
        ];
        for length in [1, 2, 3, 65, 511, 512] {
            let audio: Vec<f32> = (0..length).map(|n| hostile[n % hostile.len()]).collect();
            let block = decoder.process_stereo_block(&audio);
            assert_finite(&block, &format!("{length} hostile samples"));
        }
        let mut last = DvsBlock::default();
        for _ in 0..blocks(2.0) {
            let mut audio = needle.block(1.0);
            recording.process(&mut audio);
            last = decoder.process_stereo_block(&audio);
            assert_finite(&last, "recovery");
        }
        assert_locked_at(&last, needle.seconds(), 0.05, "recovery");
    }
}
