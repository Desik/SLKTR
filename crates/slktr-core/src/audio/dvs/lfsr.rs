//! Absolute position decoding: carrier cycles to bits, and bits to a position on the record.
//!
//! [`LfsrTable`] is built off the audio thread. Every [`BitstreamDecoder`] method that handles
//! audio is allocation-free, lock-free and does a bounded amount of work.

use super::formats::{TimecodeFormat, lfsr_bit, step_forward};
use crate::audio::track::ENGINE_RATE;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

/// Table entry for a register value that does not occur on the record.
pub const INVALID_POSITION: u32 = u32::MAX;

/// Widest register the table supports (64 MiB of positions).
const MAX_BITS: u8 = 24;

/// How far the decoder is towards knowing the absolute position.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum LockState {
    #[default]
    Unlocked,
    /// A possible position was found but is not yet confirmed.
    Acquiring,
    Locked,
}

/// Maps every register value to its position on the record.
#[derive(Clone, Debug)]
pub struct LfsrTable {
    format: TimecodeFormat,
    table: Arc<[u32]>,
}

impl LfsrTable {
    /// Builds the table. Allocates and takes several milliseconds: never call on the audio thread.
    ///
    /// A format with an unsupported register width gives an empty table, which never locks.
    pub fn generate(format: &TimecodeFormat) -> Arc<Self> {
        let size = if (2..=MAX_BITS).contains(&format.bits) {
            1_usize << format.bits
        } else {
            0
        };
        let mut table = vec![INVALID_POSITION; size];
        if size > 0 {
            let mut word = format.seed & Self::mask(format.bits);
            for position in 0..format.length {
                if let Some(entry) = table.get_mut(word as usize) {
                    *entry = position;
                }
                word = step_forward(word, format.bits, format.taps);
            }
        }
        Arc::new(Self {
            format: *format,
            table: table.into(),
        })
    }

    /// Position of the window whose oldest (lowest-numbered) bit is bit 0 of `word`.
    #[inline]
    pub fn lookup(&self, word: u32) -> Option<u32> {
        // An empty table has no valid index, so the wrapped mask is harmless.
        let index = word as usize & self.table.len().wrapping_sub(1);
        self.table
            .get(index)
            .copied()
            .filter(|&position| position != INVALID_POSITION)
    }

    #[inline]
    pub fn format(&self) -> TimecodeFormat {
        self.format
    }

    /// The bit recorded at the position that `word` stands for.
    #[inline]
    pub fn bit_at_step(word: u32) -> bool {
        (word & 1) != 0
    }

    /// See [`lfsr_bit`].
    #[inline]
    pub const fn lfsr_bit(word: u32, taps: u32) -> u32 {
        lfsr_bit(word, taps)
    }

    /// See [`step_forward`].
    #[inline]
    pub const fn step_forward(word: u32, bits: u8, taps: u32) -> u32 {
        step_forward(word, bits, taps)
    }

    #[inline]
    const fn mask(bits: u8) -> u32 {
        (1 << bits) - 1
    }
}

/// Undoes [`step_forward`]. Needs tap bit 0, which every format has.
#[inline]
const fn step_backward(word: u32, bits: u8, taps: u32) -> u32 {
    let shifted = (word << 1) & LfsrTable::mask(bits);
    let oldest = ((word >> (bits - 1)) & 1) ^ lfsr_bit(shifted, taps);
    shifted | oldest
}

/// Decoder state after one bit or one audio frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct BitstreamUpdate {
    /// This call completed a bit.
    pub bit_emitted: bool,
    pub lock: LockState,
    /// Index of the bit under the needle. `None` unless locked.
    pub position_bits: Option<u32>,
    /// Smoothed share of bits that fit the record, `0.0..=1.0`.
    pub signal_quality: f32,
    /// This call locked onto a new place after an earlier lock.
    pub relocked: bool,
}

/// Matching bits needed after a full register, when nothing has gone wrong so far.
/// Serato: 20 + 4 bits at 1 kHz keeps a needle drop under 25 ms. The others have time for more.
const CONFIRM_SERATO: u32 = 4;
const CONFIRM: u32 = 8;
/// Matching bits needed once the stream has shown errors. It covers the widest tap gap of any
/// format, so a register that contains a wrong bit cannot pass.
const CONFIRM_NOISY: u32 = 17;
/// Matches in a row that prove the tracked position is right.
const PROVEN_STREAK: u32 = 8;
/// Matches in a row that prove the stream is clean again.
const CLEAN_STREAK: u32 = 32;
/// A mismatch adds `MISS_COST` and a match removes 1. The lock is lost at `MISS_LIMIT`, so up to a
/// quarter of all bits can be wrong, and a jump has time to relock before the old lock expires.
const MISS_COST: u32 = 3;
const MISS_LIMIT: u32 = 48;
/// A position this close to the tracked one is a skipped or doubled cycle, not a needle drop.
const SLIP_BITS: i64 = 4;

/// Turns a stream of bits, or the carrier itself, into an absolute position.
///
/// While locked, the decoder predicts each bit from the last known position and compares it with
/// the bit it reads. Single errors therefore do not move the position. After the first mismatch it
/// also searches the raw bits for a different position, in case the needle has jumped.
pub struct BitstreamDecoder {
    format: TimecodeFormat,
    table: Arc<LfsrTable>,
    /// The table fits the format, so bits can be decoded.
    usable: bool,

    /// Raw bits as read. Bit 0 is the one nearest the start of the record.
    bitstream: u32,
    /// How many bits in `bitstream` belong to one unbroken pass over the record.
    valid_bits: u32,
    /// Window start found by the last lookup of raw bits.
    candidate: Option<u32>,
    /// Consecutive lookups that followed on from the previous one.
    candidate_run: u32,
    noisy: bool,

    lock: LockState,
    /// Predicted register at `needle`. Valid only while locked.
    tracked: u32,
    /// Bit index under the needle. Kept after a lost lock, to recognise a relock elsewhere.
    needle: Option<i64>,
    /// The last bits did not match the prediction, so the needle may have moved.
    suspect: bool,
    consecutive_matches: u32,
    missed_bits: u32,
    position_bits: Option<u32>,
    last_forward: bool,
    relocks: u64,
    signal_quality: f32,
    /// Quality multiplier applied per quiet carrier frame at this decoder's sample rate.
    silence_decay: f32,

    carrier: CarrierTracker,
}

impl BitstreamDecoder {
    /// `table` must have been generated from `format`; otherwise the decoder never locks.
    /// The decoder assumes the default engine rate for silence timing.
    pub fn new(format: TimecodeFormat, table: Arc<LfsrTable>) -> Self {
        Self::with_sample_rate(format, table, ENGINE_RATE)
    }

    /// Like [`Self::new`], with silence timings derived from `sample_rate`.
    pub fn with_sample_rate(
        format: TimecodeFormat,
        table: Arc<LfsrTable>,
        sample_rate: u32,
    ) -> Self {
        let sample_rate = sample_rate.max(8_000);
        let usable = table.format() == format && !table.table.is_empty();
        Self {
            format,
            table,
            usable,
            bitstream: 0,
            valid_bits: 0,
            candidate: None,
            candidate_run: 0,
            noisy: false,
            lock: LockState::Unlocked,
            tracked: 0,
            needle: None,
            suspect: false,
            consecutive_matches: 0,
            missed_bits: 0,
            position_bits: None,
            last_forward: true,
            relocks: 0,
            signal_quality: 0.0,
            silence_decay: silence_decay(sample_rate),
            carrier: CarrierTracker::new(sample_rate),
        }
    }

    /// Sets the carrier peak below which cycles are ignored. Non-finite values are ignored too.
    pub fn set_min_amplitude(&mut self, min_amp: f32) {
        if min_amp.is_finite() {
            self.carrier.min_amplitude = min_amp.clamp(1.0e-6, 1.0);
        }
    }

    /// Feeds one decoded bit. After a change of direction, the first bit must be the neighbour of
    /// the last one: forward `..., n - 1, n` is followed by reverse `n - 1, n - 2, ...`.
    pub fn feed_bit(&mut self, bit: bool, forward: bool) -> BitstreamUpdate {
        self.advance(bit, forward, false)
    }

    /// Feeds one stereo frame of the carrier: `left = env * cos(theta)`, `right = env * sin(theta)`.
    ///
    /// Bits are ordered by the rotation of the carrier itself, which stays exact when the record
    /// changes direction. `forward` is the caller's (slower) estimate and only settles phase steps
    /// that are too large to be read either way.
    pub fn process_carrier_sample(
        &mut self,
        left: f32,
        right: f32,
        forward: bool,
    ) -> BitstreamUpdate {
        match self.carrier.process(left, right, forward) {
            CarrierEvent::None => self.update(false, false),
            CarrierEvent::Silent => {
                self.lower_quality(self.silence_decay);
                self.update(false, false)
            }
            CarrierEvent::Lost => {
                self.notify_discontinuity();
                self.update(false, false)
            }
            CarrierEvent::Bit {
                bit,
                forward,
                misread,
            } => {
                // Bits read before the first level change were all taken as `1`. If the level then
                // rises, they were all `0`.
                if misread > 0 && (self.lock != LockState::Locked || self.suspect) {
                    self.bitstream = 0;
                    self.valid_bits = self.valid_bits.min(misread);
                    self.clear_candidate();
                    self.noisy = false;
                }
                // The needle leaves the last bit through the side it came from, so a change of
                // direction reads that bit a second time.
                self.advance(bit, forward, true)
            }
        }
    }

    /// Forgets the current position because audio was lost. Keeps the relock count.
    pub fn notify_discontinuity(&mut self) {
        self.bitstream = 0;
        self.valid_bits = 0;
        self.clear_candidate();
        self.noisy = false;
        self.drop_lock();
        self.lower_quality(0.5);
        self.carrier.restart();
    }

    /// Returns to the state after `new`, but keeps the minimum amplitude.
    pub fn reset(&mut self) {
        self.notify_discontinuity();
        self.needle = None;
        self.last_forward = true;
        self.relocks = 0;
        self.signal_quality = 0.0;
    }

    pub fn lock_state(&self) -> LockState {
        self.lock
    }

    /// Index of the bit under the needle. `None` unless locked.
    pub fn position_bits(&self) -> Option<u32> {
        self.position_bits
    }

    /// Position in seconds at nominal speed.
    pub fn position_seconds(&self) -> Option<f64> {
        let carrier_hz = f64::from(self.format.carrier_hz);
        self.position_bits
            .map(|bits| f64::from(bits) / carrier_hz)
            .filter(|seconds| seconds.is_finite())
    }

    /// Position in audio frames at `sample_rate`, at nominal speed.
    pub fn position_samples(&self, sample_rate: u32) -> Option<u64> {
        self.position_seconds()
            .map(|seconds| (seconds * f64::from(sample_rate)).round() as u64)
    }

    pub fn signal_quality(&self) -> f32 {
        self.signal_quality
    }

    /// How often the decoder has locked onto a different place since `new` or `reset`.
    pub fn relocks(&self) -> u64 {
        self.relocks
    }

    /// `repeats` says whether a change of direction reads the last bit again.
    fn advance(&mut self, bit: bool, forward: bool, repeats: bool) -> BitstreamUpdate {
        if !self.usable {
            return self.update(true, false);
        }
        let width = u32::from(self.format.bits);
        if forward != self.last_forward {
            self.last_forward = forward;
            self.turn_around(forward, repeats);
        }

        self.bitstream = self.shift(self.bitstream, bit, forward);
        let mut was_full = self.valid_bits >= width;
        self.valid_bits = self.valid_bits.saturating_add(1).min(width);

        let mut coherent = None;
        if self.lock == LockState::Locked {
            let matched = self.track(bit, forward);
            if !matched && self.valid_bits == 1 {
                was_full = false;
            }
            coherent = Some(matched);
        }

        let mut relocked = false;
        if self.valid_bits >= width && (self.lock != LockState::Locked || self.suspect) {
            self.search(forward, was_full);
            if self.lock == LockState::Locked {
                relocked = self.resolve_suspicion(forward);
            } else {
                coherent = Some(self.candidate_run > 0);
                relocked = self.acquire(forward);
            }
        }

        if self.lock == LockState::Locked {
            let position = self.needle.and_then(|needle| u32::try_from(needle).ok());
            let end = self.format.length.saturating_add(width - 1);
            self.position_bits = position.filter(|&position| position < end);
            if self.missed_bits >= MISS_LIMIT || self.position_bits.is_none() {
                self.drop_lock();
            }
        }
        match coherent {
            Some(true) => self.signal_quality += (1.0 - self.signal_quality) / 12.0,
            Some(false) => self.lower_quality(0.85),
            None => {}
        }
        self.update(true, relocked)
    }

    /// Re-aims both registers at the opposite end of the window, so a lock survives scratching.
    fn turn_around(&mut self, forward: bool, repeats: bool) {
        self.valid_bits = 0;
        self.clear_candidate();
        if self.lock != LockState::Locked {
            return;
        }
        let TimecodeFormat { bits, taps, .. } = self.format;
        let steps = if repeats { bits } else { bits - 1 };
        for _ in 0..steps {
            self.tracked = if forward {
                step_backward(self.tracked, bits, taps)
            } else {
                step_forward(self.tracked, bits, taps)
            };
        }
        if repeats {
            let back = if forward { -1 } else { 1 };
            self.needle = self.needle.map(|needle| needle + back);
        }
        if !self.suspect {
            self.bitstream = self.tracked;
            self.valid_bits = u32::from(bits);
        }
    }

    #[inline]
    fn shift(&self, word: u32, bit: bool, forward: bool) -> u32 {
        let bits = self.format.bits;
        if forward {
            (word >> 1) | (u32::from(bit) << (bits - 1))
        } else {
            ((word << 1) | u32::from(bit)) & LfsrTable::mask(bits)
        }
    }

    /// Moves the predicted position by one bit and compares it with the bit that was read.
    fn track(&mut self, bit: bool, forward: bool) -> bool {
        let TimecodeFormat { bits, taps, .. } = self.format;
        let expected = if forward {
            self.tracked = step_forward(self.tracked, bits, taps);
            (self.tracked >> (bits - 1)) & 1 != 0
        } else {
            self.tracked = step_backward(self.tracked, bits, taps);
            LfsrTable::bit_at_step(self.tracked)
        };
        let step = if forward { 1 } else { -1 };
        self.needle = self.needle.map(|needle| needle + step);

        let matched = bit == expected;
        if matched {
            self.consecutive_matches = self.consecutive_matches.saturating_add(1);
            self.missed_bits = self.missed_bits.saturating_sub(1);
            if self.consecutive_matches >= CLEAN_STREAK {
                self.noisy = false;
            }
        } else {
            // If the needle jumped, it jumped no later than this bit.
            if !self.suspect || self.consecutive_matches >= PROVEN_STREAK {
                self.suspect = true;
                self.valid_bits = 1;
                self.clear_candidate();
            }
            self.consecutive_matches = 0;
            self.missed_bits += MISS_COST;
        }
        if self.bitstream == self.tracked {
            self.suspect = false;
        }
        matched
    }

    /// Looks up the raw bits and counts how long the results have been following on.
    fn search(&mut self, forward: bool, was_full: bool) {
        let found = self.table.lookup(self.bitstream);
        let expected = self.candidate.and_then(|previous| {
            if forward {
                previous.checked_add(1)
            } else {
                previous.checked_sub(1)
            }
        });
        if was_full && found.is_some() && found == expected {
            self.candidate_run = self.candidate_run.saturating_add(1);
        } else {
            self.candidate_run = 0;
            self.noisy |= was_full || found.is_none();
        }
        self.candidate = found;
    }

    /// While locked but in doubt: corrects a small slip at once, and a jump once it is confirmed.
    fn resolve_suspicion(&mut self, forward: bool) -> bool {
        let (Some(found), Some(needle)) = (self.candidate_needle(forward), self.needle) else {
            return false;
        };
        let slipped = (found - needle).abs() <= SLIP_BITS;
        let jumped = self.consecutive_matches < PROVEN_STREAK
            && self.candidate_run >= self.confirmations_needed();
        if slipped || jumped {
            self.lock_on(found)
        } else {
            false
        }
    }

    /// While not locked: locks once the candidate is confirmed.
    fn acquire(&mut self, forward: bool) -> bool {
        self.consecutive_matches = self.candidate_run;
        let Some(found) = self.candidate_needle(forward) else {
            self.lock = LockState::Unlocked;
            return false;
        };
        self.lock = LockState::Acquiring;
        self.candidate_run >= self.confirmations_needed() && self.lock_on(found)
    }

    /// Takes `needle` as the position. Returns whether this is a relock at a different place.
    fn lock_on(&mut self, needle: i64) -> bool {
        let relocked = self
            .needle
            .is_some_and(|previous| (previous - needle).abs() > SLIP_BITS);
        self.relocks = self.relocks.saturating_add(u64::from(relocked));
        self.lock = LockState::Locked;
        self.tracked = self.bitstream;
        self.needle = Some(needle);
        self.suspect = false;
        self.missed_bits = 0;
        self.signal_quality = self.signal_quality.max(0.5);
        relocked
    }

    fn drop_lock(&mut self) {
        self.lock = LockState::Unlocked;
        self.position_bits = None;
        self.suspect = false;
        self.consecutive_matches = 0;
        self.missed_bits = 0;
    }

    /// Scales the quality down. Repeated scaling alone would stick at a subnormal value, which
    /// slows every silent sample on x86, so a vanishing quality becomes exactly zero.
    #[inline]
    fn lower_quality(&mut self, factor: f32) {
        let quality = self.signal_quality * factor;
        self.signal_quality = if quality < 1.0e-20 { 0.0 } else { quality };
    }

    fn clear_candidate(&mut self) {
        self.candidate = None;
        self.candidate_run = 0;
    }

    /// Bit under the needle for the current candidate: the newest bit in the window.
    fn candidate_needle(&self, forward: bool) -> Option<i64> {
        let newest = if forward {
            i64::from(self.format.bits) - 1
        } else {
            0
        };
        self.candidate.map(|start| i64::from(start) + newest)
    }

    fn confirmations_needed(&self) -> u32 {
        if self.noisy {
            CONFIRM_NOISY
        } else if self.format.carrier_hz <= 1_000.0 {
            CONFIRM_SERATO
        } else {
            CONFIRM
        }
    }

    fn update(&self, bit_emitted: bool, relocked: bool) -> BitstreamUpdate {
        BitstreamUpdate {
            bit_emitted,
            lock: self.lock,
            position_bits: self.position_bits,
            signal_quality: self.signal_quality,
            relocked,
        }
    }
}

/// About -54 dBFS.
const DEFAULT_MIN_AMPLITUDE: f32 = 0.002;
/// Inputs beyond this are clipped, so that squares stay finite.
const MAX_INPUT: f32 = 16.0;
/// Reference rate the silence frame counts were tuned at.
const SILENCE_REFERENCE_RATE: u32 = 48_000;
/// Quiet frames after which a half-read cycle is abandoned (about 1.3 ms at 48 kHz).
const SILENCE_GAP: u32 = 64;
/// Quiet frames after which the position is given up (about 43 ms at 48 kHz). Shorter gaps are
/// the turning points of a scratch, or a fader cut.
const SILENCE_LOST: u32 = 2_048;
/// Quality decay per quiet frame at 48 kHz.
const SILENCE_DECAY: f32 = 1.0 - 1.0 / 1_024.0;

/// Keeps a frame count's duration when the sample rate changes from the 48 kHz reference.
fn scaled_frame_count(frames: u32, sample_rate: u32) -> u32 {
    if sample_rate == SILENCE_REFERENCE_RATE {
        frames
    } else {
        ((u64::from(frames) * u64::from(sample_rate) + u64::from(SILENCE_REFERENCE_RATE) / 2)
            / u64::from(SILENCE_REFERENCE_RATE))
        .max(1) as u32
    }
}

/// Per-frame quality decay matching the 48 kHz decay in time.
fn silence_decay(sample_rate: u32) -> f32 {
    if sample_rate == SILENCE_REFERENCE_RATE {
        SILENCE_DECAY
    } else {
        SILENCE_DECAY.powf(SILENCE_REFERENCE_RATE as f32 / sample_rate as f32)
    }
}
/// Largest phase step per frame that still shows a direction. A mono or inverted signal steps by
/// a half turn and must not produce bits.
const MAX_STEP: f32 = 2.6;
/// Outlier frames (clicks) to skip before accepting that the phase really jumped.
const MAX_OUTLIERS: u32 = 4;
/// Two cycle levels differ in bit value if one is this much louder. Nominal is 2.
const FIRST_CONTRAST: f32 = 1.35;
/// Below this ratio the tracked levels no longer say which bit is which.
const LOST_CONTRAST: f32 = 1.15;

enum CarrierEvent {
    None,
    Silent,
    Lost,
    Bit {
        bit: bool,
        forward: bool,
        /// How many earlier bits were reported as `1` but were `0`.
        misread: u32,
    },
}

/// Finds carrier cycles and compares their levels.
///
/// A cycle spans `theta` from 0 to `2 * PI`. Only its middle half is measured, away from the level
/// changes at the edges. A bit counts only if the needle crosses that whole half, so stopping or
/// turning around inside a cycle never adds or loses a bit.
struct CarrierTracker {
    min_amplitude: f32,
    /// Phase relative to the middle of the cycle, `-PI..=PI`.
    phase: Option<f32>,
    /// Smoothed size of the phase step, to recognise outliers.
    step: f32,
    outliers: u32,
    /// Direction in which the needle entered the middle half, if it is inside.
    entered_forward: Option<bool>,
    sum: f32,
    count: u32,
    silent_frames: u32,
    silence_gap: u32,
    silence_lost: u32,

    high: f32,
    low: f32,
    /// Both levels have been seen, so `high` and `low` are meaningful.
    contrast: bool,
    /// Bits reported since then without knowing their value.
    unproven: u32,
}

impl CarrierTracker {
    fn new(sample_rate: u32) -> Self {
        Self {
            min_amplitude: DEFAULT_MIN_AMPLITUDE,
            phase: None,
            step: 0.0,
            outliers: 0,
            entered_forward: None,
            sum: 0.0,
            count: 0,
            silent_frames: 0,
            silence_gap: scaled_frame_count(SILENCE_GAP, sample_rate),
            silence_lost: scaled_frame_count(SILENCE_LOST, sample_rate),
            high: 0.0,
            low: 0.0,
            contrast: false,
            unproven: 0,
        }
    }

    fn restart(&mut self) {
        *self = Self {
            min_amplitude: self.min_amplitude,
            // Stay past the limit, so that one silence is reported only once.
            silent_frames: self.silent_frames,
            silence_gap: self.silence_gap,
            silence_lost: self.silence_lost,
            ..Self::new(SILENCE_REFERENCE_RATE)
        };
    }

    fn process(&mut self, left: f32, right: f32, forward: bool) -> CarrierEvent {
        let (left, right) = if left.is_finite() && right.is_finite() {
            (
                left.clamp(-MAX_INPUT, MAX_INPUT),
                right.clamp(-MAX_INPUT, MAX_INPUT),
            )
        } else {
            (0.0, 0.0)
        };
        let level = (left * left + right * right).sqrt();
        // A `0` bit has half the level of a `1`.
        if level < self.min_amplitude * 0.5 {
            return self.silence();
        }
        self.silent_frames = 0;

        let phase = (-right).atan2(-left);
        let Some(previous) = self.phase else {
            self.phase = Some(phase);
            return CarrierEvent::None;
        };
        let mut delta = phase - previous;
        if delta > PI {
            delta -= TAU;
        } else if delta < -PI {
            delta += TAU;
        }
        let size = delta.abs();
        let limit = (0.6 + 3.0 * self.step).min(MAX_STEP);
        if size > limit || (size > FRAC_PI_2 && (delta > 0.0) != forward) {
            self.step += 0.25 * (size.min(2.0) - self.step);
            self.outliers += 1;
            if self.outliers >= MAX_OUTLIERS {
                self.outliers = 0;
                self.phase = Some(phase);
                self.entered_forward = None;
            }
            return CarrierEvent::None;
        }
        self.outliers = 0;
        self.step += 0.1 * (size - self.step);
        self.phase = Some(phase);

        let event = if delta == 0.0 {
            CarrierEvent::None
        } else {
            self.travel(previous, delta)
        };
        if self.entered_forward.is_some() && phase.abs() < FRAC_PI_2 {
            self.sum += level;
            self.count = self.count.saturating_add(1);
        }
        event
    }

    fn silence(&mut self) -> CarrierEvent {
        self.silent_frames = self.silent_frames.saturating_add(1);
        if self.silent_frames == self.silence_gap {
            self.phase = None;
            self.entered_forward = None;
            self.outliers = 0;
        }
        if self.silent_frames == self.silence_lost {
            CarrierEvent::Lost
        } else if self.silent_frames >= self.silence_gap {
            CarrierEvent::Silent
        } else {
            CarrierEvent::None
        }
    }

    /// Handles the edges of the middle half that lie between `from` and `from + delta`.
    fn travel(&mut self, from: f32, delta: f32) -> CarrierEvent {
        let forward = delta > 0.0;
        // Mirror reverse travel, so that the needle always enters at -90° and leaves at +90°.
        let from = if forward { from } else { -from };
        let to = from + delta.abs();
        // A frame exactly on an edge belongs to the upper side in both directions. Otherwise a
        // turn on that frame would leave the middle half without entering it again.
        let crosses = |edge: f32| {
            if forward {
                from < edge && edge <= to
            } else {
                from <= edge && edge < to
            }
        };

        let mut event = CarrierEvent::None;
        if crosses(FRAC_PI_2) {
            // Entering and leaving in one step leaves nothing to measure, so only an earlier
            // entry counts.
            if self.entered_forward.take() == Some(forward) && self.count > 0 {
                let level = self.sum / self.count as f32;
                event = self.classify(level, forward);
            }
        }
        if (crosses(-FRAC_PI_2) && to < FRAC_PI_2) || crosses(PI + FRAC_PI_2) {
            self.entered_forward = Some(forward);
            self.sum = 0.0;
            self.count = 0;
        }
        event
    }

    /// Decides whether a cycle of this level is a `1` (loud) or a `0` (6 dB quieter).
    fn classify(&mut self, level: f32, forward: bool) -> CarrierEvent {
        if level.max(self.high) < self.min_amplitude {
            return CarrierEvent::None;
        }
        let mut misread = 0;
        let bit = if self.contrast {
            let bit = level > 0.5 * (self.high + self.low);
            self.high += (level - self.high) * if level > self.high { 0.5 } else { 0.03 };
            self.low += (level - self.low) * if level < self.low { 0.5 } else { 0.03 };
            if self.high < self.low * LOST_CONTRAST {
                self.contrast = false;
                self.unproven = 0;
            }
            bit
        } else if self.high == 0.0 {
            self.high = level;
            self.low = level;
            self.unproven = 1;
            true
        } else if level > self.high * FIRST_CONTRAST {
            self.low = self.high;
            self.high = level;
            self.contrast = true;
            misread = self.unproven;
            true
        } else if level * FIRST_CONTRAST < self.high {
            self.low = level;
            self.contrast = true;
            false
        } else {
            self.high += 0.2 * (level - self.high);
            self.unproven = self.unproven.saturating_add(1);
            true
        };
        CarrierEvent::Bit {
            bit,
            forward,
            misread,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::formats::TimecodeId;
    use super::*;

    const RATE: f64 = 48_000.0;

    fn decoder(id: TimecodeId) -> BitstreamDecoder {
        let format = id.format();
        BitstreamDecoder::new(format, LfsrTable::generate(&format))
    }

    fn sequence(format: &TimecodeFormat, count: usize) -> Vec<bool> {
        let mut word = format.seed;
        (0..count)
            .map(|_| {
                let bit = LfsrTable::bit_at_step(word);
                word = step_forward(word, format.bits, format.taps);
                bit
            })
            .collect()
    }

    /// Plays from carrier phase `theta` (in cycles) and returns the phase reached.
    fn play(
        decoder: &mut BitstreamDecoder,
        bits: &[bool],
        mut theta: f64,
        cycles: f64,
        speed: f64,
    ) -> f64 {
        let step = f64::from(decoder.format.carrier_hz) * speed / RATE;
        for _ in 0..(cycles / step.abs()) as usize {
            let env = if bits[theta as usize] { 0.5 } else { 0.25 };
            let (sin, cos) = (theta * std::f64::consts::TAU).sin_cos();
            decoder.process_carrier_sample((env * cos) as f32, (env * sin) as f32, speed > 0.0);
            theta += step;
        }
        theta
    }

    #[test]
    fn every_format_is_maximal_length_without_collisions() {
        for &id in TimecodeId::ALL {
            let format = id.format();
            let period = (1_u32 << format.bits) - 1;
            assert!(format.seed != 0 && format.seed <= period && format.length <= period);

            let mut word = format.seed;
            let mut steps = 0;
            loop {
                let next = step_forward(word, format.bits, format.taps);
                assert_eq!(step_backward(next, format.bits, format.taps), word);
                word = next;
                steps += 1;
                if word == format.seed || steps > period {
                    break;
                }
            }
            assert_eq!(steps, period, "{id:?} is not maximal length");

            // Each step writes one entry, so a collision would leave fewer entries than steps.
            let table = LfsrTable::generate(&format);
            let filled = table.table.iter().filter(|&&p| p != INVALID_POSITION);
            assert_eq!(filled.count(), format.length as usize, "{id:?} collides");
            assert_eq!(table.lookup(format.seed), Some(0));

            // Formats that share a polynomial must cover separate parts of its sequence.
            for &other in TimecodeId::ALL {
                let other = other.format();
                if other.id != id && (other.bits, other.taps) == (format.bits, format.taps) {
                    let mut word = other.seed;
                    for _ in 0..other.length {
                        assert_eq!(table.lookup(word), None, "{id:?} overlaps {:?}", other.id);
                        word = step_forward(word, other.bits, other.taps);
                    }
                }
            }
        }
    }

    #[test]
    fn bit_locking_survives_errors_drops_scratches_and_junk() {
        {
            // Bits lock forward and reverse and survive errors.
            for &id in TimecodeId::ALL {
                let mut decoder = decoder(id);
                let bits = sequence(&decoder.format, 6_000);
                for forward in [true, false] {
                    decoder.reset();
                    for count in 0..200_usize {
                        let index = if forward {
                            5_000 + count
                        } else {
                            5_000 - count
                        };
                        let update = decoder.feed_bit(bits[index], forward);
                        if count > 32 {
                            assert_eq!(update.lock, LockState::Locked, "{id:?}");
                            assert_eq!(update.position_bits, Some(index as u32), "{id:?}");
                        }
                    }
                }
                // Now at 4,801 in reverse. Turn around, with every ninth bit read wrongly.
                for (index, &bit) in bits.iter().enumerate().take(5_800).skip(4_802) {
                    let update = decoder.feed_bit(bit ^ (index % 9 == 0), true);
                    assert_eq!(update.position_bits, Some(index as u32), "{id:?}");
                }
                assert_eq!(decoder.relocks(), 0, "{id:?}");
            }
        }
        {
            // Needle drops relock once within 25 ms.
            for &id in TimecodeId::ALL {
                let mut decoder = decoder(id);
                let bits = sequence(&decoder.format, 60_000);
                let budget = (f64::from(decoder.format.carrier_hz) * 0.025) as usize;
                for (drop, start) in (1_000..56_000).step_by(1_103).enumerate() {
                    // The needle lifts, then lands inside a cycle.
                    for _ in 0..3_000 {
                        decoder.process_carrier_sample(0.0, 0.0, true);
                    }
                    assert_eq!(decoder.lock_state(), LockState::Unlocked);
                    let theta = play(&mut decoder, &bits, start as f64, budget as f64, 1.0);
                    let position = decoder.position_bits().expect("locked within 25 ms");
                    assert!((f64::from(position) - theta).abs() < 1.5, "{id:?} {start}");
                    assert_eq!(decoder.relocks(), drop as u64, "{id:?}");

                    // Skip to another groove without any silence.
                    let elsewhere = (start + 700) as f64;
                    play(&mut decoder, &bits, elsewhere, 100.0, 1.0);
                    let position = decoder.position_bits().expect("locked after a skip");
                    assert!((f64::from(position) - elsewhere - 100.0).abs() < 1.5);
                    decoder.relocks -= 1;
                }
            }
        }
        {
            // Scratching keeps the exact position.
            for &id in TimecodeId::ALL {
                let mut decoder = decoder(id);
                let bits = sequence(&decoder.format, 4_000);
                let mut theta = play(&mut decoder, &bits, 1_000.3, 200.0, 1.0);
                for stroke in 0..200 {
                    let speed = if stroke % 2 == 0 { -2.3 } else { 1.9 };
                    // Strokes shorter than the register, with turning points all over the cycle.
                    theta = play(&mut decoder, &bits, theta, 7.37, speed);
                    let position = decoder.position_bits().expect("still locked");
                    // A bit is reported three quarters into its cycle, so it can lag by 1.25 cycles
                    // plus the frames either side. A lost or doubled bit would exceed this.
                    let limit =
                        1.26 + 2.0 * f64::from(decoder.format.carrier_hz) * speed.abs() / RATE;
                    let lag = (f64::from(position) + 0.5 - theta).abs();
                    assert!(lag < limit, "{id:?}: lag {lag} cycles");
                }
                assert_eq!(decoder.relocks(), 0, "{id:?}");
            }
        }
        {
            // Bad input is harmless and mono never locks.
            let mut decoder = decoder(TimecodeId::SeratoVinylA);
            let bits = sequence(&decoder.format, 4_000);
            let extremes = [f32::NAN, f32::INFINITY, f32::MAX, f32::MIN, 0.0, 1.0e-30];
            for index in 0..20_000 {
                let left = extremes[index % 6];
                let right = extremes[(index / 6) % 6];
                let update = decoder.process_carrier_sample(left, right, index % 5 == 0);
                assert!((0.0..=1.0).contains(&update.signal_quality));
            }
            for index in 0..48_000 {
                let theta = f64::from(index) / 48.0;
                let env = if bits[theta as usize] { 0.5 } else { 0.25 };
                let mono = (env * (theta * std::f64::consts::TAU).cos()) as f32;
                let update = decoder.process_carrier_sample(mono, mono, true);
                assert_ne!(update.lock, LockState::Locked);
            }
            // A lock must still be possible afterwards.
            play(&mut decoder, &bits, 100.0, 200.0, 1.0);
            assert_eq!(decoder.lock_state(), LockState::Locked);
        }
    }
}
