//! Per-deck live input capture: lock-free SPSC transport, same-device fan-out and stream health.
//!
//! Each deck owns an SPSC ring and an `InputBus`. Capture streams are opened only for decks whose
//! source is `LIVE`; when several slots point at the same endpoint, one stream feeds each of them
//! from its own channel pair, so WASAPI/CoreAudio never sees a duplicate capture open. A deck joins
//! and leaves a stream by itself, so changing one deck never interrupts the other.
//!
//! A DVS slot skips the `InputBus` and gets the raw pair through [`DvsCapture`] instead.

use rtrb::{Consumer, Producer, RingBuffer};
use slktr_core::audio::routing::{
    ChannelPair, DeviceRef, InputAssignment, InputMode, StreamErrorKind,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::biquad::Biquad;
use super::capture::{CaptureHost, CaptureState};
use super::cpal_input::{
    CaptureCommand, CaptureControl, CaptureRequest, CaptureSink, DvsCapture, OpenCapture,
    RetiredCaptureResource, dvs_ring, pair_available,
};
use super::live_riaa::LiveRiaa;
use super::track::ENGINE_RATE;
use std::f32::consts::FRAC_1_SQRT_2;

/// A physical or virtual input endpoint advertised by the host.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDeviceInfo {
    pub name: String,
    pub is_default: bool,
    /// Stable host ID, matched before the name.
    pub id: Option<String>,
    /// Most input channels the device offers.
    pub channels: u16,
    /// The device's own rate in Hz.
    pub sample_rate: u32,
}

#[allow(dead_code)]
impl InputDeviceInfo {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_default(&self) -> bool {
        self.is_default
    }
}

pub const MAX_INPUT_BLOCK_FRAMES: usize = 4_096;
/// Maximum stale capture frames discarded in one render block after a source/session switch.
/// A full four-second ring is drained over bounded blocks while the deck stays silent, so no
/// render callback ever pays for draining the whole ring at once.
const INPUT_DRAIN_FRAMES_PER_BLOCK: usize = MAX_INPUT_BLOCK_FRAMES;
const INPUT_CHANNELS: usize = 2;
pub const INPUT_RING_SAMPLES: usize = ENGINE_RATE as usize * INPUT_CHANNELS * 4; // 4 seconds stereo at 48 kHz
const _: () = assert!(INPUT_RING_SAMPLES.is_multiple_of(INPUT_CHANNELS));
const _: () = assert!(INPUT_RING_SAMPLES >= INPUT_CHANNELS);
/// Rolling peak-envelope history bins per live deck (~4.8 s at 25 ms per bin).
pub const INPUT_WAVEFORM_BINS: usize = 192;
/// 25 ms of engine-rate frames per waveform bin (1200 frames at 48 kHz), for tests.
#[cfg(test)]
const INPUT_WAVEFORM_BIN_FRAMES: usize = ENGINE_RATE as usize / 40;

pub const DEFAULT_LIVE_BUFFER_MS: f32 = 25.0;
pub const DEFAULT_MIC_BUFFER_MS: f32 = 15.0;
pub const MIN_LIVE_BUFFER_MS: f32 = 15.0;

pub const CAPTURE_DECK_A: usize = 0;
pub const CAPTURE_DECK_B: usize = 1;
pub const CAPTURE_MIC: usize = 2;
pub const CAPTURE_SLOTS: usize = 3;
pub const MAX_LIVE_BUFFER_MS: f32 = 80.0;
pub const DEFAULT_LIVE_HPF_HZ: f32 = 0.0;
pub const MIN_LIVE_HPF_HZ: f32 = 20.0;
pub const MAX_LIVE_HPF_HZ: f32 = 150.0;
pub const DEFAULT_LIVE_WIDTH_PCT: f32 = 100.0;

const ORDER: Ordering = Ordering::Relaxed;

/// Prefill and fade frame counts at the default 48 kHz rate, for existing tests.
#[cfg(test)]
const PREFILL_FRAMES: usize = (ENGINE_RATE as usize * 25) / 1000;
#[cfg(test)]
const FADE_FRAMES: usize = (ENGINE_RATE as usize * 4) / 1000;
#[cfg(test)]
const MUTE_RAMP_FRAMES: usize = (ENGINE_RATE as usize * 5) / 1000;
/// Soft backlog ceiling: target + 55 ms (default 25 ms target -> ~80 ms total). Virtual-cable
/// bursts above this are trimmed straight back to the current target so live monitoring never
/// drifts toward 100 ms.
const TRIM_MARGIN_MS: usize = 55;
const HPF_Q: f32 = FRAC_1_SQRT_2;
/// Largest sample magnitude accepted (+36 dBFS, the same as THRU). A corrupt driver sample beyond
/// this could overflow the filters behind it, and they would then stay NaN.
const MAX_INPUT_SAMPLE: f32 = 64.0;
const FADE_MS: usize = 4;
const MUTE_RAMP_MS: usize = 5;
const LONG_OUTAGE_MS: usize = 250;
const WAVEFORM_BIN_MS: usize = 25;
const MAX_DRIFT: f32 = 0.005;
const SERVO_DEADBAND: f32 = 0.025;
const SERVO_GAIN: f32 = 0.4;
const SERVO_SMOOTH: f32 = 0.08;

/// Clamps a configured jitter-buffer target; non-finite input falls back to the 25 ms default.
#[inline]
pub(crate) fn clamp_live_buffer_ms(ms: f32) -> f32 {
    if ms.is_finite() {
        ms.clamp(MIN_LIVE_BUFFER_MS, MAX_LIVE_BUFFER_MS)
    } else {
        DEFAULT_LIVE_BUFFER_MS
    }
}

/// Clamps a configured high-pass cutoff; non-finite or below 20 Hz means OFF (0.0).
#[inline]
pub(crate) fn clamp_live_hpf_hz(hz: f32) -> f32 {
    if !hz.is_finite() || hz < MIN_LIVE_HPF_HZ {
        0.0
    } else {
        hz.min(MAX_LIVE_HPF_HZ)
    }
}

/// Clamps a configured stereo width percentage; non-finite input falls back to 100% stereo.
#[inline]
pub(crate) fn clamp_live_width_pct(pct: f32) -> f32 {
    if pct.is_finite() {
        pct.clamp(0.0, 100.0)
    } else {
        DEFAULT_LIVE_WIDTH_PCT
    }
}

#[inline]
fn frames_for_ms(rate: u32, ms: usize) -> usize {
    ((rate as usize * ms) / 1_000).max(1)
}

#[inline]
fn target_frames_for_ms_at(ms: f32, rate: u32) -> usize {
    (ms * rate as f32 / 1000.0).round().max(1.0) as usize
}

/// Soft backlog trim ceiling for a target: target + 55 ms.
#[inline]
fn trim_high_frames_at(target_frames: usize, rate: u32) -> usize {
    target_frames + (rate as usize * TRIM_MARGIN_MS) / 1_000
}

#[cfg(test)]
#[inline]
fn target_frames_for_ms(ms: f32) -> usize {
    target_frames_for_ms_at(ms, ENGINE_RATE)
}

#[cfg(test)]
#[inline]
fn trim_high_frames(target_frames: usize) -> usize {
    trim_high_frames_at(target_frames, ENGINE_RATE)
}

#[inline]
fn clamp_waveform_peak(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn peak_to_bits(value: f32) -> u32 {
    if value.is_finite() && value > 0.0 {
        value.to_bits()
    } else {
        0
    }
}

#[inline]
fn bits_to_peak(bits: u32) -> f32 {
    f32::from_bits(bits)
}

/// Converts normalized stereo frames (already divided by the two channels) at `rate` into
/// milliseconds. Do not pass raw interleaved sample counts here: that would double stereo.
#[inline]
fn frames_to_ms(frames: usize, rate: u32) -> f32 {
    frames as f32 * 1000.0 / rate as f32
}

pub struct InputStats {
    underruns: AtomicU64,
    overruns: AtomicU64,
    peak_left_accum: AtomicU32,
    peak_right_accum: AtomicU32,
    peak_left_latest: AtomicU32,
    peak_right_latest: AtomicU32,
    clip_latched: AtomicBool,
    buffer_ms: AtomicU32,
    /// Rolling 25 ms peak bins. Written by the render thread, read lock-free by the UI.
    waveform: [AtomicU32; INPUT_WAVEFORM_BINS],
    /// Index of the next bin slot to write (0..INPUT_WAVEFORM_BINS).
    waveform_cursor: AtomicU32,
    /// In-progress bin accumulator, persisted across render blocks.
    waveform_bin_peak: AtomicU32,
    waveform_bin_frames: AtomicU32,
    /// Lifecycle generation: bumped by the controller whenever a LIVE session is opened or the
    /// stream/device is torn down. Render detects mismatches and performs a full ring/DSP reset.
    session_generation: AtomicU64,
    /// Last generation the render-side InputBus actually drained/reset, used to suppress false
    /// startup overruns before the new session is ready.
    render_generation: AtomicU64,
    /// The deck's effective input mute. Written by control code; read by the render bus and by
    /// the capture callback, which reports no drops for a silenced deck.
    muted: AtomicBool,
}

impl Default for InputStats {
    fn default() -> Self {
        Self {
            underruns: AtomicU64::new(0),
            overruns: AtomicU64::new(0),
            peak_left_accum: AtomicU32::new(0),
            peak_right_accum: AtomicU32::new(0),
            peak_left_latest: AtomicU32::new(0),
            peak_right_latest: AtomicU32::new(0),
            clip_latched: AtomicBool::new(false),
            buffer_ms: AtomicU32::new(0),
            waveform: std::array::from_fn(|_| AtomicU32::new(0)),
            waveform_cursor: AtomicU32::new(0),
            waveform_bin_peak: AtomicU32::new(0),
            waveform_bin_frames: AtomicU32::new(0),
            session_generation: AtomicU64::new(0),
            render_generation: AtomicU64::new(0),
            muted: AtomicBool::new(false),
        }
    }
}

impl InputStats {
    pub fn underruns(&self) -> u64 {
        self.underruns.load(ORDER)
    }

    pub fn overruns(&self) -> u64 {
        self.overruns.load(ORDER)
    }

    /// Starts a brand-new capture session: clears every counter, peak, clip, buffer fill and
    /// waveform bin, then bumps the lifecycle generation observed by the render InputBus.
    pub(crate) fn begin_session(&self) -> u64 {
        let generation = self
            .session_generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        self.reset();
        self.clear_waveform();
        generation
    }

    #[inline]
    pub(crate) fn session_generation(&self) -> u64 {
        self.session_generation.load(Ordering::Acquire)
    }

    /// Marks that the render InputBus drained its ring and reset all DSP state for `generation`.
    pub(crate) fn mark_render_session(&self, generation: u64) {
        self.render_generation.store(generation, Ordering::Release);
    }

    /// True when the render side has already reset for this callback's session generation and
    /// the session is still current. Used to gate callback-side overrun reporting.
    #[inline]
    pub(crate) fn render_ready_for(&self, generation: u64) -> bool {
        self.session_generation.load(Ordering::Acquire) == generation
            && self.render_generation.load(Ordering::Acquire) == generation
    }

    #[inline]
    pub(crate) fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Release);
    }

    #[inline]
    pub(crate) fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Acquire)
    }

    /// Clears counters, the clip latch and both peak accumulators. Safe to call from the UI
    /// thread while the render callback is running. The rolling waveform history is intentionally
    /// preserved; use [`Self::clear_waveform`] to blank it explicitly.
    pub fn reset(&self) {
        self.underruns.store(0, ORDER);
        self.overruns.store(0, ORDER);
        self.peak_left_accum.store(0, ORDER);
        self.peak_right_accum.store(0, ORDER);
        self.peak_left_latest.store(0, ORDER);
        self.peak_right_latest.store(0, ORDER);
        self.clip_latched.store(false, ORDER);
        self.buffer_ms.store(0, ORDER);
    }

    /// Atomically returns the raw input peaks accumulated since the previous call and clears
    /// them. Levels are pre-mute linear magnitudes (typically 0..1, may exceed 1).
    pub fn take_peak_levels(&self) -> (f32, f32) {
        (
            bits_to_peak(self.peak_left_accum.swap(0, ORDER)),
            bits_to_peak(self.peak_right_accum.swap(0, ORDER)),
        )
    }

    /// Non-destructive read of the latest render-block peaks.
    #[allow(dead_code)]
    pub fn peak_levels(&self) -> (f32, f32) {
        (
            bits_to_peak(self.peak_left_latest.load(ORDER)),
            bits_to_peak(self.peak_right_latest.load(ORDER)),
        )
    }

    pub fn clip_latched(&self) -> bool {
        self.clip_latched.load(ORDER)
    }

    /// Latest measured jitter-buffer fill in milliseconds (0 when idle/disabled).
    pub fn buffer_ms(&self) -> f32 {
        bits_to_peak(self.buffer_ms.load(ORDER))
    }

    /// Fills `out` with chronological oldest-to-newest waveform peaks (newest at the end of
    /// the filled range), each clamped to a finite 0..=1. Up to
    /// `min(out.len(), INPUT_WAVEFORM_BINS)` bins are written and that count is returned; any
    /// remaining entries of `out` are zero-filled. Unwritten history slots read as zero, so the
    /// newest real bin always sits at the end of the requested slice.
    pub fn waveform_into(&self, out: &mut [f32]) -> usize {
        let count = out.len().min(INPUT_WAVEFORM_BINS);
        let cursor = self.waveform_cursor.load(Ordering::Acquire) as usize % INPUT_WAVEFORM_BINS;
        let start = (cursor + INPUT_WAVEFORM_BINS - count) % INPUT_WAVEFORM_BINS;
        for (index, slot) in out.iter_mut().take(count).enumerate() {
            let position = (start + index) % INPUT_WAVEFORM_BINS;
            let bits = self.waveform[position].load(ORDER);
            *slot = clamp_waveform_peak(f32::from_bits(bits));
        }
        for slot in out.iter_mut().skip(count) {
            *slot = 0.0;
        }
        count
    }

    /// Clears the rolling waveform ring, its write cursor and the in-progress bin accumulator.
    pub fn clear_waveform(&self) {
        for bin in &self.waveform {
            bin.store(0, ORDER);
        }
        self.waveform_cursor.store(0, Ordering::Release);
        self.waveform_bin_peak.store(0, ORDER);
        self.waveform_bin_frames.store(0, ORDER);
    }

    fn push_waveform_bin(&self, peak: f32) {
        let cursor = self.waveform_cursor.load(ORDER) as usize % INPUT_WAVEFORM_BINS;
        self.waveform[cursor].store(clamp_waveform_peak(peak).to_bits(), ORDER);
        self.waveform_cursor.store(
            ((cursor + 1) % INPUT_WAVEFORM_BINS) as u32,
            Ordering::Release,
        );
    }

    fn record_underrun(&self) {
        self.underruns.fetch_add(1, ORDER);
    }

    fn record_overrun(&self) {
        self.overruns.fetch_add(1, ORDER);
    }

    fn record_block(&self, left: f32, right: f32, fill_ms: f32) {
        let left = peak_to_bits(left);
        let right = peak_to_bits(right);
        self.peak_left_accum.fetch_max(left, ORDER);
        self.peak_right_accum.fetch_max(right, ORDER);
        self.peak_left_latest.store(left, ORDER);
        self.peak_right_latest.store(right, ORDER);
        let fill = if fill_ms.is_finite() && fill_ms > 0.0 {
            fill_ms.to_bits()
        } else {
            0
        };
        self.buffer_ms.store(fill, ORDER);
    }
}

#[derive(Clone, Copy)]
enum FadeState {
    Steady,
    Out { remaining: usize, from: [f32; 2] },
    In { remaining: usize, from: [f32; 2] },
    Silent,
}

/// Unsmoothed fill-servo target drift for a measured ring fill.
///
/// Positive means the buffer is above target and the render resampler must consume faster
/// (step = 1 + drift > 1.0); negative means below target and it must consume slower
/// (step = 1 + drift < 1.0). The deadband and clamp keep correction gentle.
fn servo_wanted_drift(available_frames: usize, target_frames: usize) -> f32 {
    let target = target_frames.max(1) as f32;
    let error = (available_frames as f32 - target) / target;
    if error > SERVO_DEADBAND {
        ((error - SERVO_DEADBAND) * SERVO_GAIN).clamp(-MAX_DRIFT, MAX_DRIFT)
    } else if error < -SERVO_DEADBAND {
        ((error + SERVO_DEADBAND) * SERVO_GAIN).clamp(-MAX_DRIFT, MAX_DRIFT)
    } else {
        0.0
    }
}

/// A stereo live-input jitter buffer drained by the render callback at block boundaries.
pub struct InputBus {
    consumer: Consumer<f32>,
    stats: Arc<InputStats>,
    buffer: Box<[f32]>,
    frames: usize,
    sample_rate: u32,
    /// Configured jitter-buffer target in milliseconds, kept across rate changes.
    target_ms: f32,
    target_frames: usize,
    primed: bool,
    starved: bool,
    need_full_prefill: bool,
    outage_frames: usize,
    prev: [f32; 2],
    cur: [f32; 2],
    phase: f32,
    drift: f32,
    fade: FadeState,
    last_out: [f32; 2],
    /// This block's mute target, from [`InputStats`]. Applied with a short click-free ramp while
    /// the ring, prefill and resampler keep running, so unmuting is instant.
    muted: bool,
    muted_gain: f32,
    hpf_left: Biquad,
    hpf_right: Biquad,
    hpf_hz: f32,
    hpf_active: bool,
    hpf_wet: f32,
    /// Phono correction for a turntable without a preamp. First in the chain, before the HPF.
    riaa: LiveRiaa,
    /// Stereo width as a 0..=1 side-gain fraction (1.0 = 100% stereo, 0.0 = mono).
    width: f32,
    /// InputStats session generation this bus has fully reset/drained for.
    session_generation: u64,
    /// A session reset or teardown still has stale ring samples beyond this block's budget.
    drain_pending: bool,
}

impl InputBus {
    pub fn new(consumer: Consumer<f32>, stats: Arc<InputStats>) -> Self {
        let session_generation = stats.session_generation();
        Self {
            consumer,
            stats,
            buffer: vec![0.0; MAX_INPUT_BLOCK_FRAMES * 2].into_boxed_slice(),
            frames: 0,
            sample_rate: ENGINE_RATE,
            target_ms: DEFAULT_LIVE_BUFFER_MS,
            target_frames: target_frames_for_ms_at(DEFAULT_LIVE_BUFFER_MS, ENGINE_RATE),
            primed: false,
            starved: false,
            need_full_prefill: true,
            outage_frames: 0,
            prev: [0.0, 0.0],
            cur: [0.0, 0.0],
            phase: 0.0,
            drift: 0.0,
            fade: FadeState::Silent,
            last_out: [0.0, 0.0],
            muted: false,
            muted_gain: 1.0,
            hpf_left: Biquad::identity(),
            hpf_right: Biquad::identity(),
            hpf_hz: 0.0,
            hpf_active: false,
            hpf_wet: 0.0,
            riaa: LiveRiaa::new(ENGINE_RATE),
            width: 1.0,
            session_generation,
            drain_pending: false,
        }
    }

    #[cfg(test)]
    pub fn set_muted(&mut self, muted: bool) {
        self.stats.set_muted(muted);
    }

    #[allow(dead_code)]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    #[inline]
    fn fade_frames(&self) -> usize {
        frames_for_ms(self.sample_rate, FADE_MS)
    }

    #[inline]
    fn mute_ramp_frames(&self) -> usize {
        frames_for_ms(self.sample_rate, MUTE_RAMP_MS)
    }

    #[inline]
    fn long_outage_frames(&self) -> usize {
        frames_for_ms(self.sample_rate, LONG_OUTAGE_MS)
    }

    #[inline]
    fn waveform_bin_frames(&self) -> usize {
        frames_for_ms(self.sample_rate, WAVEFORM_BIN_MS)
    }

    /// Switches the bus to a different engine rate. Call off the audio thread while no stream
    /// renders. Keeps the configured buffer target, HPF cutoff and stereo width, recalculates
    /// their frame counts, resets the jitter/fade/filter state and counters, and drops audio
    /// already in the ring that was resampled for the old rate.
    pub fn set_sample_rate(&mut self, rate: u32) {
        if rate == 0 || rate == self.sample_rate {
            return;
        }
        self.sample_rate = rate;
        self.riaa.set_sample_rate(rate);
        self.target_frames = target_frames_for_ms_at(self.target_ms, rate);
        self.muted = self.stats.is_muted();
        self.clear_state();
        while self.consumer.pop().is_ok() {}
        self.drain_pending = false;
        // Reset counters and partial waveform state without bumping the session generation, so a
        // feed reopened by the controller at the new rate stays current regardless of call order.
        self.stats.reset();
        self.stats.clear_waveform();
    }

    /// Sets the jitter-buffer target in milliseconds, clamped to 15..=80 ms (default 25 ms).
    /// The prefill threshold and soft trim ceiling scale with the target; an existing stream
    /// glides to the new target through the fill servo or the click-free crossfade trim.
    pub fn set_buffer_target_ms(&mut self, ms: f32) {
        let ms = clamp_live_buffer_ms(ms);
        self.target_ms = ms;
        self.target_frames = target_frames_for_ms_at(ms, self.sample_rate);
    }

    /// Sets the live-input high-pass cutoff. Non-finite values or anything below 20 Hz (including
    /// 0) switch the filter OFF and bypass it with reset state; other values clamp to 20..=150 Hz.
    /// Engaging from OFF resets the filter and fades the filtered signal in over ~4 ms so there is
    /// no stale-state transient. Changing cutoff while active preserves filter state.
    pub fn set_hpf_hz(&mut self, hz: f32) {
        let hz = clamp_live_hpf_hz(hz);
        if hz <= 0.0 {
            self.hpf_left.reset();
            self.hpf_right.reset();
            self.hpf_hz = 0.0;
            self.hpf_active = false;
            self.hpf_wet = 0.0;
            return;
        }
        if !self.hpf_active {
            self.hpf_left = Biquad::highpass(self.sample_rate as f32, hz, HPF_Q);
            self.hpf_right = Biquad::highpass(self.sample_rate as f32, hz, HPF_Q);
            self.hpf_hz = hz;
            self.hpf_active = true;
            self.hpf_wet = 0.0;
        } else if (hz - self.hpf_hz).abs() > 0.01 {
            self.hpf_left
                .set_highpass(self.sample_rate as f32, hz, HPF_Q);
            self.hpf_right
                .set_highpass(self.sample_rate as f32, hz, HPF_Q);
            self.hpf_hz = hz;
        }
    }

    /// Switches the software phono correction. The change fades, so it never clicks.
    pub fn set_riaa(&mut self, enabled: bool) {
        self.riaa.set_enabled(enabled);
    }

    /// Sets stereo width: 0% = mono sum, 100% = unchanged stereo. Values clamp to 0..=100;
    /// non-finite values fall back to 100%.
    pub fn set_width_pct(&mut self, pct: f32) {
        self.width = clamp_live_width_pct(pct) / 100.0;
    }

    #[inline]
    fn available_frames(&self) -> usize {
        self.consumer.slots() / INPUT_CHANNELS
    }

    fn pop_frame(&mut self) -> Option<[f32; 2]> {
        // Ring data is strictly frame-aligned: only complete stereo pairs are popped. Any
        // partially pushed pair simply leaves slots() odd and waits for its right sample.
        if self.consumer.slots() < INPUT_CHANNELS {
            return None;
        }
        let Ok(left) = self.consumer.pop() else {
            return None;
        };
        let Ok(right) = self.consumer.pop() else {
            return None;
        };
        Some([sanitize_sample(left), sanitize_sample(right)])
    }

    fn discard_frames(&mut self, mut frames: usize) {
        while frames > 0 {
            if self.consumer.slots() < INPUT_CHANNELS {
                break;
            }
            if self.consumer.pop().is_err() {
                break;
            }
            if self.consumer.pop().is_err() {
                break;
            }
            frames -= 1;
        }
    }

    /// Discards at most one block's worth of stale samples. Returns true when the ring is empty
    /// (including any stray unpaired sample) after the drain.
    fn drain_ring_bounded(&mut self) -> bool {
        let mut budget = INPUT_DRAIN_FRAMES_PER_BLOCK * INPUT_CHANNELS;
        while budget > 0 {
            if self.consumer.pop().is_err() {
                break;
            }
            budget -= 1;
        }
        self.consumer.slots() == 0
    }

    /// Rebuilds the HPF with zero z1/z2 state and finite sanitized coefficients, preserving its
    /// configured active/cutoff. `wet` resets so re-enable fades the filter in click-free.
    fn reset_hpf_state(&mut self) {
        self.hpf_wet = 0.0;
        let hz = clamp_live_hpf_hz(self.hpf_hz);
        if self.hpf_active && hz > 0.0 {
            self.hpf_left = Biquad::highpass(self.sample_rate as f32, hz, HPF_Q);
            self.hpf_right = Biquad::highpass(self.sample_rate as f32, hz, HPF_Q);
            self.hpf_hz = hz;
        } else {
            self.hpf_left = Biquad::identity();
            self.hpf_right = Biquad::identity();
            self.hpf_hz = 0.0;
            self.hpf_active = false;
        }
    }

    /// Clears DSP/jitter state without touching the capture ring.
    fn clear_state(&mut self) {
        self.frames = 0;
        self.primed = false;
        self.starved = false;
        self.need_full_prefill = true;
        self.outage_frames = 0;
        self.prev = [0.0, 0.0];
        self.cur = [0.0, 0.0];
        self.phase = 0.0;
        self.drift = 0.0;
        self.fade = FadeState::Silent;
        self.last_out = [0.0, 0.0];
        self.muted_gain = if self.muted { 0.0 } else { 1.0 };
        self.riaa.reset();
        self.reset_hpf_state();
    }

    /// Full clean reset when the capture session changes: clear DSP state and mark the stale
    /// ring backlog for bounded draining across upcoming blocks. Render-ready is acknowledged
    /// only once the ring has actually drained.
    fn reset_session(&mut self, generation: u64) {
        self.clear_state();
        self.session_generation = generation;
        self.drain_pending = true;
        self.stats.clear_waveform();
        self.stats.record_block(0.0, 0.0, 0.0);
    }

    fn teardown(&mut self) {
        self.clear_state();
        self.stats.clear_waveform();
    }

    fn update_servo(&mut self, available: usize) {
        let wanted = servo_wanted_drift(available, self.target_frames);
        self.drift += (wanted - self.drift) * SERVO_SMOOTH;
    }

    /// Renders exactly `frames` stereo frames from the live-input jitter buffer.
    ///
    /// A deck in FILE mode passes `enabled = false` for full teardown: stale capture frames are
    /// drained, output is silenced and the prefill/resampler/fade state is reset without counting
    /// an underrun.
    pub fn read_block(&mut self, frames: usize, enabled: bool) {
        self.muted = self.stats.is_muted();
        // A new controller session always gets a fresh logical ring and DSP state. This also
        // covers rapid LIVE -> FILE -> LIVE toggles where the render thread never observed the
        // intermediate disabled block. Stale ring samples are drained with a strict per-block
        // budget while output remains silent.
        let session = self.stats.session_generation();
        if session != self.session_generation {
            self.reset_session(session);
        }
        self.frames = frames.min(MAX_INPUT_BLOCK_FRAMES);
        let frame_count = self.frames;
        let needed = frame_count * 2;
        self.buffer[..needed].fill(0.0);

        if !enabled {
            self.teardown();
            let empty = self.drain_ring_bounded();
            self.drain_pending = !empty;
            if empty && self.session_generation == self.stats.session_generation() {
                self.stats.mark_render_session(self.session_generation);
            }
            self.stats.record_block(0.0, 0.0, 0.0);
            return;
        }

        if self.drain_pending {
            if !self.drain_ring_bounded() {
                self.clear_state();
                self.stats.record_block(0.0, 0.0, 0.0);
                return;
            }
            self.drain_pending = false;
            if self.session_generation == self.stats.session_generation() {
                self.stats.mark_render_session(self.session_generation);
            }
        }

        let fade_frames = self.fade_frames();
        let waveform_bin_frames = self.waveform_bin_frames();
        if frame_count == 0 {
            let fill_ms = frames_to_ms(self.available_frames(), self.sample_rate);
            self.stats.record_block(0.0, 0.0, fill_ms);
            return;
        }

        let trim_high = trim_high_frames_at(self.target_frames, self.sample_rate);
        if !self.primed {
            let available = self.available_frames();
            if available > trim_high {
                let excess = available.saturating_sub(self.target_frames);
                self.discard_frames(excess);
                self.drift = 0.0;
            }
            let available = self.available_frames();
            let long_outage = self.outage_frames >= self.long_outage_frames();
            let short_resume = (self.target_frames / 2).max(1);
            let threshold = if self.need_full_prefill || !self.starved || long_outage {
                self.target_frames
            } else {
                short_resume
            };
            if available >= threshold
                && available >= 2
                && let Some(first) = self.pop_frame()
            {
                let second = self.pop_frame().unwrap_or(first);
                self.prev = first;
                self.cur = second;
                self.phase = 0.0;
                self.drift = 0.0;
                self.primed = true;
                self.starved = false;
                self.need_full_prefill = false;
                self.outage_frames = 0;
                let from = self.last_out;
                self.fade = FadeState::In {
                    remaining: fade_frames,
                    from,
                };
            }
            // Startup / re-open grace: never count UR while waiting for the first prefill.
            // WASAPI / virtual-cable startup latency is normal and must not trip DROPS.
        } else {
            let available = self.available_frames();
            if available > trim_high {
                let excess = available.saturating_sub(self.target_frames);
                self.discard_frames(excess);
                if let Some(first) = self.pop_frame() {
                    let second = self.pop_frame().unwrap_or(first);
                    self.prev = first;
                    self.cur = second;
                    self.phase = 0.0;
                    self.drift = 0.0;
                    let from = self.last_out;
                    self.fade = FadeState::In {
                        remaining: fade_frames,
                        from,
                    };
                }
            }
            let available = self.available_frames();
            self.update_servo(available);
        }

        let mut block_peak_left = 0.0f32;
        let mut block_peak_right = 0.0f32;
        // The ring has already been resampled to the engine rate by FeedState (capture_rate /
        // engine_rate, not inverted), so the base consumption ratio here is exactly 1.0 ring
        // frame per output frame. Positive servo drift raises the step above 1.0 to consume
        // more ring frames and drain an over-full buffer; negative drift slows consumption to
        // refill a low buffer.
        let step = 1.0 + self.drift;
        let target_mute = if self.muted { 0.0 } else { 1.0 };
        let mute_step = 1.0 / self.mute_ramp_frames() as f32;
        // Waveform history accumulates pre-mute raw input peaks into 25 ms bins. The in-progress
        // bin lives in InputStats so teardown/clear_waveform can reset it atomically with the ring.
        let mut waveform_peak = bits_to_peak(self.stats.waveform_bin_peak.load(ORDER));
        let mut waveform_frames = self.stats.waveform_bin_frames.load(ORDER) as usize;
        if waveform_frames >= waveform_bin_frames {
            waveform_frames = 0;
            waveform_peak = 0.0;
        }
        let hpf_fade_step = 1.0 / fade_frames as f32;

        for index in 0..frame_count {
            let mut raw = [0.0f32, 0.0f32];
            if self.primed {
                while self.phase >= 1.0 {
                    match self.pop_frame() {
                        Some(next) => {
                            self.prev = self.cur;
                            self.cur = next;
                            self.phase -= 1.0;
                        }
                        None => {
                            self.primed = false;
                            self.starved = true;
                            self.outage_frames = 0;
                            // Only count dropouts after playback had actually prefilled and the
                            // stream is unmuted. Muted/idle stalls must not trip DROPS.
                            if !self.muted {
                                self.stats.record_underrun();
                            }
                            self.fade = FadeState::Out {
                                remaining: fade_frames,
                                from: self.last_out,
                            };
                            break;
                        }
                    }
                }
                if self.primed {
                    let position = self.phase.clamp(0.0, 1.0);
                    let left = self.prev[0] + (self.cur[0] - self.prev[0]) * position;
                    let right = self.prev[1] + (self.cur[1] - self.prev[1]) * position;
                    raw = [sanitize_sample(left), sanitize_sample(right)];
                    self.phase += step;
                }
            }

            // Waveform samples the raw interpolated input before fade, HPF, width and mute so
            // incoming audio stays visible while muted/outage-faded. Bins advance on every
            // rendered frame, recording zeros during silence/underrun so the display scrolls.
            let raw_peak = raw[0].abs().max(raw[1].abs());
            if raw_peak > waveform_peak {
                waveform_peak = raw_peak;
            }
            waveform_frames += 1;
            if waveform_frames >= waveform_bin_frames {
                self.stats.push_waveform_bin(waveform_peak);
                waveform_peak = 0.0;
                waveform_frames = 0;
            }

            let corrected = self.riaa.process(raw);

            // 12 dB/oct Butterworth high-pass before fade/width/mute. OFF bypasses bit-exactly.
            let filtered = if self.hpf_active {
                let wet_left = sanitize_sample(self.hpf_left.process(corrected[0]));
                let wet_right = sanitize_sample(self.hpf_right.process(corrected[1]));
                if self.hpf_wet >= 1.0 {
                    [wet_left, wet_right]
                } else {
                    self.hpf_wet = (self.hpf_wet + hpf_fade_step).min(1.0);
                    let blend = self.hpf_wet;
                    [
                        corrected[0] + (wet_left - corrected[0]) * blend,
                        corrected[1] + (wet_right - corrected[1]) * blend,
                    ]
                }
            } else {
                corrected
            };

            let shaped = match self.fade {
                FadeState::Steady => filtered,
                FadeState::Out { remaining, from } => {
                    let gain = remaining as f32 / fade_frames as f32;
                    let out = [from[0] * gain, from[1] * gain];
                    if remaining <= 1 {
                        self.fade = FadeState::Silent;
                    } else {
                        self.fade = FadeState::Out {
                            remaining: remaining - 1,
                            from,
                        };
                    }
                    out
                }
                FadeState::In { remaining, from } => {
                    let progress = (fade_frames - remaining) as f32 / fade_frames as f32;
                    let out = [
                        filtered[0] * progress + from[0] * (1.0 - progress),
                        filtered[1] * progress + from[1] * (1.0 - progress),
                    ];
                    if remaining <= 1 {
                        self.fade = FadeState::Steady;
                    } else {
                        self.fade = FadeState::In {
                            remaining: remaining - 1,
                            from,
                        };
                    }
                    out
                }
                FadeState::Silent => [0.0, 0.0],
            };

            let abs_left = raw[0].abs();
            let abs_right = raw[1].abs();
            if abs_left > block_peak_left {
                block_peak_left = abs_left;
            }
            if abs_right > block_peak_right {
                block_peak_right = abs_right;
            }
            if abs_left >= 1.0 || abs_right >= 1.0 {
                self.stats.clip_latched.store(true, ORDER);
            }

            self.last_out = shaped;

            if self.muted_gain < target_mute {
                self.muted_gain = (self.muted_gain + mute_step).min(target_mute);
                if target_mute - self.muted_gain <= 1.0e-6 {
                    self.muted_gain = target_mute;
                }
            } else if self.muted_gain > target_mute {
                self.muted_gain = (self.muted_gain - mute_step).max(target_mute);
                if self.muted_gain - target_mute <= 1.0e-6 {
                    self.muted_gain = target_mute;
                }
            }

            let stereo = apply_width(shaped, self.width);
            let offset = index * 2;
            self.buffer[offset] = sanitize_sample(stereo[0]) * self.muted_gain;
            self.buffer[offset + 1] = sanitize_sample(stereo[1]) * self.muted_gain;

            if !self.primed && self.starved {
                self.outage_frames = self.outage_frames.saturating_add(1);
            }
        }

        self.stats
            .waveform_bin_peak
            .store(peak_to_bits(waveform_peak), ORDER);
        self.stats
            .waveform_bin_frames
            .store(waveform_frames as u32, ORDER);

        let fill_ms = frames_to_ms(self.available_frames(), self.sample_rate);
        self.stats
            .record_block(block_peak_left, block_peak_right, fill_ms);
    }

    #[inline]
    pub fn frame(&self, index: usize) -> [f32; 2] {
        if index >= self.frames {
            return [0.0, 0.0];
        }
        let offset = index * 2;
        [self.buffer[offset], self.buffer[offset + 1]]
    }
}

/// Mid/side stereo width. 100% returns the input unchanged; 0% produces an identical mono sum.
#[inline]
fn apply_width(sample: [f32; 2], width: f32) -> [f32; 2] {
    if width >= 1.0 {
        return sample;
    }
    let mid = (sample[0] + sample[1]) * 0.5;
    if width <= 0.0 {
        return [mid, mid];
    }
    let side = (sample[0] - sample[1]) * 0.5 * width;
    [mid + side, mid - side]
}

/// Callback-side writer for one `InputBus`: resamples a stereo pair to the engine rate.
pub(crate) struct FeedState {
    producer: Producer<f32>,
    stats: Arc<InputStats>,
    phase: f32,
    last: [f32; 2],
    primed: bool,
    /// Session generation captured by the callback; stale callbacks are rejected.
    session_gen: u64,
    /// Actual capture format of the current session. Reset to 0 on reopen so a changed device
    /// format is adopted cleanly instead of reusing stale rate/channel values.
    source_rate: u32,
    channels: u16,
    /// Engine rate this feed resamples into. Updated by the controller when the engine rate
    /// changes; defaults to the 48 kHz engine rate.
    engine_rate: u32,
}

#[inline]
fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-MAX_INPUT_SAMPLE, MAX_INPUT_SAMPLE)
    } else {
        0.0
    }
}

impl FeedState {
    pub(crate) fn new(producer: Producer<f32>, stats: Arc<InputStats>) -> Self {
        Self {
            producer,
            stats,
            phase: 0.0,
            last: [0.0, 0.0],
            primed: false,
            session_gen: 0,
            source_rate: 0,
            channels: 0,
            engine_rate: ENGINE_RATE,
        }
    }

    /// Changes the engine rate this feed resamples to. Resets interpolation state so no stale
    /// phase or previous frame from the old rate leaks into the new one.
    pub(crate) fn set_engine_rate(&mut self, rate: u32) {
        if rate == 0 || rate == self.engine_rate {
            return;
        }
        self.engine_rate = rate;
        self.reset_resampler();
    }

    /// False once the slot left this session, so a callback already under way writes nothing.
    pub(crate) fn is_current(&self) -> bool {
        self.stats.session_generation() == self.session_gen
    }

    fn reset_for_session(&mut self, session_gen: u64) {
        self.reset_resampler();
        self.session_gen = session_gen;
        self.source_rate = 0;
        self.channels = 0;
    }

    /// Adopts a changed capture format (reopen/device switch) by resetting interpolation state.
    fn configure_format(&mut self, source_rate: u32, channels: u16) {
        if self.source_rate != source_rate || self.channels != channels {
            self.reset_resampler();
            self.source_rate = source_rate;
            self.channels = channels;
        }
    }

    /// Strictly paired stereo frame push: both f32 samples are written together or neither.
    #[inline]
    fn push_frame(&mut self, left: f32, right: f32) -> bool {
        if self.producer.slots() < INPUT_CHANNELS {
            return false;
        }
        let _ = self.producer.push(left);
        let _ = self.producer.push(right);
        true
    }

    pub(crate) fn push_samples(&mut self, samples: &[f32], source_rate: u32, channels: u16) {
        if source_rate == 0 || channels == 0 || samples.len() < usize::from(channels) {
            return;
        }
        self.configure_format(source_rate, channels);
        let channels = usize::from(channels.max(1));
        // Capture-to-output resampling ratio. step > 1.0 (e.g. 96 kHz -> 48 kHz) consumes more
        // source frames per output frame; step < 1.0 (44.1 kHz -> 48 kHz) emits more output
        // frames per source frame. Equal rates give step 1.0 and exact pass-through. The
        // InputBus then sees a ring already at the engine rate.
        let step = source_rate as f32 / self.engine_rate as f32;
        let mut overrun_recorded = false;

        for frame in samples.chunks_exact(channels) {
            let left = sanitize_sample(frame[0]);
            let right = frame.get(1).copied().map_or(left, sanitize_sample);

            if !self.primed {
                self.last = [left, right];
                self.primed = true;
                continue;
            }

            let mut overrun = false;
            while self.phase < 1.0 {
                let l = sanitize_sample(self.last[0] + (left - self.last[0]) * self.phase);
                let r = sanitize_sample(self.last[1] + (right - self.last[1]) * self.phase);
                if !self.push_frame(l, r) {
                    // Suppress false OR during startup before the render bus has reset for this
                    // session, and while the deck is muted.
                    if !overrun_recorded
                        && self.stats.render_ready_for(self.session_gen)
                        && !self.stats.is_muted()
                    {
                        self.stats.record_overrun();
                        overrun_recorded = true;
                    }
                    overrun = true;
                    break;
                }
                self.phase += step;
            }
            if overrun {
                // Keep phase non-negative after an overrun so subsequent frames never extrapolate.
                self.phase = 0.0;
                self.primed = false;
            } else {
                self.phase -= 1.0;
                self.last = [left, right];
            }
        }
    }

    fn reset_resampler(&mut self) {
        self.phase = 0.0;
        self.last = [0.0, 0.0];
        self.primed = false;
    }
}

/// How long a running stream may take to hand back a slot's ring before it counts as stalled.
const DETACH_TIMEOUT: Duration = Duration::from_secs(1);
/// First wait before a lost turntable stream is opened again; doubles up to `INPUT_RETRY_MAX`.
const INPUT_RETRY_INITIAL: Duration = Duration::from_secs(2);
const INPUT_RETRY_MAX: Duration = Duration::from_secs(30);
/// A stream that runs this long resets its retry delay to `INPUT_RETRY_INITIAL`.
const INPUT_STABLE_RUN: Duration = Duration::from_secs(10);

/// The device, channels and purpose a capture slot is connected to.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CaptureRoute {
    id: String,
    pair: ChannelPair,
    /// Whether the slot reads raw samples through a DVS ring. Timecode and THRU both do, so
    /// changing between them keeps the stream.
    raw: bool,
}

/// The route a capture slot's settings resolve to right now.
#[derive(Clone)]
struct ResolvedRoute {
    route: CaptureRoute,
    name: String,
    /// Channels the device advertises.
    channels: u16,
    fallback: bool,
}

/// What a deck slot remembers while it has no stream, so it can come back on its own.
struct Waiting {
    /// The route that was lost or refused to open, or `None` when nothing connected yet.
    lost: Option<CaptureRoute>,
    /// The slot was streaming before this wait, so a LIVE deck stays LIVE through it.
    was_streaming: bool,
    /// Device IDs that were in the list when the stream was lost.
    ids_at_loss: Vec<String>,
    /// Earliest time the next open may be tried.
    next_open: Instant,
    /// Whether the awaited device was present in the list at the last check.
    was_present: bool,
    /// When this wait began, so the engine can slow scans after half a minute.
    since: Instant,
}

struct CaptureStream {
    id: String,
    heard: [bool; CAPTURE_SLOTS],
    /// When a slot left while its ring is still with the callback.
    detaching: [Option<Instant>; CAPTURE_SLOTS],
    reported_xruns: u64,
    open: OpenCapture,
}

impl CaptureStream {
    fn is_heard(&self) -> bool {
        self.heard.contains(&true)
    }
}

enum Connection {
    Open,
    /// The slot's ring is still on its way back from its last stream. The next sync retries.
    Waiting,
}

/// Runs the capture streams for both decks and the Mic. Ring producers live in the callback that
/// feeds them and return here through its retire ring, so nothing on this side waits for a
/// running callback.
pub struct LiveInputController {
    host: CaptureHost,
    /// `InputBus` feeds that are not lent to a stream.
    feeds: [Option<FeedState>; CAPTURE_SLOTS],
    dvs: [Option<DvsCapture>; CAPTURE_SLOTS],
    stats: [Arc<InputStats>; CAPTURE_SLOTS],
    devices: Vec<InputDeviceInfo>,
    desired: [InputAssignment; CAPTURE_SLOTS],
    live: [bool; CAPTURE_SLOTS],
    /// One per device in use.
    streams: Vec<CaptureStream>,
    /// Stopped streams whose callback has not been released yet.
    closing: Vec<CaptureControl>,
    /// The route each slot was last connected to. Kept when that failed, so a broken device
    /// is not retried on every poll.
    connected: [Option<CaptureRoute>; CAPTURE_SLOTS],
    /// The resolved route each healthy slot is using, kept across list and engine rate changes.
    targets: [Option<ResolvedRoute>; CAPTURE_SLOTS],
    /// Deck slots waiting for their device or a retry.
    waiting: [Option<Waiting>; CAPTURE_SLOTS],
    /// Current retry delay per slot, doubling after each failure.
    retry_delay: [Duration; CAPTURE_SLOTS],
    /// When a healthy stream last started, for the steady-run delay reset.
    running_since: [Option<Instant>; CAPTURE_SLOTS],
    /// Set by a user change (device, pair, mode or LIVE switch), cleared by `sync`.
    dirty: [bool; CAPTURE_SLOTS],
    state: [CaptureState; CAPTURE_SLOTS],
    detach_timeout: Duration,
    /// Engine rate the capture feeds resample to. Defaults to the 48 kHz engine rate.
    engine_rate: u32,
}

impl LiveInputController {
    pub fn new(
        producers: [Producer<f32>; CAPTURE_SLOTS],
        stats: [Arc<InputStats>; CAPTURE_SLOTS],
        host: CaptureHost,
    ) -> Self {
        let mut slot_stats = stats.iter();
        let feeds = producers.map(|producer| {
            slot_stats
                .next()
                .map(|stats| FeedState::new(producer, stats.clone()))
        });
        Self {
            devices: (host.list)(),
            host,
            feeds,
            dvs: std::array::from_fn(|_| None),
            stats,
            desired: Default::default(),
            live: [false; CAPTURE_SLOTS],
            streams: Vec::new(),
            closing: Vec::new(),
            connected: std::array::from_fn(|_| None),
            targets: std::array::from_fn(|_| None),
            waiting: std::array::from_fn(|_| None),
            retry_delay: [INPUT_RETRY_INITIAL; CAPTURE_SLOTS],
            running_since: [None; CAPTURE_SLOTS],
            dirty: [true; CAPTURE_SLOTS],
            state: Default::default(),
            detach_timeout: DETACH_TIMEOUT,
            engine_rate: ENGINE_RATE,
        }
    }

    /// Changes the engine sample rate. Running captures are closed and the wanted ones reopened
    /// through the normal sync path, keeping each slot's assignment, mode and live state, so
    /// every feed resamples to the new rate. Call off the audio thread.
    pub fn set_engine_rate(&mut self, rate: u32) {
        if rate == 0 || rate == self.engine_rate {
            return;
        }
        self.engine_rate = rate;
        for feed in self.feeds.iter_mut().flatten() {
            feed.set_engine_rate(rate);
        }
        for slot in 0..CAPTURE_SLOTS {
            let heard = self.streams.iter().any(|stream| stream.heard[slot]);
            if self.connected[slot].is_some() || heard {
                // Reopen the same device, even if the system default has changed since.
                let target = self.targets[slot].take();
                self.disconnect(slot);
                self.targets[slot] = target;
            }
        }
        self.sync();
    }

    #[allow(dead_code)]
    pub fn engine_rate(&self) -> u32 {
        self.engine_rate
    }

    pub fn devices(&self) -> Vec<InputDeviceInfo> {
        self.devices.clone()
    }

    pub fn refresh_devices(&mut self) {
        self.devices = (self.host.list)();
    }

    /// Chooses a slot's device by name or ID and leaves its channels and mode alone.
    pub fn set_device(&mut self, deck: usize, name: Option<String>) {
        if let Some(desired) = self.desired.get_mut(deck) {
            desired.device = name.map(DeviceRef::from_name);
        }
        if deck < CAPTURE_SLOTS {
            self.clear_waiting(deck);
            self.dirty[deck] = true;
        }
    }

    pub fn device(&self, deck: usize) -> Option<&str> {
        self.desired
            .get(deck)?
            .device
            .as_ref()
            .map(|device| device.name.as_str())
    }

    /// Chooses a slot's device, channels and mode. Takes effect on the next [`Self::sync`].
    #[allow(dead_code)]
    pub fn set_assignment(&mut self, slot: usize, assignment: InputAssignment) {
        if slot >= CAPTURE_SLOTS {
            return;
        }
        if self.desired[slot] == assignment
            && let Some(waiting) = &mut self.waiting[slot]
        {
            // APPLY with the same choice means "try now". Forgetting what was lost could let
            // another device stand in for the turntable.
            waiting.next_open = Instant::now();
            self.retry_delay[slot] = INPUT_RETRY_INITIAL;
            return;
        }
        self.desired[slot] = assignment;
        self.clear_waiting(slot);
        self.dirty[slot] = true;
    }

    /// Changes only what a slot's input is for. Takes effect on the next [`Self::sync`].
    pub fn set_mode(&mut self, slot: usize, mode: InputMode) {
        if let Some(desired) = self.desired.get_mut(slot) {
            if desired.mode == mode {
                return;
            }
            desired.mode = mode;
        } else {
            return;
        }
        self.clear_waiting(slot);
        self.dirty[slot] = true;
    }

    /// Whether a slot needs an open stream: in LIVE, or on a deck that reads a turntable. A FILE
    /// deck in a DVS mode captures without being LIVE.
    fn wants_stream(&self, slot: usize) -> bool {
        self.live[slot] || (slot != CAPTURE_MIC && self.desired[slot].mode != InputMode::Live)
    }

    /// A deck that wants a stream, LIVE or for a turntable, is brought back on its own. The Mic
    /// stays off after a loss.
    fn can_await_return(&self, slot: usize) -> bool {
        (slot == CAPTURE_DECK_A || slot == CAPTURE_DECK_B) && self.wants_stream(slot)
    }

    fn clear_waiting(&mut self, slot: usize) {
        if slot < CAPTURE_SLOTS {
            self.waiting[slot] = None;
            self.retry_delay[slot] = INPUT_RETRY_INITIAL;
        }
    }

    /// A LIVE deck whose running stream was lost and that resumes by itself. It is silent
    /// meanwhile and must not be returned to FILE.
    pub(crate) fn is_reconnecting(&self, slot: usize) -> bool {
        self.is_live(slot)
            && self.can_await_return(slot)
            && self.waiting[slot]
                .as_ref()
                .is_some_and(|waiting| waiting.was_streaming)
    }

    /// A deck slot with no stream that is waiting for its input device to come back.
    pub fn waiting_for_turntable(&self, slot: usize) -> bool {
        slot < CAPTURE_SLOTS && self.waiting[slot].is_some() && self.can_await_return(slot)
    }

    /// True while at least one deck input is missing and a scan could find it.
    pub fn needs_device_scan(&self) -> bool {
        (0..CAPTURE_SLOTS).any(|slot| self.waiting_for_turntable(slot))
    }

    /// How long the oldest waiting slot has been without its device.
    pub(crate) fn longest_wait(&self, now: Instant) -> Option<Duration> {
        (0..CAPTURE_SLOTS)
            .filter(|&slot| self.waiting_for_turntable(slot))
            .filter_map(|slot| self.waiting[slot].as_ref())
            .map(|waiting| now.saturating_duration_since(waiting.since))
            .max()
    }

    fn resolved_for(
        &self,
        slot: usize,
        found: &InputDeviceInfo,
        pair: ChannelPair,
        fallback: bool,
    ) -> ResolvedRoute {
        let mode = self.desired[slot].mode;
        ResolvedRoute {
            route: CaptureRoute {
                id: route_id(found),
                pair,
                raw: mode != InputMode::Live,
            },
            name: found.name.clone(),
            channels: found.channels,
            fallback,
        }
    }

    /// Picks the device for a waiting deck slot. The lost ID comes first; a different ID
    /// counts only if it was not in the list at the loss and matches the user's choice. Nothing
    /// ever connected yet uses the normal resolve rules.
    fn waiting_choice(&self, slot: usize, waiting: &Waiting) -> Option<ResolvedRoute> {
        let InputAssignment { device, pair, .. } = &self.desired[slot];
        let Some(lost) = &waiting.lost else {
            return self.resolve(slot);
        };
        if let Some(found) = self.devices.iter().find(|found| route_id(found) == lost.id) {
            // The same pair as before: a LIVE stand-in may have been moved to 1/2.
            let fallback = device.as_ref().is_some_and(|wanted| {
                !wanted.matches(found.id.as_deref(), &found.name)
                    && found.id.as_deref() != Some(&*wanted.name)
            });
            return Some(self.resolved_for(slot, found, lost.pair, fallback));
        }
        let is_new =
            |found: &InputDeviceInfo| !waiting.ids_at_loss.iter().any(|id| id == &route_id(found));
        if let Some(wanted) = device {
            return self
                .devices
                .iter()
                .find(|found| {
                    is_new(found)
                        && (wanted.matches(found.id.as_deref(), &found.name)
                            || (wanted.id.is_none() && found.id.as_deref() == Some(&*wanted.name)))
                })
                .map(|found| self.resolved_for(slot, found, *pair, false));
        }
        // A system default without a chosen device only returns on its lost ID or as a new
        // default that was not there before, never on a built-in mic or twin already present.
        self.devices
            .iter()
            .find(|found| found.is_default() && is_new(found))
            .map(|found| self.resolved_for(slot, found, *pair, false))
    }

    fn start_waiting(
        &mut self,
        slot: usize,
        lost: Option<CaptureRoute>,
        was_streaming: bool,
        now: Instant,
    ) {
        let ids_at_loss = self.devices.iter().map(route_id).collect();
        let was_present = match &lost {
            Some(lost) => self.devices.iter().any(|found| route_id(found) == lost.id),
            None => self.resolve(slot).is_some(),
        };
        let delay = self.retry_delay[slot];
        self.retry_delay[slot] = grow_retry_delay(delay);
        self.waiting[slot] = Some(Waiting {
            lost,
            was_streaming,
            ids_at_loss,
            next_open: now + delay,
            was_present,
            since: now,
        });
    }

    fn schedule_retry(&mut self, slot: usize, now: Instant) {
        let delay = self.retry_delay[slot];
        self.retry_delay[slot] = grow_retry_delay(delay);
        if let Some(waiting) = self.waiting[slot].as_mut() {
            waiting.next_open = now + delay;
        }
    }

    /// Brings the streams in line with each slot's LIVE switch, mode and assignment. Only slots whose
    /// route changed are touched; every other slot's stream and session carry on.
    pub fn sync(&mut self) {
        self.sync_at(Instant::now());
    }

    pub(crate) fn sync_at(&mut self, now: Instant) {
        self.collect_retired();

        // A stream that has run steadily has earned a fresh retry delay for a later loss.
        for slot in 0..CAPTURE_SLOTS {
            if self.stream_heard_by(slot).is_some()
                && self.running_since[slot]
                    .is_some_and(|since| now.saturating_duration_since(since) >= INPUT_STABLE_RUN)
            {
                self.retry_delay[slot] = INPUT_RETRY_INITIAL;
            }
        }

        let mut wanted: [Option<ResolvedRoute>; CAPTURE_SLOTS] = std::array::from_fn(|_| None);
        let mut fresh_wait: [bool; CAPTURE_SLOTS] = [false; CAPTURE_SLOTS];
        let mut preserve_state: [bool; CAPTURE_SLOTS] = [false; CAPTURE_SLOTS];
        // Slots reopening a stream they already had, rather than following a user change.
        let mut reopening = [false; CAPTURE_SLOTS];

        for slot in 0..CAPTURE_SLOTS {
            let dirty = std::mem::replace(&mut self.dirty[slot], false);
            if dirty {
                self.waiting[slot] = None;
                self.retry_delay[slot] = INPUT_RETRY_INITIAL;
            }
            reopening[slot] = !dirty && self.targets[slot].is_some();
            if !self.wants_stream(slot) {
                self.waiting[slot] = None;
                continue;
            }
            if !dirty && self.waiting[slot].is_none() {
                // A healthy stream stays put whatever a background scan reports.
                if let Some(target) = self.targets[slot].clone() {
                    wanted[slot] = Some(target);
                    continue;
                }
            }
            if let Some(mut waiting) = self.waiting[slot].take() {
                if !self.can_await_return(slot) {
                    self.waiting[slot] = None;
                    continue;
                }
                let candidate = self.waiting_choice(slot, &waiting);
                let present = candidate.is_some();
                if present && !waiting.was_present {
                    // The device left the list and came back: try at once with a fresh delay.
                    waiting.next_open = now;
                    self.retry_delay[slot] = INPUT_RETRY_INITIAL;
                }
                waiting.was_present = present;
                if present && now >= waiting.next_open {
                    wanted[slot] = candidate;
                } else {
                    preserve_state[slot] = true;
                }
                self.waiting[slot] = Some(waiting);
                continue;
            }
            wanted[slot] = self.resolve(slot);
            if wanted[slot].is_none() && self.can_await_return(slot) {
                // Waiting for a device that has never connected.
                self.start_waiting(slot, None, false, now);
                fresh_wait[slot] = true;
            }
        }

        self.release_stalled_or_narrow_streams(&wanted);

        // Leave and close first: a device may allow only one capture at a time.
        for (slot, wanted) in wanted.iter().enumerate() {
            if self.connected[slot].as_ref() != wanted.as_ref().map(|wanted| &wanted.route) {
                self.disconnect(slot);
            }
        }
        self.close_unheard_streams();

        let mut failed: [Option<String>; CAPTURE_SLOTS] = std::array::from_fn(|_| None);
        for slot in 0..CAPTURE_SLOTS {
            if self.connected[slot].is_none()
                && let Some(target) = wanted[slot].clone()
            {
                // Every slot on this device shares one stream, so open it wide enough for all.
                let channels = wanted
                    .iter()
                    .flatten()
                    .filter(|other| other.route.id == target.route.id)
                    .filter(|other| pair_available(other.route.pair, other.channels))
                    .map(|other| other.route.pair.required_channels().min(other.channels))
                    .max()
                    .unwrap_or(1);
                match self.connect(slot, &target, channels) {
                    Ok(Connection::Open) => {
                        self.connected[slot] = Some(target.route.clone());
                        self.targets[slot] = Some(target);
                        self.running_since[slot] = Some(now);
                        self.waiting[slot] = None;
                    }
                    Ok(Connection::Waiting) => {}
                    Err(error) => {
                        failed[slot] = Some(error);
                        if self.can_await_return(slot) {
                            if self.waiting[slot].is_some() {
                                self.schedule_retry(slot, now);
                            } else {
                                self.start_waiting(slot, Some(target.route), reopening[slot], now);
                            }
                        } else {
                            self.connected[slot] = Some(target.route);
                        }
                    }
                }
            }
        }

        for (slot, target) in wanted.into_iter().enumerate() {
            let next = match (target, self.stream_heard_by(slot)) {
                (Some(_), Some(stream)) => {
                    let Some(target) = self.targets[slot].clone().or_else(|| self.resolve(slot))
                    else {
                        continue;
                    };
                    CaptureState::Open {
                        device: target.name,
                        device_id: Some(target.route.id),
                        pair: target.route.pair,
                        sample_rate: stream.open.control.format.sample_rate,
                        shared: stream.heard.iter().filter(|heard| **heard).count() > 1,
                        fallback: target.fallback,
                    }
                }
                (Some(_), None) => match failed[slot].take() {
                    Some(error) => CaptureState::Failed(error),
                    None => continue,
                },
                (None, _) if self.wants_stream(slot) => {
                    if let Some(error) = failed[slot].take() {
                        CaptureState::Failed(error)
                    } else if fresh_wait[slot] {
                        CaptureState::NoDevice
                    } else if preserve_state[slot] || self.waiting[slot].is_some() {
                        continue;
                    } else {
                        CaptureState::NoDevice
                    }
                }
                (None, _) => CaptureState::Off,
            };
            self.state[slot] = next;
        }
    }

    #[allow(dead_code)]
    pub fn assignment(&self, slot: usize) -> Option<&InputAssignment> {
        self.desired.get(slot)
    }

    /// Takes the raw timecode ring made when a DVS slot last connected. Every new connection makes
    /// a new ring at that device's rate, so ask again after each [`Self::sync`].
    #[allow(dead_code)]
    pub fn take_dvs_capture(&mut self, slot: usize) -> Option<DvsCapture> {
        self.dvs.get_mut(slot)?.take()
    }

    #[cfg(test)]
    pub(crate) fn use_host(&mut self, host: CaptureHost) {
        self.host = host;
        self.refresh_devices();
    }

    pub fn set_live(&mut self, deck: usize, live: bool) {
        if let Some(current) = self.live.get_mut(deck) {
            if *current == live {
                return;
            }
            *current = live;
        } else {
            return;
        }
        self.clear_waiting(deck);
        self.dirty[deck] = true;
    }

    pub fn is_live(&self, deck: usize) -> bool {
        self.live.get(deck).copied().unwrap_or(false)
    }

    pub fn state(&self, deck: usize) -> &CaptureState {
        self.state.get(deck).unwrap_or(&CaptureState::Off)
    }

    pub fn stats(&self, deck: usize) -> Option<Arc<InputStats>> {
        self.stats.get(deck).cloned()
    }

    /// Native capture format (sample rate, channel count) of a slot's open stream.
    pub fn stream_format(&self, deck: usize) -> Option<(u32, u16)> {
        let format = self.stream_heard_by(deck)?.open.control.format;
        Some((format.sample_rate, format.channels))
    }

    fn stream_heard_by(&self, slot: usize) -> Option<&CaptureStream> {
        self.streams
            .iter()
            .find(|stream| stream.heard.get(slot) == Some(&true))
    }

    /// Takes every slot off a stream that stopped answering, or that has too few channels for a
    /// slot about to join it. The slots reconnect in the same sync.
    fn release_stalled_or_narrow_streams(
        &mut self,
        wanted: &[Option<ResolvedRoute>; CAPTURE_SLOTS],
    ) {
        for index in 0..self.streams.len() {
            let stream = &self.streams[index];
            let stalled = stream
                .detaching
                .iter()
                .flatten()
                .any(|since| since.elapsed() >= self.detach_timeout);
            let narrow = wanted
                .iter()
                .zip(&self.connected)
                .filter_map(|(wanted, connected)| {
                    let wanted = wanted.as_ref()?;
                    (connected.as_ref() != Some(&wanted.route)).then_some(wanted)
                })
                .any(|joining| {
                    joining.route.id == stream.id
                        && pair_available(joining.route.pair, joining.channels)
                        && !pair_available(joining.route.pair, stream.open.control.format.channels)
                });
            if stalled || narrow {
                let heard = stream.heard;
                for slot in (0..CAPTURE_SLOTS).filter(|&slot| heard[slot]) {
                    self.disconnect(slot);
                }
            }
        }
    }

    /// Takes a slot off its stream. Its new session makes a callback already under way drop the
    /// slot's samples, and the render bus drain what is left in the ring.
    fn disconnect(&mut self, slot: usize) {
        for stream in &mut self.streams {
            if std::mem::take(&mut stream.heard[slot]) {
                // A full command ring means the callback stopped running; the timeout deals with
                // both cases.
                let _ = stream.open.control.send(CaptureCommand::Detach { slot });
                stream.detaching[slot] = Some(Instant::now());
            }
        }
        if self.connected[slot].take().is_some() {
            self.stats[slot].begin_session();
        }
        self.targets[slot] = None;
        self.running_since[slot] = None;
        self.dvs[slot] = None;
    }

    fn close_unheard_streams(&mut self) {
        let (heard, unheard) = std::mem::take(&mut self.streams)
            .into_iter()
            .partition(CaptureStream::is_heard);
        self.streams = heard;
        for stream in unheard {
            self.close(stream);
        }
        self.collect_retired();
    }

    fn close(&mut self, stream: CaptureStream) {
        let OpenCapture { stream, control } = stream.open;
        drop(stream);
        self.closing.push(control);
    }

    /// Takes back rings the callbacks have let go of. DVS rings are simply freed here.
    fn collect_retired(&mut self) {
        let engine_rate = self.engine_rate;
        let feeds = &mut self.feeds;
        let mut keep = |retired: RetiredCaptureResource| {
            if let CaptureSink::Bus(mut feed) = retired.sink
                && let Some(home) = feeds.get_mut(retired.slot)
            {
                feed.set_engine_rate(engine_rate);
                *home = Some(feed);
            }
        };
        for stream in &mut self.streams {
            while let Some(retired) = stream.open.control.take_retired() {
                if let Some(detaching) = stream.detaching.get_mut(retired.slot) {
                    *detaching = None;
                }
                keep(retired);
            }
        }
        self.closing.retain_mut(|control| {
            while let Some(retired) = control.take_retired() {
                keep(retired);
            }
            !control.is_finished()
        });
    }

    /// Puts a disconnected slot on the device's stream, opening it if no slot uses it yet.
    fn connect(
        &mut self,
        slot: usize,
        target: &ResolvedRoute,
        channels: u16,
    ) -> Result<Connection, String> {
        let CaptureRoute { id, pair, raw } = &target.route;
        let unavailable = |channels: u16| {
            format!(
                "channels {pair} are not available on {} ({channels} input channels)",
                target.name
            )
        };
        if !pair_available(*pair, target.channels) {
            return Err(unavailable(target.channels));
        }
        if !*raw && self.feeds[slot].is_none() {
            return Ok(Connection::Waiting);
        }
        let index = match self.streams.iter().position(|stream| stream.id == *id) {
            // One detach at a time, so a late one can never be mistaken for the next.
            Some(index) if self.streams[index].detaching[slot].is_some() => {
                return Ok(Connection::Waiting);
            }
            Some(index) => index,
            None => {
                let open = (self.host.open)(&CaptureRequest {
                    device_id: id.clone(),
                    min_channels: channels,
                    engine_rate: self.engine_rate,
                })?;
                self.streams.push(CaptureStream {
                    id: id.clone(),
                    heard: [false; CAPTURE_SLOTS],
                    detaching: [None; CAPTURE_SLOTS],
                    reported_xruns: 0,
                    open,
                });
                self.streams.len() - 1
            }
        };
        let format = self.streams[index].open.control.format;
        let result = if pair_available(*pair, format.channels) {
            self.attach(slot, index, *pair, *raw, format.sample_rate)
        } else {
            Err(unavailable(format.channels))
        };
        if result.is_err() {
            self.close_unheard_streams();
        }
        result.map(|()| Connection::Open)
    }

    fn attach(
        &mut self,
        slot: usize,
        index: usize,
        pair: ChannelPair,
        raw: bool,
        sample_rate: u32,
    ) -> Result<(), String> {
        let session = self.stats[slot].begin_session();
        let mut capture = None;
        let sink = if raw {
            let (feed, reader) = dvs_ring(sample_rate);
            capture = Some(reader);
            CaptureSink::Dvs(feed)
        } else {
            let mut feed = self.feeds[slot].take().ok_or("the input ring is in use")?;
            feed.set_engine_rate(self.engine_rate);
            feed.reset_for_session(session);
            CaptureSink::Bus(feed)
        };
        let stream = &mut self.streams[index];
        match stream
            .open
            .control
            .send(CaptureCommand::Attach { slot, pair, sink })
        {
            Ok(()) => {
                stream.heard[slot] = true;
                self.dvs[slot] = capture;
                Ok(())
            }
            Err(command) => {
                if let CaptureCommand::Attach {
                    sink: CaptureSink::Bus(feed),
                    ..
                } = command
                {
                    self.feeds[slot] = Some(feed);
                }
                Err("the input stream is not responding".into())
            }
        }
    }

    fn resolve(&self, slot: usize) -> Option<ResolvedRoute> {
        let InputAssignment { device, pair, mode } = &self.desired[slot];
        if let Some(wanted) = device {
            let found = self.devices.iter().find(|found| {
                wanted.matches(found.id.as_deref(), &found.name)
                    || (wanted.id.is_none() && found.id.as_deref() == Some(&*wanted.name))
            });
            if let Some(found) = found {
                return Some(self.resolved_for(slot, found, *pair, false));
            }
            // Another device cannot stand in for a turntable.
            if *mode != InputMode::Live {
                return None;
            }
        }
        let default = self
            .devices
            .iter()
            .find(|device| device.is_default())
            .or_else(|| self.devices.first())?;
        let fallback = device.is_some();
        // Deck B starts on 3/4, which most default inputs do not have. A turntable is not moved:
        // both decks would then follow one record.
        let pair = if *mode == InputMode::Live && !pair_available(*pair, default.channels) {
            ChannelPair::CH_1_2
        } else {
            *pair
        };
        Some(self.resolved_for(slot, default, pair, fallback))
    }

    /// Reports streams that ended by themselves. A deck, LIVE or reading a turntable, keeps its
    /// switch and starts waiting for its device; a lost microphone leaves LIVE and stays off.
    /// Separate streams for other slots are untouched.
    pub fn poll(&mut self) -> [Option<CaptureState>; CAPTURE_SLOTS] {
        self.poll_at(Instant::now())
    }

    fn poll_at(&mut self, now: Instant) -> [Option<CaptureState>; CAPTURE_SLOTS] {
        self.poll_with_at(now, |_, _, _| {})
    }

    /// Like [`Self::poll`], and passes every stream error on as `(slot, kind, count)`. A fatal
    /// error is reported for each slot on the stream, any other once per stream.
    #[allow(dead_code)]
    pub fn poll_with(
        &mut self,
        report: impl FnMut(usize, StreamErrorKind, u64),
    ) -> [Option<CaptureState>; CAPTURE_SLOTS] {
        self.poll_with_at(Instant::now(), report)
    }

    fn poll_with_at(
        &mut self,
        now: Instant,
        mut report: impl FnMut(usize, StreamErrorKind, u64),
    ) -> [Option<CaptureState>; CAPTURE_SLOTS] {
        self.collect_retired();
        let mut ended: [Option<CaptureState>; CAPTURE_SLOTS] = std::array::from_fn(|_| None);
        for index in (0..self.streams.len()).rev() {
            let stream = &mut self.streams[index];
            let health = &stream.open.control.health;
            let first = stream.heard.iter().position(|heard| *heard).unwrap_or(0);
            let xruns = health.xrun_count();
            if xruns != stream.reported_xruns {
                let new = xruns.wrapping_sub(stream.reported_xruns);
                stream.reported_xruns = xruns;
                report(first, StreamErrorKind::Xrun, new);
            }
            if health.take_realtime_denied() {
                report(first, StreamErrorKind::RealtimeDenied, 1);
            }
            if health.take_device_changed() {
                report(first, StreamErrorKind::DeviceChanged, 1);
            }
            let Some(kind) = health.fatal() else {
                continue;
            };
            let dead = self.streams.remove(index);
            let heard = dead.heard;
            self.close(dead);
            for slot in (0..CAPTURE_SLOTS).filter(|&slot| heard[slot]) {
                report(slot, kind, 1);
                if slot == CAPTURE_MIC {
                    self.live[slot] = false;
                }
                let route = self.connected[slot].clone();
                self.disconnect(slot);
                if self.wants_stream(slot) {
                    if self.can_await_return(slot) {
                        // A deck waits for its device instead of staying dead.
                        self.start_waiting(slot, route, true, now);
                    } else {
                        // Counts as a failed attempt, so a broken device is not reopened every poll.
                        self.connected[slot] = route;
                    }
                }
                self.state[slot] = CaptureState::Lost(lost_reason(kind).into());
                ended[slot] = Some(self.state[slot].clone());
                if slot == CAPTURE_MIC {
                    eprintln!("slktr input: Mic {}", self.state[slot]);
                } else {
                    eprintln!("slktr input: Deck {} {}", slot + 1, self.state[slot]);
                }
            }
        }
        self.collect_retired();
        ended
    }

    /// Disables only the two deck LIVE slots (0 and 1), leaving the Mic slot untouched.
    #[allow(dead_code)]
    pub fn disable_decks(&mut self) {
        self.set_live(CAPTURE_DECK_A, false);
        self.set_live(CAPTURE_DECK_B, false);
        self.sync();
    }

    /// Closes every stream, also those of decks in a DVS mode.
    pub fn disable_all(&mut self) {
        for slot in 0..CAPTURE_SLOTS {
            self.set_live(slot, false);
            self.set_mode(slot, InputMode::Live);
        }
        self.sync();
    }
}

fn route_id(device: &InputDeviceInfo) -> String {
    device.id.clone().unwrap_or_else(|| device.name.clone())
}

fn grow_retry_delay(delay: Duration) -> Duration {
    (delay * 2).min(INPUT_RETRY_MAX)
}

fn lost_reason(kind: StreamErrorKind) -> &'static str {
    match kind {
        StreamErrorKind::DeviceNotAvailable => "the device was disconnected",
        StreamErrorKind::StreamInvalidated => "the device settings changed",
        _ => "the audio driver reported an error",
    }
}

/// Creates the SPSC ring shared by one capture callback and one deck's render path.
pub fn input_ring() -> (Producer<f32>, Consumer<f32>) {
    RingBuffer::new(INPUT_RING_SAMPLES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::cpal_input::{CaptureFormat, CaptureProcessor, process_capture_block};
    use std::sync::Mutex;

    /// Every stream opened so far. A stream's processor is gone once it is closed.
    type Opened = Arc<Mutex<Vec<(CaptureRequest, Option<CaptureProcessor>)>>>;

    struct FakeStream(Opened, usize);

    impl Drop for FakeStream {
        fn drop(&mut self) {
            drop(self.0.lock().unwrap()[self.1].1.take());
        }
    }

    fn fake_format(device_id: &str) -> CaptureFormat {
        let (sample_rate, channels) = match device_id {
            "wide" => (96_000, 6),
            _ => (ENGINE_RATE, 2),
        };
        CaptureFormat {
            sample_rate,
            channels,
        }
    }

    /// Runs one 32-frame callback on an open stream, each channel holding its own number.
    fn run_callback(opened: &Opened, stream: usize) {
        let mut opened = opened.lock().unwrap();
        let (request, Some(processor)) = &mut opened[stream] else {
            panic!("stream {stream} is closed");
        };
        let channels = usize::from(fake_format(&request.device_id).channels);
        let samples: Vec<f32> = (0..32 * channels)
            .map(|index| (index % channels + 1) as f32 / 10.0)
            .collect();
        process_capture_block(processor, &samples);
    }

    /// A controller over code-driven devices, plus one that refuses to open.
    fn test_controller() -> (LiveInputController, [Consumer<f32>; CAPTURE_SLOTS], Opened) {
        let opened = Opened::default();
        let log = opened.clone();
        let host = CaptureHost {
            list: Box::new(|| {
                ["one", "two", "mic", "broken", "wide"]
                    .map(|name| InputDeviceInfo {
                        name: name.into(),
                        is_default: name == "one",
                        id: Some(name.into()),
                        channels: fake_format(name).channels,
                        sample_rate: fake_format(name).sample_rate,
                    })
                    .to_vec()
            }),
            open: Box::new(move |request| {
                if request.device_id == "broken" {
                    return Err("access denied".into());
                }
                let (processor, control) = CaptureProcessor::new(fake_format(&request.device_id));
                let mut opened = log.lock().unwrap();
                opened.push((request.clone(), Some(processor)));
                Ok(OpenCapture {
                    stream: Box::new(FakeStream(log.clone(), opened.len() - 1)),
                    control,
                })
            }),
        };
        let (producer_a, consumer_a) = input_ring();
        let (producer_b, consumer_b) = input_ring();
        let (producer_mic, consumer_mic) = input_ring();
        let controller = LiveInputController::new(
            [producer_a, producer_b, producer_mic],
            Default::default(),
            host,
        );
        (controller, [consumer_a, consumer_b, consumer_mic], opened)
    }

    fn test_device(
        name: &str,
        id: &str,
        is_default: bool,
        channels: u16,
        sample_rate: u32,
    ) -> InputDeviceInfo {
        InputDeviceInfo {
            name: name.into(),
            is_default,
            id: Some(id.into()),
            channels,
            sample_rate,
        }
    }

    /// A controller whose device list can change and whose opens use the current device format.
    fn test_controller_with_devices(
        devices: Arc<Mutex<Vec<InputDeviceInfo>>>,
    ) -> (LiveInputController, [Consumer<f32>; CAPTURE_SLOTS], Opened) {
        let opened = Opened::default();
        let log = opened.clone();
        let list_devices = devices.clone();
        let host = CaptureHost {
            list: Box::new(move || list_devices.lock().unwrap().clone()),
            open: Box::new(move |request| {
                if request.device_id == "broken" {
                    return Err("access denied".into());
                }
                let format = devices
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|device| {
                        device.id.as_deref() == Some(request.device_id.as_str())
                            || device.name == request.device_id
                    })
                    .map(|device| CaptureFormat {
                        sample_rate: device.sample_rate,
                        channels: device.channels,
                    })
                    .unwrap_or_else(|| fake_format(&request.device_id));
                let (processor, control) = CaptureProcessor::new(format);
                let mut opened = log.lock().unwrap();
                opened.push((request.clone(), Some(processor)));
                Ok(OpenCapture {
                    stream: Box::new(FakeStream(log.clone(), opened.len() - 1)),
                    control,
                })
            }),
        };
        let (producer_a, consumer_a) = input_ring();
        let (producer_b, consumer_b) = input_ring();
        let (producer_mic, consumer_mic) = input_ring();
        let controller = LiveInputController::new(
            [producer_a, producer_b, producer_mic],
            Default::default(),
            host,
        );
        (controller, [consumer_a, consumer_b, consumer_mic], opened)
    }

    fn open_state(device: &str, shared: bool, fallback: bool) -> CaptureState {
        CaptureState::Open {
            device: device.into(),
            device_id: Some(device.into()),
            pair: ChannelPair::CH_1_2,
            sample_rate: ENGINE_RATE,
            shared,
            fallback,
        }
    }

    fn assignment(device: &str, first: u16, mode: InputMode) -> InputAssignment {
        InputAssignment {
            device: Some(DeviceRef::with_id(device, device)),
            pair: ChannelPair::new(first),
            mode,
        }
    }

    #[test]
    fn each_slot_owns_its_stream_and_failures() {
        // Changing one deck never interrupts the others stream.
        {
            let (mut input, rings, opened) = test_controller();
            input.set_live(1, true);
            input.sync();
            assert_eq!(input.state(1), &open_state("one", false, false));
            let session = input.stats[1].session_generation();
            run_callback(&opened, 0);
            let mut heard = rings[1].slots();
            assert!(heard > 0);

            // Deck A joins Deck B's device, moves away, and leaves LIVE. Deck B hears every block.
            type Change = fn(&mut LiveInputController);
            let changes: [(Change, [bool; 2]); 3] = [
                (|input| input.set_live(0, true), [true, true]),
                (
                    |input| input.set_device(0, Some("two".into())),
                    [true, false],
                ),
                (|input| input.set_live(0, false), [false, false]),
            ];
            for (change, [live, shared]) in changes {
                change(&mut input);
                input.refresh_devices();
                input.sync();
                // A shared stream returns Deck A's ring on its next callback.
                run_callback(&opened, 0);
                input.sync();
                assert_eq!(input.state(0).device().is_some(), live);
                assert_eq!(input.state(1), &open_state("one", shared, false));
                assert_eq!(input.stats[1].session_generation(), session);
                let before = rings[0].slots();
                run_callback(&opened, 0);
                assert!(rings[1].slots() > heard);
                heard = rings[1].slots();
                assert_eq!(
                    rings[0].slots() > before,
                    shared,
                    "Deck A hears its own device only"
                );
            }
            assert_eq!(opened.lock().unwrap().len(), 2, "each device opened once");
            assert_eq!(input.streams.len(), 1, "the device nobody uses is closed");
        }

        // Capture failures are typed and stay on their own deck.
        {
            let (mut input, _rings, opened) = test_controller();
            input.set_live(1, true);
            input.set_device(0, Some("broken".into()));
            input.set_live(0, true);
            input.sync();
            let denied = CaptureState::Failed("access denied".into());
            assert_eq!(input.state(0), &denied);
            assert!(denied.is_failure() && denied.device().is_none());
            assert_eq!(denied.to_string(), "Input error: access denied");
            input.sync();
            assert_eq!(input.state(0), &denied, "stands until something changes");

            input.set_device(0, Some("unplugged".into()));
            input.sync();
            assert_eq!(input.state(0), &open_state("one", true, true));
            input.set_device(0, Some("two".into()));
            input.sync();
            run_callback(&opened, 0);
            input.sync();
            assert_eq!(input.state(0), &open_state("two", false, false));

            // Recoverable errors are passed on; losing Deck A's device leaves Deck B capturing.
            let health = input.streams[1].open.control.health.clone();
            health.record(StreamErrorKind::Xrun);
            health.record(StreamErrorKind::Xrun);
            health.record(StreamErrorKind::RealtimeDenied);
            let mut errors = Vec::new();
            let ended = input.poll_with(|slot, kind, count| errors.push((slot, kind, count)));
            assert_eq!(ended, [None, None, None]);
            assert_eq!(
                errors,
                [
                    (0, StreamErrorKind::Xrun, 2),
                    (0, StreamErrorKind::RealtimeDenied, 1)
                ]
            );
            health.record(StreamErrorKind::DeviceNotAvailable);
            let lost = CaptureState::Lost("the device was disconnected".into());
            assert_eq!(input.poll(), [Some(lost), None, None]);
            input.sync();
            assert!(matches!(input.state(0), CaptureState::Lost(_)));
            assert!(input.is_live(0) && input.is_reconnecting(0));
            assert_eq!(input.state(1), &open_state("one", false, false));

            // The lost stream handed Deck A's ring back, so it comes back after its retry delay.
            input.sync_at(Instant::now() + INPUT_RETRY_INITIAL);
            assert_eq!(input.state(0), &open_state("two", false, false));
            assert!(!input.is_reconnecting(0));

            // A scan that misses a healthy stream's device does not close it; a user change still
            // resolves against the new list.
            input.devices.clear();
            input.sync();
            assert_eq!(input.state(1), &open_state("one", false, false));
            input.set_device(1, Some("one".into()));
            input.sync();
            assert_eq!(input.state(1), &CaptureState::NoDevice);
            assert!(input.state(1).is_failure());
        }

        // Mic slot is isolated from deck live streams and shares device without reopen.
        {
            let (mut input, rings, opened) = test_controller();
            let opens = || opened.lock().unwrap().len();

            // Deck A on "one", Deck B on "two".
            input.set_device(CAPTURE_DECK_A, Some("one".into()));
            input.set_device(CAPTURE_DECK_B, Some("two".into()));
            input.set_live(CAPTURE_DECK_A, true);
            input.set_live(CAPTURE_DECK_B, true);
            input.sync();
            let session_a = input.stats[CAPTURE_DECK_A].session_generation();
            let session_b = input.stats[CAPTURE_DECK_B].session_generation();
            assert_eq!(opens(), 2);

            // Enable Mic on dedicated "mic" device, refresh devices, toggle off/on: decks stay untouched.
            input.set_device(CAPTURE_MIC, Some("mic".into()));
            input.set_live(CAPTURE_MIC, true);
            input.refresh_devices();
            input.sync();
            assert_eq!(input.state(CAPTURE_MIC), &open_state("mic", false, false));
            assert_eq!(input.stats[CAPTURE_DECK_A].session_generation(), session_a);
            assert_eq!(input.stats[CAPTURE_DECK_B].session_generation(), session_b);
            assert_eq!(opens(), 3);

            // Losing the Mic device only transitions CAPTURE_MIC to Lost; both decks keep streaming.
            let health = &input.streams[2].open.control.health;
            health.record(StreamErrorKind::DeviceNotAvailable);
            let lost = CaptureState::Lost("the device was disconnected".into());
            assert_eq!(input.poll(), [None, None, Some(lost)]);
            assert_eq!(input.stats[CAPTURE_DECK_A].session_generation(), session_a);
            assert_eq!(input.stats[CAPTURE_DECK_B].session_generation(), session_b);
            let before_a = rings[CAPTURE_DECK_A].slots();
            let before_b = rings[CAPTURE_DECK_B].slots();
            run_callback(&opened, 0);
            run_callback(&opened, 1);
            assert!(rings[CAPTURE_DECK_A].slots() > before_a);
            assert!(rings[CAPTURE_DECK_B].slots() > before_b);

            // Switching Mic onto Deck A's device ("one") fans out without opening a second stream.
            input.set_device(CAPTURE_MIC, Some("one".into()));
            input.set_live(CAPTURE_MIC, true);
            input.sync();
            assert_eq!(
                opens(),
                3,
                "reusing Deck A's device must not reopen hardware"
            );
            assert_eq!(input.state(CAPTURE_DECK_A), &open_state("one", true, false));
            assert_eq!(input.state(CAPTURE_MIC), &open_state("one", true, false));
            assert_eq!(
                input.state(CAPTURE_DECK_B),
                &open_state("two", false, false)
            );
            let before_mic = rings[CAPTURE_MIC].slots();
            run_callback(&opened, 0);
            assert!(rings[CAPTURE_MIC].slots() > before_mic);

            // disable_decks closes Deck A & B without interrupting Mic.
            let session_mic = input.stats[CAPTURE_MIC].session_generation();
            input.disable_decks();
            assert_eq!(input.state(CAPTURE_DECK_A), &CaptureState::Off);
            assert_eq!(input.state(CAPTURE_DECK_B), &CaptureState::Off);
            assert_eq!(input.state(CAPTURE_MIC), &open_state("one", false, false));
            assert_eq!(input.stats[CAPTURE_MIC].session_generation(), session_mic);
        }

        // Slots share one interface on their own pairs and dvs stays raw.
        {
            let (mut input, mut rings, opened) = test_controller();
            input.set_assignment(CAPTURE_DECK_A, assignment("wide", 0, InputMode::Thru));
            input.set_assignment(CAPTURE_DECK_B, assignment("wide", 2, InputMode::Dvs));
            input.set_assignment(CAPTURE_MIC, assignment("wide", 4, InputMode::Live));
            for slot in 0..CAPTURE_SLOTS {
                input.set_live(slot, true);
            }
            input.sync();
            assert_eq!(opened.lock().unwrap().len(), 1);
            assert_eq!(opened.lock().unwrap()[0].0.min_channels, 6);
            assert_eq!(input.stream_format(CAPTURE_MIC), Some((96_000, 6)));

            let mut thru = input.take_dvs_capture(CAPTURE_DECK_A).unwrap();
            let mut dvs = input.take_dvs_capture(CAPTURE_DECK_B).unwrap();
            run_callback(&opened, 0);
            assert!(
                (28..=32).contains(&rings[CAPTURE_MIC].slots()),
                "96 kHz halves to the engine rate"
            );
            let mic = &mut rings[CAPTURE_MIC];
            assert_eq!([mic.pop().unwrap(), mic.pop().unwrap()], [0.5, 0.6]);
            for (slot, capture, expected) in [
                (CAPTURE_DECK_A, &mut thru, [0.1, 0.2]),
                (CAPTURE_DECK_B, &mut dvs, [0.3, 0.4]),
            ] {
                let mut raw = [0.0; 128];
                assert_eq!(capture.sample_rate(), 96_000);
                assert_eq!(capture.read(&mut raw), 32, "native rate, no conversion");
                assert!(
                    raw[..64]
                        .as_chunks()
                        .0
                        .iter()
                        .all(|frame| *frame == expected)
                );
                assert_eq!(rings[slot].slots(), 0, "InputBus hears nothing");
            }

            // THRU and timecode read the same ring, so the switch does not interrupt it.
            input.set_mode(CAPTURE_DECK_A, InputMode::Dvs);
            input.sync();
            assert!(input.take_dvs_capture(CAPTURE_DECK_A).is_none() && !thru.is_abandoned());

            // Moving Deck B to LIVE on another pair keeps the other slots' stream and sessions.
            let session = input.stats[CAPTURE_DECK_A].session_generation();
            input.set_assignment(CAPTURE_DECK_B, assignment("wide", 4, InputMode::Live));
            input.sync();
            run_callback(&opened, 0);
            input.sync();
            assert!(dvs.is_abandoned());
            run_callback(&opened, 0);
            assert_eq!(rings[CAPTURE_DECK_B].pop(), Ok(0.5));
            assert_eq!(input.stats[CAPTURE_DECK_A].session_generation(), session);
            assert_eq!(opened.lock().unwrap().len(), 1);

            // Missing channels fail on their own deck, and a turntable never falls back to a mic.
            input.set_assignment(CAPTURE_DECK_A, assignment("two", 2, InputMode::Live));
            input.set_assignment(CAPTURE_DECK_B, assignment("unplugged", 0, InputMode::Dvs));
            input.sync();
            assert!(matches!(
                input.state(CAPTURE_DECK_A),
                CaptureState::Failed(_)
            ));
            assert_eq!(input.state(CAPTURE_DECK_B), &CaptureState::NoDevice);
            assert!(input.state(CAPTURE_MIC).device().is_some());
        }
    }

    #[test]
    fn streams_reopen_only_when_lost_stalled_or_rate_changes() {
        // A dvs deck captures without live and reopens after the retry delay.
        {
            let (mut input, _rings, opened) = test_controller();
            let now = Instant::now();
            input.set_mode(0, InputMode::Dvs);
            input.sync_at(now);
            assert!(!input.is_live(0) && input.state(0).device().is_some());

            let health = input.streams[0].open.control.health.clone();
            health.record(StreamErrorKind::DeviceNotAvailable);
            assert!(input.poll_at(now)[0].is_some());
            for _ in 0..3 {
                input.sync_at(now);
                assert!(input.poll_at(now)[0].is_none());
            }
            // A dead turntable stream is not opened on every poll, but comes back after its wait.
            assert!(matches!(input.state(0), CaptureState::Lost(_)));
            assert_eq!(opened.lock().unwrap().len(), 1);
            assert!(input.waiting_for_turntable(0) && input.needs_device_scan());
            input.sync_at(now + Duration::from_secs(2));
            assert!(input.state(0).device().is_some());
            assert_eq!(opened.lock().unwrap().len(), 2);
            assert!(!input.waiting_for_turntable(0) && !input.needs_device_scan());

            // LIVE finds channels on a stereo default input; a turntable stays where it was put.
            let on_3_4 = |mode| InputAssignment {
                device: None,
                pair: ChannelPair::CH_3_4,
                mode,
            };
            input.set_assignment(1, on_3_4(InputMode::Dvs));
            input.sync();
            assert!(matches!(input.state(1), CaptureState::Failed(_)));
            input.set_assignment(1, on_3_4(InputMode::Live));
            input.set_live(1, true);
            input.sync();
            assert_eq!(input.state(1), &open_state("one", true, false));
            input.set_live(1, false);

            // Leaving the mode and coming back tries again; closing down stops it for good.
            input.set_mode(0, InputMode::Live);
            input.sync();
            assert_eq!(input.state(0), &CaptureState::Off);
            input.set_mode(0, InputMode::Thru);
            input.sync();
            assert!(input.state(0).device().is_some());
            input.disable_all();
            assert_eq!(input.state(0), &CaptureState::Off);
            assert!(input.streams.is_empty());
        }

        // A live deck stays live while its device is gone and resumes by itself.
        {
            let devices = Arc::new(Mutex::new(vec![
                test_device("Built-in Mic", "mic", true, 2, ENGINE_RATE),
                test_device("Hub", "hub", false, 4, ENGINE_RATE),
            ]));
            let (mut input, rings, opened) = test_controller_with_devices(devices.clone());
            let t0 = Instant::now();
            input.set_assignment(1, assignment("hub", 2, InputMode::Live));
            input.set_live(1, true);
            input.sync_at(t0);
            assert!(input.state(1).device().is_some() && !input.is_reconnecting(1));

            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            assert!(input.poll_at(t0)[1].is_some());
            let hub = devices.lock().unwrap().pop().unwrap();
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(5));
            assert!(input.is_live(1) && input.is_reconnecting(1));
            assert!(input.needs_device_scan());
            assert!(matches!(input.state(1), CaptureState::Lost(_)));
            assert_eq!(opened.lock().unwrap().len(), 1, "the mic must not stand in");

            devices.lock().unwrap().push(hub);
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(6));
            assert!(input.is_live(1) && !input.is_reconnecting(1));
            assert_eq!(input.state(1).device(), Some("Hub"));
            let before = rings[1].slots();
            run_callback(&opened, 1);
            assert!(rings[1].slots() > before);

            // Only the user's switch to FILE ends the wait.
            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            input.poll_at(t0 + Duration::from_secs(6));
            input.set_live(1, false);
            input.sync_at(t0 + Duration::from_secs(60));
            assert_eq!(input.state(1), &CaptureState::Off);
            assert!(!input.is_reconnecting(1) && !input.needs_device_scan());
            assert_eq!(opened.lock().unwrap().len(), 2);
        }

        // A stalled stream gives its rings back.
        {
            let (mut input, rings, opened) = test_controller();
            input.set_live(0, true);
            input.set_live(1, true);
            input.sync();
            run_callback(&opened, 0);

            // No callback runs, so Deck A's ring stays behind and Deck A waits.
            input.set_device(0, Some("two".into()));
            input.sync();
            assert_eq!(opened.lock().unwrap().len(), 1);

            // Past the timeout the stream is reopened for Deck B and Deck A moves on.
            input.detach_timeout = Duration::ZERO;
            input.sync();
            assert_eq!(input.state(0), &open_state("two", false, false));
            assert_eq!(input.state(1), &open_state("one", false, false));
            let before = [rings[0].slots(), rings[1].slots()];
            run_callback(&opened, 1);
            run_callback(&opened, 2);
            assert!(rings[0].slots() > before[0] && rings[1].slots() > before[1]);
        }

        // Healthy streams stay open when the device list or default changes.
        {
            let devices = Arc::new(Mutex::new(vec![
                test_device("one", "one", true, 2, ENGINE_RATE),
                test_device("two", "two", false, 2, ENGINE_RATE),
            ]));
            let (mut input, rings, opened) = test_controller_with_devices(devices.clone());
            let t0 = Instant::now();
            input.set_live(0, true);
            input.sync_at(t0);
            let session = input.stats[0].session_generation();
            assert_eq!(input.state(0), &open_state("one", false, false));

            // The default changes and the order flips in an automatic scan.
            {
                let mut devices = devices.lock().unwrap();
                devices[0].is_default = false;
                devices[1].is_default = true;
                devices.swap(0, 1);
            }
            input.refresh_devices();
            input.sync_at(t0);
            assert_eq!(input.state(0), &open_state("one", false, false));
            assert_eq!(input.stats[0].session_generation(), session);
            assert_eq!(opened.lock().unwrap().len(), 1);

            // A scan that misses the device for a moment leaves the stream alone.
            devices
                .lock()
                .unwrap()
                .retain(|device| device.id.as_deref() != Some("one"));
            input.refresh_devices();
            input.sync_at(t0);
            assert_eq!(input.state(0), &open_state("one", false, false));
            assert_eq!(input.stats[0].session_generation(), session);
            assert_eq!(opened.lock().unwrap().len(), 1);
            run_callback(&opened, 0);
            assert!(rings[0].slots() > 0);

            // A user change still moves the stream.
            devices
                .lock()
                .unwrap()
                .push(test_device("one", "one", false, 2, ENGINE_RATE));
            input.refresh_devices();
            input.set_device(0, Some("two".into()));
            input.sync_at(t0);
            assert_eq!(input.state(0), &open_state("two", false, false));
            assert_ne!(input.stats[0].session_generation(), session);
            assert_eq!(opened.lock().unwrap().len(), 2);
        }

        // A restored output can change the engine rate by itself. That must not move an input.
        {
            let devices = Arc::new(Mutex::new(vec![
                test_device("one", "one", true, 2, ENGINE_RATE),
                test_device("two", "two", false, 2, ENGINE_RATE),
            ]));
            let (mut input, _rings, _opened) = test_controller_with_devices(devices.clone());
            input.set_mode(0, InputMode::Dvs);
            input.sync();
            assert_eq!(input.state(0).device(), Some("one"));
            for (index, device) in devices.lock().unwrap().iter_mut().enumerate() {
                device.is_default = index == 1;
            }
            input.refresh_devices();
            input.set_engine_rate(44_100);
            input.sync();
            assert_eq!(input.state(0).device(), Some("one"));
        }

        // Changing engine rate reopens live deck and mic and keeps settings.
        {
            let (mut input, rings, opened) = test_controller();
            input.set_assignment(CAPTURE_DECK_A, assignment("one", 0, InputMode::Live));
            input.set_assignment(CAPTURE_MIC, assignment("mic", 0, InputMode::Live));
            input.set_live(CAPTURE_DECK_A, true);
            input.set_live(CAPTURE_MIC, true);
            input.sync();
            assert_eq!(
                input.state(CAPTURE_DECK_A),
                &open_state("one", false, false)
            );
            assert_eq!(input.state(CAPTURE_MIC), &open_state("mic", false, false));
            let deck_assignment = input.assignment(CAPTURE_DECK_A).cloned();
            let mic_assignment = input.assignment(CAPTURE_MIC).cloned();
            let opens_before = opened.lock().unwrap().len();
            assert_eq!(opens_before, 2);

            input.set_engine_rate(44_100);
            input.sync();
            assert_eq!(input.engine_rate(), 44_100);
            assert_eq!(input.assignment(CAPTURE_DECK_A), deck_assignment.as_ref());
            assert_eq!(input.assignment(CAPTURE_MIC), mic_assignment.as_ref());
            assert!(input.is_live(CAPTURE_DECK_A) && input.is_live(CAPTURE_MIC));
            assert_eq!(
                input.state(CAPTURE_DECK_A),
                &open_state("one", false, false)
            );
            assert_eq!(input.state(CAPTURE_MIC), &open_state("mic", false, false));
            {
                let opened = opened.lock().unwrap();
                assert_eq!(opened.len(), opens_before + 2, "both streams reopened");
                assert!(
                    opened[..opens_before]
                        .iter()
                        .all(|(_, processor)| processor.is_none()),
                    "old streams closed"
                );
            }

            // The reopened feeds resample the 48 kHz device into the 44.1 kHz engine.
            run_callback(&opened, opens_before);
            run_callback(&opened, opens_before + 1);
            let deck_samples = rings[CAPTURE_DECK_A].slots();
            assert!(
                (56..=60).contains(&deck_samples),
                "48 kHz -> 44.1 kHz frame count: {deck_samples} samples"
            );
            assert_eq!(rings[CAPTURE_MIC].slots(), deck_samples);
        }
    }

    #[test]
    fn waiting_turntable_backs_off_and_never_takes_a_wrong_device() {
        // A waiting turntable backs off and resets on a steady run or mode change.
        {
            let (mut input, _rings, opened) = test_controller();
            let t0 = Instant::now();
            input.set_mode(0, InputMode::Dvs);
            input.sync_at(t0);
            assert_eq!(opened.lock().unwrap().len(), 1);

            // First loss: retry after 2 s, then the delay doubles to 4 s.
            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            input.poll_at(t0);
            input.sync_at(t0 + Duration::from_millis(1_999));
            assert_eq!(opened.lock().unwrap().len(), 1, "reopened before 2 s");
            input.sync_at(t0 + Duration::from_secs(2));
            assert_eq!(opened.lock().unwrap().len(), 2);
            assert_eq!(input.state(0).device(), Some("one"));

            // Second loss right away waits 4 s, not 2 s.
            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            input.poll_at(t0 + Duration::from_secs(2));
            input.sync_at(t0 + Duration::from_secs(5));
            assert_eq!(opened.lock().unwrap().len(), 2, "reopened before 4 s");
            input.sync_at(t0 + Duration::from_secs(6));
            assert_eq!(opened.lock().unwrap().len(), 3);

            // A steady run of 10 s resets the delay to 2 s.
            input.sync_at(t0 + Duration::from_secs(16));
            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            input.poll_at(t0 + Duration::from_secs(16));
            input.sync_at(t0 + Duration::from_secs(17));
            assert_eq!(opened.lock().unwrap().len(), 3);
            input.sync_at(t0 + Duration::from_secs(18));
            assert_eq!(opened.lock().unwrap().len(), 4);

            // Leaving the mode and returning clears the wait and acts at once.
            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            input.poll_at(t0 + Duration::from_secs(18));
            input.sync_at(t0 + Duration::from_secs(19));
            assert_eq!(opened.lock().unwrap().len(), 4, "second backoff");
            input.set_mode(0, InputMode::Live);
            input.sync_at(t0 + Duration::from_secs(19));
            assert_eq!(input.state(0), &CaptureState::Off);
            input.set_mode(0, InputMode::Thru);
            input.sync_at(t0 + Duration::from_secs(19));
            assert_eq!(input.state(0).device(), Some("one"));
            assert_eq!(
                opened.lock().unwrap().len(),
                5,
                "leave-and-return opened at once"
            );
        }

        // A waiting turntable skips a twin and takes a new id with the same name.
        {
            let devices = Arc::new(Mutex::new(vec![
                test_device("Built-in Mic", "builtin", true, 2, ENGINE_RATE),
                test_device("Turntable", "tt-1", false, 2, ENGINE_RATE),
                test_device("Turntable", "tt-twin", false, 2, ENGINE_RATE),
            ]));
            let (mut input, _rings, opened) = test_controller_with_devices(devices.clone());
            let t0 = Instant::now();
            input.set_assignment(
                0,
                InputAssignment {
                    device: Some(DeviceRef::from_name("Turntable")),
                    pair: ChannelPair::CH_1_2,
                    mode: InputMode::Dvs,
                },
            );
            input.sync_at(t0);
            assert!(matches!(
                input.state(0),
                CaptureState::Open {
                    device_id: Some(id),
                    ..
                } if id == "tt-1"
            ));

            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            input.poll_at(t0);
            // The lost interface is gone. The twin and the default built-in mic were already in the
            // list at the loss, so neither can stand in for it.
            devices
                .lock()
                .unwrap()
                .retain(|device| device.id.as_deref() != Some("tt-1"));
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(3));
            assert_eq!(opened.lock().unwrap().len(), 1, "used a twin or the mic");
            assert!(matches!(input.state(0), CaptureState::Lost(_)));
            assert!(input.waiting_for_turntable(0));

            // A new ID with the same name, not in the list at the loss, is accepted.
            devices
                .lock()
                .unwrap()
                .push(test_device("Turntable", "tt-new", false, 2, ENGINE_RATE));
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(3));
            assert_eq!(opened.lock().unwrap().len(), 2);
            assert!(matches!(
                input.state(0),
                CaptureState::Open {
                    device_id: Some(id),
                    ..
                } if id == "tt-new"
            ));
        }

        // A default turntable wait never uses the default mic.
        {
            let devices = Arc::new(Mutex::new(vec![
                test_device("Turntable", "tt", true, 2, ENGINE_RATE),
                test_device("Built-in Mic", "mic", false, 2, ENGINE_RATE),
            ]));
            let (mut input, _rings, opened) = test_controller_with_devices(devices.clone());
            let t0 = Instant::now();
            input.set_assignment(
                0,
                InputAssignment {
                    device: None,
                    pair: ChannelPair::CH_1_2,
                    mode: InputMode::Dvs,
                },
            );
            input.sync_at(t0);
            assert!(matches!(
                input.state(0),
                CaptureState::Open {
                    device_id: Some(id),
                    ..
                } if id == "tt"
            ));
            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            input.poll_at(t0);
            // The interface is gone and the built-in mic is now the system default. It was in the
            // list at the loss, so it is not opened for a turntable.
            {
                let mut devices = devices.lock().unwrap();
                devices.retain(|device| device.id.as_deref() != Some("tt"));
                devices[0].is_default = true;
            }
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(3));
            assert_eq!(opened.lock().unwrap().len(), 1, "used the default mic");
            // Pressing APPLY with the same choice must not let it in either.
            input.set_assignment(0, input.desired[0].clone());
            input.sync_at(t0 + Duration::from_secs(3));
            assert_eq!(
                opened.lock().unwrap().len(),
                1,
                "APPLY used the default mic"
            );
            assert!(input.waiting_for_turntable(0));

            // A new default device that was not in the list at the loss is accepted.
            {
                let mut devices = devices.lock().unwrap();
                devices[0].is_default = false;
                devices.push(test_device(
                    "USB Interface",
                    "usb-new",
                    true,
                    2,
                    ENGINE_RATE,
                ));
            }
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(3));
            assert_eq!(opened.lock().unwrap().len(), 2);
            assert!(matches!(
                input.state(0),
                CaptureState::Open {
                    device_id: Some(id),
                    ..
                } if id == "usb-new"
            ));
        }

        // Picking another device while waiting does not reopen the old one.
        {
            let (mut input, _rings, opened) = test_controller();
            let t0 = Instant::now();
            input.set_assignment(0, assignment("two", 0, InputMode::Dvs));
            input.sync_at(t0);
            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            input.poll_at(t0);
            input.set_device(0, Some("one".into()));
            input.sync_at(t0);
            assert!(matches!(
                input.state(0),
                CaptureState::Open {
                    device_id: Some(id),
                    ..
                } if id == "one"
            ));
            assert_eq!(opened.lock().unwrap().len(), 2);
            input.sync_at(t0 + Duration::from_secs(30));
            let opened = opened.lock().unwrap();
            assert_eq!(opened.len(), 2);
            assert_eq!(opened[1].0.device_id, "one");
        }

        // Going to int while waiting stops the recovery.
        {
            let (mut input, _rings, opened) = test_controller();
            let t0 = Instant::now();
            input.set_assignment(0, assignment("two", 0, InputMode::Dvs));
            input.sync_at(t0);
            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            input.poll_at(t0);
            input.set_mode(0, InputMode::Live);
            input.sync_at(t0);
            assert_eq!(input.state(0), &CaptureState::Off);
            assert!(!input.waiting_for_turntable(0) && !input.needs_device_scan());
            input.sync_at(t0 + Duration::from_secs(30));
            assert_eq!(opened.lock().unwrap().len(), 1);
            assert_eq!(input.state(0), &CaptureState::Off);
        }
    }

    #[test]
    fn returning_interfaces_resume_the_right_decks() {
        // Both decks return on one stream at the new rate and channels.
        {
            let devices = Arc::new(Mutex::new(vec![test_device(
                "Hub",
                "hub",
                true,
                6,
                ENGINE_RATE,
            )]));
            let (mut input, _rings, opened) = test_controller_with_devices(devices.clone());
            let t0 = Instant::now();
            input.set_assignment(0, assignment("hub", 0, InputMode::Dvs));
            input.set_assignment(1, assignment("hub", 2, InputMode::Dvs));
            input.sync_at(t0);
            assert_eq!(opened.lock().unwrap().len(), 1);
            assert_eq!(opened.lock().unwrap()[0].0.min_channels, 4);
            assert_eq!(input.stream_format(0), Some((ENGINE_RATE, 6)));
            assert_eq!(input.stream_format(1), Some((ENGINE_RATE, 6)));
            let old_a = input.take_dvs_capture(0).unwrap();
            let old_b = input.take_dvs_capture(1).unwrap();

            let health = input.streams[0].open.control.health.clone();
            health.record(StreamErrorKind::DeviceNotAvailable);
            let ended = input.poll_at(t0);
            assert!(ended[0].is_some() && ended[1].is_some());
            assert!(old_a.is_abandoned() && old_b.is_abandoned());

            // The same interface returns with 44.1 kHz and four input channels.
            {
                let mut devices = devices.lock().unwrap();
                devices[0].sample_rate = 44_100;
                devices[0].channels = 4;
            }
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(2));
            assert_eq!(opened.lock().unwrap().len(), 2);
            assert_eq!(opened.lock().unwrap()[1].0.min_channels, 4);
            assert_eq!(input.stream_format(0), Some((44_100, 4)));
            assert_eq!(input.stream_format(1), Some((44_100, 4)));
            assert_eq!(input.streams.len(), 1);
            for slot in 0..2 {
                assert!(matches!(
                    input.state(slot),
                    CaptureState::Open {
                        sample_rate: 44_100,
                        shared: true,
                        ..
                    }
                ));
                let capture = input.take_dvs_capture(slot);
                assert_eq!(
                    capture.as_ref().map(|capture| capture.sample_rate()),
                    Some(44_100)
                );
            }
        }

        // A returning interface without the wanted pair reports failure and keeps waiting.
        {
            let devices = Arc::new(Mutex::new(vec![test_device(
                "Hub",
                "hub",
                true,
                6,
                ENGINE_RATE,
            )]));
            let (mut input, _rings, opened) = test_controller_with_devices(devices.clone());
            let t0 = Instant::now();
            input.set_assignment(0, assignment("hub", 0, InputMode::Dvs));
            input.set_assignment(1, assignment("hub", 2, InputMode::Dvs));
            input.sync_at(t0);
            input.streams[0]
                .open
                .control
                .health
                .record(StreamErrorKind::DeviceNotAvailable);
            input.poll_at(t0);

            devices.lock().unwrap()[0].channels = 2;
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(2));
            assert!(matches!(
                input.state(0),
                CaptureState::Open { shared: false, .. }
            ));
            assert_eq!(
                input.state(1),
                &CaptureState::Failed(
                    "channels 3/4 are not available on Hub (2 input channels)".into()
                )
            );
            assert!(input.waiting_for_turntable(1));
            assert!(!input.waiting_for_turntable(0));
            assert!(input.needs_device_scan());

            // The pair comes back: the slot still waiting joins once its retry is due.
            devices.lock().unwrap()[0].channels = 4;
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(6));
            assert!(matches!(
                input.state(1),
                CaptureState::Open { shared: true, .. }
            ));
            assert!(!input.waiting_for_turntable(1) && !input.needs_device_scan());
            assert_eq!(opened.lock().unwrap().last().unwrap().0.min_channels, 4);
        }

        // A live deck on a stand in moves to its device only when the user acts.
        {
            let devices = Arc::new(Mutex::new(vec![test_device(
                "one",
                "one",
                true,
                2,
                ENGINE_RATE,
            )]));
            let (mut input, _rings, opened) = test_controller_with_devices(devices.clone());
            let t0 = Instant::now();
            input.set_device(0, Some("chosen".into()));
            input.set_live(0, true);
            input.sync_at(t0);
            assert_eq!(input.state(0), &open_state("one", false, true));

            // The chosen device arrives on its own; the stand-in stream stays open.
            devices
                .lock()
                .unwrap()
                .push(test_device("chosen", "chosen", false, 2, ENGINE_RATE));
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(5));
            assert_eq!(input.state(0), &open_state("one", false, true));
            assert_eq!(opened.lock().unwrap().len(), 1);

            // The user acts: it resolves again and moves to the chosen device.
            input.set_device(0, Some("chosen".into()));
            input.sync_at(t0 + Duration::from_secs(5));
            assert_eq!(input.state(0), &open_state("chosen", false, false));
            assert_eq!(opened.lock().unwrap().len(), 2);
        }

        // A turntable saved without its interface waits and opens when it is plugged in.
        {
            let devices = Arc::new(Mutex::new(vec![test_device(
                "mic",
                "mic",
                true,
                2,
                ENGINE_RATE,
            )]));
            let (mut input, _rings, opened) = test_controller_with_devices(devices.clone());
            let t0 = Instant::now();
            input.set_assignment(0, assignment("turntable", 0, InputMode::Dvs));
            input.sync_at(t0);
            assert_eq!(input.state(0), &CaptureState::NoDevice);
            assert!(input.waiting_for_turntable(0) && input.needs_device_scan());
            assert!(opened.lock().unwrap().is_empty());

            // Plugged in before the retry delay has passed: it opens at once.
            devices.lock().unwrap().push(test_device(
                "turntable",
                "turntable",
                false,
                2,
                ENGINE_RATE,
            ));
            input.refresh_devices();
            input.sync_at(t0 + Duration::from_secs(1));
            assert_eq!(input.state(0), &open_state("turntable", false, false));
            assert_eq!(opened.lock().unwrap().len(), 1);
            assert!(!input.waiting_for_turntable(0) && !input.needs_device_scan());
        }
    }

    const RATE: f32 = ENGINE_RATE as f32;
    const TAU: f32 = std::f32::consts::TAU;

    fn test_feed(capacity: usize) -> (FeedState, Consumer<f32>, Arc<InputStats>) {
        let (producer, consumer) = RingBuffer::new(capacity);
        let stats = Arc::new(InputStats::default());
        let feed = FeedState {
            producer,
            stats: stats.clone(),
            phase: 0.0,
            last: [0.0, 0.0],
            primed: false,
            session_gen: 0,
            source_rate: 0,
            channels: 0,
            engine_rate: ENGINE_RATE,
        };
        (feed, consumer, stats)
    }

    fn test_bus(capacity: usize) -> (Producer<f32>, InputBus, Arc<InputStats>) {
        let (producer, consumer) = RingBuffer::new(capacity);
        let stats = Arc::new(InputStats::default());
        let bus = InputBus::new(consumer, stats.clone());
        (producer, bus, stats)
    }

    fn push_stereo(producer: &mut Producer<f32>, left: f32, right: f32, frames: usize) {
        for _ in 0..frames {
            producer.push(left).unwrap();
            producer.push(right).unwrap();
        }
    }

    fn push_sine(
        producer: &mut Producer<f32>,
        frames: usize,
        frequency: f32,
        amplitude: f32,
        phase: &mut f32,
    ) {
        let delta = TAU * frequency / RATE;
        for _ in 0..frames {
            let value = phase.sin() * amplitude;
            producer.push(value).unwrap();
            producer.push(value).unwrap();
            *phase += delta;
            if *phase >= TAU {
                *phase -= TAU;
            }
        }
    }

    fn render_block(bus: &mut InputBus, frames: usize) -> Vec<[f32; 2]> {
        bus.read_block(frames, true);
        (0..frames).map(|index| bus.frame(index)).collect()
    }

    fn max_step(previous: [f32; 2], block: &[[f32; 2]]) -> (f32, [f32; 2]) {
        let mut peak = 0.0f32;
        let mut last = previous;
        for &frame in block {
            assert!(frame[0].is_finite() && frame[1].is_finite());
            peak = peak
                .max((frame[0] - last[0]).abs())
                .max((frame[1] - last[1]).abs());
            last = frame;
        }
        (peak, last)
    }

    #[test]
    fn feed_sanitizes_converts_and_resamples() {
        // Feed sanitizes non finite samples.
        {
            let (mut feed, mut consumer, _) = test_feed(64);
            feed.push_samples(
                &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.5, 0.25, 0.5],
                ENGINE_RATE,
                2,
            );
            let mut out = Vec::new();
            while let Ok(sample) = consumer.pop() {
                assert!(sample.is_finite(), "non-finite sample leaked: {sample}");
                out.push(sample);
            }
            assert_eq!(out, vec![0.0, 0.0, 0.0, 0.5]);
        }

        // Feed overrun keeps phase non negative and counts once.
        {
            // Tiny ring (4 samples = 2 stereo frames) forces immediate overrun.
            let (mut feed, mut consumer, stats) = test_feed(4);
            let input = vec![0.25f32; 32];
            feed.push_samples(&input, ENGINE_RATE, 2);
            assert_eq!(stats.overruns(), 1);
            assert!(
                feed.phase >= 0.0,
                "phase must stay non-negative after overrun, got {}",
                feed.phase
            );
            // Drain and verify next push produces clean bounded frames.
            while consumer.pop().is_ok() {}
            feed.push_samples(&[0.5, -0.5, 0.5, -0.5], ENGINE_RATE, 2);
            while let Ok(sample) = consumer.pop() {
                assert!(sample.is_finite() && sample.abs() <= 0.5 + 1.0e-6);
            }
        }

        // Feed extracts channel zero and one from eight channel streams.
        {
            let (mut feed, mut consumer, stats) = test_feed(4096);
            let frames = 200usize;
            let mut samples = Vec::with_capacity(frames * 8);
            for index in 0..frames {
                let left = 0.5 + index as f32 * 0.001;
                let right = -0.25;
                samples.push(left);
                samples.push(right);
                for channel in 2..8 {
                    samples.push(if channel % 2 == 0 { 0.9 } else { -0.9 });
                }
            }
            feed.push_samples(&samples, ENGINE_RATE, 8);
            let mut count = 0usize;
            while consumer.slots() >= 2 {
                let left = consumer.pop().unwrap();
                let right = consumer.pop().unwrap();
                let expected_left = 0.5 + count as f32 * 0.001;
                assert!(
                    (left - expected_left).abs() < 1.0e-4,
                    "left frame {count}: {left} != {expected_left}"
                );
                assert!(
                    (right + 0.25).abs() < 1.0e-4,
                    "right frame {count}: {right}"
                );
                count += 1;
            }
            assert_eq!(count, frames - 1);
            assert_eq!(stats.overruns(), 0);
        }

        // Feed preserves 44k1 duration amplitude and frequency.
        {
            let (producer, consumer) = RingBuffer::new(INPUT_RING_SAMPLES);
            let stats = Arc::new(InputStats::default());
            let mut feed = FeedState {
                producer,
                stats: stats.clone(),
                phase: 0.0,
                last: [0.0, 0.0],
                primed: false,
                session_gen: 0,
                source_rate: 0,
                channels: 0,
                engine_rate: ENGINE_RATE,
            };
            let mut bus = InputBus::new(consumer, stats.clone());
            let source_rate = 44_100u32;
            let delta = TAU * 1000.0 / source_rate as f32;
            let mut source_phase = 0.0f32;
            let block = 480usize;
            let blocks = 103usize; // ~1.03 s of output
            let mut out = Vec::with_capacity(block * blocks);
            for _ in 0..blocks {
                let mut samples = Vec::with_capacity(441 * 2);
                for _ in 0..441 {
                    let value = source_phase.sin() * 0.5;
                    samples.push(value);
                    samples.push(-value);
                    source_phase += delta;
                }
                feed.push_samples(&samples, source_rate, 2);
                out.extend_from_slice(&render_block(&mut bus, block));
            }
            assert_eq!(out.len(), block * blocks);
            assert_eq!(stats.underruns(), 0);
            assert_eq!(stats.overruns(), 0);

            let skip = block * 5;
            let mut crossings = 0usize;
            let mut previous = out[skip][0];
            let mut peak = 0.0f32;
            for frame in &out[skip..] {
                assert!(frame[0].is_finite() && frame[1].is_finite());
                peak = peak.max(frame[0].abs());
                if (previous < 0.0 && frame[0] >= 0.0) || (previous > 0.0 && frame[0] <= 0.0) {
                    crossings += 1;
                }
                previous = frame[0];
            }
            let duration = (out.len() - skip) as f32 / RATE;
            let measured_hz = crossings as f32 / (2.0 * duration);
            assert!((peak - 0.5).abs() < 0.03, "peak {peak}");
            assert!(
                (measured_hz - 1000.0).abs() < 20.0,
                "measured frequency {measured_hz} Hz"
            );
        }

        // Feed reopen adopts new format and resets resampler state.
        {
            let (mut feed, mut consumer, stats) = test_feed(4096);
            let generation = stats.begin_session();
            feed.reset_for_session(generation);

            // Session 1: 44.1 kHz stereo - output frame count reflects 48 kHz conversion.
            let input_44k = vec![0.5f32; 441 * 2];
            feed.push_samples(&input_44k, 44_100, 2);
            let mut first_count = 0usize;
            while consumer.pop().is_ok() {
                first_count += 1;
            }
            assert_eq!(first_count % 2, 0, "ring must hold complete stereo frames");
            assert!(
                (470..=481).contains(&(first_count / 2)),
                "44.1k frames should convert to ~480 output frames, got {}",
                first_count / 2
            );

            // Session 2: reopen at 48 kHz with distinct left/right ramps. Stale phase/rate state
            // must not survive, and output stereo must stay frame-aligned.
            let generation = stats.begin_session();
            feed.reset_for_session(generation);
            let frames = 200usize;
            let mut samples = Vec::with_capacity(frames * 2);
            for index in 0..frames {
                samples.push(0.25 + index as f32 * 0.001);
                samples.push(-0.5);
            }
            feed.push_samples(&samples, ENGINE_RATE, 2);
            let mut out = Vec::new();
            while consumer.slots() >= INPUT_CHANNELS {
                let left = consumer.pop().unwrap();
                let right = consumer.pop().unwrap();
                out.push([left, right]);
            }
            assert_eq!(out.len(), frames - 1, "48 kHz stereo needs no resampling");
            for (index, frame) in out.iter().enumerate() {
                let expected_left = 0.25 + index as f32 * 0.001;
                assert!(
                    (frame[0] - expected_left).abs() < 1.0e-4,
                    "frame {index} left mismatch: {} vs {expected_left}",
                    frame[0]
                );
                assert!(
                    (frame[1] + 0.5).abs() < 1.0e-4,
                    "frame {index} right mismatch"
                );
            }
        }

        // One corrupt but finite sample used to overflow the filter state, which then stayed NaN and
        // silenced the deck for good.
        {
            let (mut producer, mut bus, _) = test_bus(16_384);
            bus.set_hpf_hz(100.0);
            push_stereo(&mut producer, f32::MAX, f32::MIN, 1_600);
            for _ in 0..3 {
                let block = render_block(&mut bus, 480);
                assert!(block.iter().flatten().all(|sample| sample.abs() < 1_000.0));
            }
            let mut phase = 0.0;
            let mut peak = 0.0f32;
            for _ in 0..100 {
                push_sine(&mut producer, 480, 1_000.0, 0.5, &mut phase);
                peak = render_block(&mut bus, 480)
                    .iter()
                    .flatten()
                    .fold(0.0, |peak, sample| peak.max(sample.abs()));
            }
            assert!((0.4..0.6).contains(&peak), "input did not recover: {peak}");
        }

        // Capture and engine rates keep tone and buffer level without drift.
        {
            for (capture_rate, engine_rate) in [
                (44_100, 44_100),
                (44_100, 48_000),
                (48_000, 44_100),
                (48_000, 48_000),
            ] {
                measure_capture_combo(capture_rate, engine_rate);
            }
        }

        // Capture equal rates are bit exact pass through.
        {
            for rate in [44_100u32, 48_000] {
                let (producer, mut consumer) = RingBuffer::new(INPUT_RING_SAMPLES);
                let stats = Arc::new(InputStats::default());
                let mut feed = FeedState::new(producer, stats);
                feed.set_engine_rate(rate);
                let frames = 300usize;
                let mut input = Vec::with_capacity(frames * 2);
                for index in 0..frames {
                    input.push((index as f32 * 0.003).sin());
                    input.push(0.5 - index as f32 * 0.001);
                }
                feed.push_samples(&input, rate, 2);
                let mut out = Vec::new();
                while consumer.slots() >= INPUT_CHANNELS {
                    out.push([consumer.pop().unwrap(), consumer.pop().unwrap()]);
                }
                assert_eq!(out.len(), frames - 1, "rate {rate}");
                for (index, frame) in out.iter().enumerate() {
                    assert_eq!(frame[0], input[index * 2], "rate {rate} left {index}");
                    assert_eq!(frame[1], input[index * 2 + 1], "rate {rate} right {index}");
                }
            }
        }
    }

    #[test]
    fn jitter_buffer_absorbs_jitter_drift_and_backlog() {
        // Jitter buffer absorbs varying 10 to 40ms callbacks.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            let mut phase = 0.0f32;
            push_sine(&mut producer, PREFILL_FRAMES, 440.0, 0.4, &mut phase);
            let block = 240usize; // 5 ms render blocks
            let pattern = [1440usize, 480, 1920, 960, 960, 1920, 480, 1440];
            let mut previous = [0.0f32, 0.0f32];
            let mut max_delta = 0.0f32;
            let mut peak = 0.0f32;
            for _ in 0..4 {
                for &chunk in &pattern {
                    push_sine(&mut producer, chunk, 440.0, 0.4, &mut phase);
                    let blocks = (chunk / 480) * 2;
                    for _ in 0..blocks {
                        let out = render_block(&mut bus, block);
                        let (step, last) = max_step(previous, &out);
                        max_delta = max_delta.max(step);
                        previous = last;
                        for frame in out {
                            peak = peak.max(frame[0].abs());
                        }
                    }
                }
            }
            assert_eq!(stats.underruns(), 0);
            assert!(peak > 0.3, "burst test produced too little signal: {peak}");
            assert!(
                max_delta < 0.05,
                "unexpected step during jitter: {max_delta}"
            );
            let fill = stats.buffer_ms();
            assert!(
                (10.0..60.0).contains(&fill),
                "jitter buffer fill out of range: {fill} ms"
            );
        }

        // Clock drift is absorbed by gentle servo.
        {
            run_clock_drift(48_100); // ~0.21 % faster than 48 kHz
            run_clock_drift(47_900); // ~0.21 % slower than 48 kHz
        }

        // Burst backlog is trimmed near target without clicks.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            let mut phase = 0.0f32;
            push_sine(&mut producer, PREFILL_FRAMES + 480, 440.0, 0.4, &mut phase);
            let block = 480usize;
            let mut previous = [0.0f32, 0.0f32];
            let mut max_delta = 0.0f32;
            for _ in 0..4 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
            }
            assert_eq!(stats.underruns(), 0, "steady blocks must not underrun");

            // A 500 ms burst is far above the trim threshold and must be discarded gracefully.
            push_sine(&mut producer, 24_000, 440.0, 0.4, &mut phase);
            let out = render_block(&mut bus, block);
            let (step, last) = max_step(previous, &out);
            max_delta = max_delta.max(step);
            previous = last;
            let fill = stats.buffer_ms();
            assert_eq!(
                stats.underruns(),
                0,
                "500 ms burst trim must not starve the renderer"
            );
            assert!(
                (5.0..35.0).contains(&fill),
                "excess backlog should be trimmed near target, got {fill} ms"
            );
            assert!(
                out.iter().any(|frame| frame[0].abs() > 0.05),
                "trimmed 500 ms burst output stayed silent"
            );

            for _ in 0..20 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
                assert!(
                    stats.buffer_ms() < 60.0,
                    "fill grew unbounded: {} ms",
                    stats.buffer_ms()
                );
            }
            assert_eq!(stats.underruns(), 0, "recovery must not underrun");
            assert!(
                max_delta < 0.08,
                "backlog trim introduced a click: delta {max_delta}"
            );

            // 100 ms burst against the default 25 ms target must trim back near target and never
            // stall above 70 ms (the earlier regression).
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            let mut phase = 0.0f32;
            let block = 240usize; // 5 ms blocks; post-block buffer_ms should sit near 20-25 ms.
            push_sine(&mut producer, PREFILL_FRAMES, 440.0, 0.4, &mut phase);
            let mut previous = [0.0f32, 0.0f32];
            let mut max_delta = 0.0f32;
            for _ in 0..4 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
            }
            let steady = stats.buffer_ms();
            assert!(
                (22.0..28.0).contains(&steady),
                "steady fill should sit near the 25 ms target, got {steady} ms"
            );

            // A 100 ms burst far exceeds the tightened ~80 ms soft-trim ceiling.
            push_sine(&mut producer, 4_800, 440.0, 0.4, &mut phase);
            let out = render_block(&mut bus, block);
            let (step, last) = max_step(previous, &out);
            max_delta = max_delta.max(step);
            previous = last;
            let after_burst = stats.buffer_ms();
            assert_eq!(stats.underruns(), 0, "trim must not starve the renderer");
            assert!(
                (10.0..35.0).contains(&after_burst),
                "100 ms burst should trim back near the 25 ms target, got {after_burst} ms"
            );
            assert!(
                after_burst < 70.0,
                "buffer stalled above 70 ms after trim: {after_burst} ms"
            );
            assert!(
                out.iter().any(|frame| frame[0].abs() > 0.05),
                "trimmed output stayed silent"
            );

            // Continue with steady block-sized capture: it must remain near target, never climb.
            let mut max_fill = after_burst;
            for _ in 0..32 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
                let fill = stats.buffer_ms();
                max_fill = max_fill.max(fill);
                assert!(
                    fill < 70.0,
                    "buffer stalled/grew above 70 ms after burst: {fill} ms"
                );
                assert!(
                    fill >= 10.0,
                    "buffer fell toward an underrun after trim: {fill} ms"
                );
            }
            assert_eq!(stats.underruns(), 0);
            assert!(
                max_fill <= 35.0,
                "post-trim buffer should stay near the 25 ms target, peaked at {max_fill} ms"
            );
            assert!(
                max_delta < 0.08,
                "trim and recovery introduced a click: delta {max_delta}"
            );

            // 45 ms custom target: a 100 ms burst trims at the 100 ms ceiling without clicks.
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            let mut phase = 0.0f32;
            let block = 240usize; // 5 ms.
            bus.set_buffer_target_ms(45.0);
            let target = target_frames_for_ms(45.0);
            assert_eq!(target, 2160);
            assert_eq!(trim_high_frames(target), 4800); // 45 + 55 = 100 ms.
            push_sine(&mut producer, target, 440.0, 0.4, &mut phase);
            let mut previous = [0.0f32, 0.0f32];
            let mut max_delta = 0.0f32;
            for _ in 0..8 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
            }
            let steady = stats.buffer_ms();
            assert!(
                (35.0..47.0).contains(&steady),
                "steady 45 ms target fill should be ~40 ms post-block, got {steady}"
            );

            // A 100 ms burst pushes total backlog well above the 100 ms ceiling.
            push_sine(&mut producer, 4_800, 440.0, 0.4, &mut phase);
            let out = render_block(&mut bus, block);
            let (step, last) = max_step(previous, &out);
            max_delta = max_delta.max(step);
            previous = last;
            assert_eq!(stats.underruns(), 0, "trim must not starve the renderer");
            assert!(out.iter().any(|frame| frame[0].abs() > 0.05));
            let after_burst = stats.buffer_ms();
            assert!(
                (25.0..50.0).contains(&after_burst),
                "45 ms target should trim burst back near 40 ms post-block, got {after_burst}"
            );
            for _ in 0..20 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
                let fill = stats.buffer_ms();
                assert!(
                    fill < 60.0 && fill > 20.0,
                    "post-trim fill should stay near the 45 ms target: {fill}"
                );
            }
            assert_eq!(stats.underruns(), 0);
            assert!(
                max_delta < 0.08,
                "45 ms target trim introduced a click: delta {max_delta}"
            );
        }

        // Servo direction and buffer ms units are correct.
        {
            let target = PREFILL_FRAMES;
            // Deadband holds zero drift near the target.
            assert_eq!(servo_wanted_drift(target, target), 0.0);
            // Above target: positive drift -> step = 1 + drift > 1.0 consumes faster (drains).
            let high = servo_wanted_drift(target + target / 2, target);
            assert!(
                high > 0.0,
                "high fill must request positive drift, got {high}"
            );
            assert!(high <= MAX_DRIFT, "drift must stay gentle, got {high}");
            // Below target: negative drift -> step = 1 + drift < 1.0 consumes slower (refills).
            let low = servo_wanted_drift(target - target / 2, target);
            assert!(low < 0.0, "low fill must request negative drift, got {low}");
            assert!(low >= -MAX_DRIFT, "drift must stay gentle, got {low}");
            // buffer_ms takes frames, not interleaved stereo samples.
            assert!((frames_to_ms(PREFILL_FRAMES, ENGINE_RATE) - 25.0).abs() < 1.0e-4);
        }

        // Ring reset drains stale backlog within per block budget.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            let generation = stats.begin_session();
            let stale_frames = INPUT_DRAIN_FRAMES_PER_BLOCK + 512;
            push_stereo(&mut producer, 0.9, -0.9, stale_frames);

            let first = render_block(&mut bus, 480);
            assert!(first.iter().all(|frame| frame == &[0.0, 0.0]));
            assert_eq!(
                bus.available_frames(),
                stale_frames - INPUT_DRAIN_FRAMES_PER_BLOCK
            );
            assert!(!stats.render_ready_for(generation));

            let second = render_block(&mut bus, 480);
            assert!(second.iter().all(|frame| frame == &[0.0, 0.0]));
            assert_eq!(bus.available_frames(), 0);
            assert!(stats.render_ready_for(generation));

            push_stereo(&mut producer, 0.3, -0.3, PREFILL_FRAMES);
            let fresh = render_block(&mut bus, 480);
            assert!(fresh.iter().any(|frame| frame[0].abs() > 0.05));
            assert!(
                fresh
                    .iter()
                    .all(|frame| frame[0].abs() < 0.5 && frame[1].abs() < 0.5),
                "stale pre-reset samples leaked into the fresh block"
            );
        }

        // Dynamic buffer target glides and trims without clicks.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            let mut phase = 0.0f32;
            let block = 240usize; // 5 ms blocks.
            bus.set_buffer_target_ms(80.0);
            push_sine(
                &mut producer,
                target_frames_for_ms(80.0),
                440.0,
                0.4,
                &mut phase,
            );
            let mut previous = [0.0f32, 0.0f32];
            let mut max_delta = 0.0f32;
            for index in 0..8 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
                assert!(
                    out.iter()
                        .all(|frame| frame[0].is_finite() && frame[1].is_finite())
                );
                if index == 7 {
                    let fill = stats.buffer_ms();
                    assert!(
                        (70.0..82.0).contains(&fill),
                        "steady fill at 80 ms target should be ~75 ms post-block, got {fill}"
                    );
                }
            }

            // Lower 80 -> 20 ms. The new ceiling is 75 ms, so the existing ~75+ ms fill trims
            // straight back toward 20 ms through the 4 ms crossfade rather than clicking.
            bus.set_buffer_target_ms(20.0);
            assert_eq!(trim_high_frames(bus.target_frames), 3600);
            push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
            let out = render_block(&mut bus, block);
            let (step, last) = max_step(previous, &out);
            max_delta = max_delta.max(step);
            previous = last;
            assert!(
                out.iter()
                    .all(|frame| frame[0].is_finite() && frame[1].is_finite())
            );
            let fill = stats.buffer_ms();
            assert!(
                (5.0..30.0).contains(&fill),
                "lowering 80->20 ms should trim near the new target, got {fill} ms"
            );
            assert_eq!(stats.underruns(), 0);

            for _ in 0..8 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
                assert!(!out.is_empty());
            }
            let fill_low = stats.buffer_ms();
            assert!(
                (8.0..25.0).contains(&fill_low),
                "20 ms target steady fill out of range: {fill_low}"
            );

            // Raise 20 -> 45 ms: the fill servo slows consumption (negative drift) to refill.
            bus.set_buffer_target_ms(45.0);
            for _ in 0..60 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
                assert!(
                    out.iter()
                        .all(|frame| frame[0].is_finite() && frame[1].is_finite())
                );
            }
            assert!(
                bus.drift < -0.003,
                "raising target should request negative drift, got {}",
                bus.drift
            );
            let fill_raised = stats.buffer_ms();
            assert!(
                fill_raised > fill_low + 0.5,
                "fill should grow while refilling: {fill_low} -> {fill_raised}"
            );

            // Lower 45 -> 20 ms again: servo drift turns positive and output stays click-free.
            bus.set_buffer_target_ms(20.0);
            for _ in 0..30 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
            }
            assert!(
                bus.drift > 0.0,
                "lowering target should drain via positive drift"
            );
            assert_eq!(stats.underruns(), 0);
            assert!(
                max_delta < 0.08,
                "dynamic target changes introduced a click: delta {max_delta}"
            );
        }
    }

    fn run_clock_drift(capture_rate: u32) {
        let (producer, consumer) = RingBuffer::new(INPUT_RING_SAMPLES);
        let stats = Arc::new(InputStats::default());
        let mut feed = FeedState {
            producer,
            stats: stats.clone(),
            phase: 0.0,
            last: [0.0, 0.0],
            primed: false,
            session_gen: 0,
            source_rate: 0,
            channels: 0,
            engine_rate: ENGINE_RATE,
        };
        let mut bus = InputBus::new(consumer, stats.clone());
        let delta = TAU * 440.0 / capture_rate as f32;
        let mut source_phase = 0.0f32;
        let mut source_fraction = 0.0f64;
        let block = 480usize;
        let blocks = 600usize;
        let mut previous = [0.0f32, 0.0f32];
        let mut max_delta = 0.0f32;
        let mut peak = 0.0f32;
        let mut fills = Vec::new();
        for index in 0..blocks {
            source_fraction += block as f64 * capture_rate as f64 / RATE as f64;
            let frames = source_fraction.floor() as usize;
            source_fraction -= frames as f64;
            let mut samples = Vec::with_capacity(frames * 2);
            for _ in 0..frames {
                let value = source_phase.sin() * 0.4;
                samples.push(value);
                samples.push(value);
                source_phase += delta;
                if source_phase >= TAU {
                    source_phase -= TAU;
                }
            }
            feed.push_samples(&samples, capture_rate, 2);
            let out = render_block(&mut bus, block);
            let (step, last) = max_step(previous, &out);
            max_delta = max_delta.max(step);
            previous = last;
            for frame in &out {
                peak = peak.max(frame[0].abs());
            }
            if index >= 60 {
                fills.push(stats.buffer_ms());
            }
        }
        assert_eq!(stats.underruns(), 0, "capture rate {capture_rate}");
        assert_eq!(stats.overruns(), 0, "capture rate {capture_rate}");
        assert!(peak > 0.3, "capture rate {capture_rate}: peak {peak}");
        let min = fills.iter().copied().fold(f32::INFINITY, f32::min);
        let max = fills.iter().copied().fold(0.0f32, f32::max);
        let final_fill = *fills.last().unwrap();
        assert!(
            min > 12.0 && max < 42.0,
            "capture rate {capture_rate}: fill range {min}..{max} ms"
        );
        assert!(
            (final_fill - 25.0).abs() < 10.0,
            "capture rate {capture_rate}: final fill {final_fill} ms"
        );
        assert!(
            max_delta < 0.06,
            "capture rate {capture_rate}: delta {max_delta}"
        );
    }

    #[test]
    fn underruns_fade_recover_and_count_only_real_drops() {
        // Underrun counts once fades cleanly and recovers.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            push_stereo(&mut producer, 0.4, -0.3, PREFILL_FRAMES);
            let block = 480usize;
            let mut previous = [0.0f32, 0.0f32];
            let mut max_delta = 0.0f32;
            for _ in 0..5 {
                push_stereo(&mut producer, 0.4, -0.3, block);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
            }
            assert!((previous[0] - 0.4).abs() < 0.02, "steady {previous:?}");
            assert!((previous[1] + 0.3).abs() < 0.02, "steady {previous:?}");
            assert_eq!(stats.underruns(), 0);

            let before = stats.underruns();
            let mut outage = Vec::new();
            for _ in 0..12 {
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
                outage.extend_from_slice(&out);
            }
            assert_eq!(
                stats.underruns(),
                before + 1,
                "one underrun per outage event"
            );
            assert!(
                outage
                    .iter()
                    .rev()
                    .take(block * 3)
                    .all(|frame| frame[0] == 0.0 && frame[1] == 0.0),
                "outage should settle to exact silence"
            );
            let fade_out = outage
                .iter()
                .filter(|frame| frame[0] > 0.0 && frame[0] < 0.399)
                .count();
            assert!(
                (FADE_FRAMES - 3..=FADE_FRAMES + 3).contains(&fade_out),
                "expected fade-out over about {FADE_FRAMES} frames, saw {fade_out}"
            );

            // Short outage resumes once a small cushion is available, fading back in.
            push_stereo(&mut producer, 0.4, -0.3, 720);
            let resumed = render_block(&mut bus, block);
            assert!(
                (resumed[0][0]).abs() < 1.0e-4,
                "fade-in should start from silence: {:?}",
                resumed[0]
            );
            let (step, last) = max_step(previous, &resumed);
            max_delta = max_delta.max(step);
            previous = last;
            assert!((previous[0] - 0.4).abs() < 0.02, "resumed {previous:?}");
            let fade_in = resumed
                .iter()
                .filter(|frame| frame[0] > 0.0 && frame[0] < 0.399)
                .count();
            assert!(
                (FADE_FRAMES - 3..=FADE_FRAMES + 3).contains(&fade_in),
                "expected fade-in over about {FADE_FRAMES} frames, saw {fade_in}"
            );
            assert_eq!(stats.underruns(), before + 1);

            for _ in 0..5 {
                push_stereo(&mut producer, 0.4, -0.3, block);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
            }
            assert_eq!(stats.underruns(), before + 1);
            assert!(
                max_delta < 0.02,
                "underrun fade produced a click: delta {max_delta}"
            );
        }

        // Long outage requires full prefill before resuming.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            push_stereo(&mut producer, 0.4, -0.3, PREFILL_FRAMES);
            let block = 480usize;
            let _ = render_block(&mut bus, block);
            // Long outage (> 250 ms of silence); the ring first drains and then stays silent.
            for _ in 0..32 {
                let _ = render_block(&mut bus, block);
            }
            for _ in 0..4 {
                let out = render_block(&mut bus, block);
                assert!(out.iter().all(|frame| frame[0] == 0.0));
            }
            assert_eq!(stats.underruns(), 1);

            // Less than the full prefill target must stay silent after a long outage.
            push_stereo(&mut producer, 0.4, -0.3, PREFILL_FRAMES - 200);
            let out = render_block(&mut bus, block);
            assert!(
                out.iter().all(|frame| frame[0] == 0.0),
                "long outage resumed before full prefill"
            );
            assert_eq!(stats.underruns(), 1);

            push_stereo(&mut producer, 0.4, -0.3, 400);
            let out = render_block(&mut bus, block);
            assert!(
                out.iter().any(|frame| frame[0].abs() > 0.1),
                "stream did not resume once prefill completed"
            );
            assert_eq!(stats.underruns(), 1);
        }

        // Startup grace waits 150ms without underrun then counts real outage.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            let generation = stats.begin_session();
            let block = 480usize; // 10 ms at 48 kHz
            for _ in 0..15 {
                let out = render_block(&mut bus, block);
                assert!(out.iter().all(|frame| frame == &[0.0, 0.0]));
            }
            assert_eq!(
                stats.underruns(),
                0,
                "150 ms startup silence must not trip DROPS"
            );
            assert_eq!(stats.overruns(), 0);
            assert_eq!(stats.buffer_ms(), 0.0);
            assert!(!stats.clip_latched());
            assert!(stats.render_ready_for(generation));

            let mut phase = 0.0f32;
            push_sine(
                &mut producer,
                PREFILL_FRAMES + block,
                440.0,
                0.4,
                &mut phase,
            );
            let out = render_block(&mut bus, block);
            assert!(out.iter().any(|frame| frame[0].abs() > 0.05));
            for _ in 0..4 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let _ = render_block(&mut bus, block);
            }
            assert_eq!(stats.underruns(), 0);

            // After the stream was prefilled and playing unmuted, a real empty-ring outage counts
            // exactly one UR event.
            for _ in 0..5 {
                let _ = render_block(&mut bus, block);
            }
            assert_eq!(stats.underruns(), 1);
        }

        // Muted stall keeps ur silent and unmuted prefilled outage counts.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            let block = 480usize;
            let mut phase = 0.0f32;
            push_sine(&mut producer, PREFILL_FRAMES, 440.0, 0.4, &mut phase);
            for _ in 0..4 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let _ = render_block(&mut bus, block);
            }
            assert_eq!(stats.underruns(), 0);

            bus.set_muted(true);
            let mut muted_out = Vec::new();
            for _ in 0..40 {
                let out = render_block(&mut bus, block);
                muted_out.extend_from_slice(&out);
            }
            assert_eq!(stats.underruns(), 0, "muted stall must not count UR");
            assert_eq!(stats.overruns(), 0, "muted stall must not count OR");
            assert!(
                muted_out[muted_out.len() - block..]
                    .iter()
                    .all(|frame| frame == &[0.0, 0.0]),
                "muted stall should remain silent"
            );

            // Unmute while starved: still no alarm until playback has actually prefilled again.
            bus.set_muted(false);
            for _ in 0..4 {
                let _ = render_block(&mut bus, block);
            }
            assert_eq!(stats.underruns(), 0);

            phase = 0.0;
            push_sine(
                &mut producer,
                PREFILL_FRAMES + block,
                440.0,
                0.4,
                &mut phase,
            );
            let resumed = render_block(&mut bus, block);
            assert!(resumed.iter().any(|frame| frame[0].abs() > 0.05));
            assert_eq!(stats.underruns(), 0);

            // A real unmuted outage after prefilled playback counts one UR.
            for _ in 0..5 {
                let _ = render_block(&mut bus, block);
            }
            assert_eq!(stats.underruns(), 1);
        }

        // Muted or prerender overruns do not trip drops.
        {
            let (mut feed, _consumer, stats) = test_feed(4); // tiny ring forces overrun
            let input = vec![0.25f32; 32];

            // Before the render bus has reset for the session, startup overflow is suppressed.
            let generation = stats.begin_session();
            feed.reset_for_session(generation);
            feed.push_samples(&input, ENGINE_RATE, 2);
            assert_eq!(
                stats.overruns(),
                0,
                "prerender overflow must not trip DROPS"
            );

            // Once the render bus is ready, muted overflow is still suppressed.
            stats.mark_render_session(generation);
            stats.set_muted(true);
            feed.push_samples(&input, ENGINE_RATE, 2);
            assert_eq!(stats.overruns(), 0, "muted overflow must not trip DROPS");

            // Unmuted and render-ready overflow is a real OR.
            stats.set_muted(false);
            feed.push_samples(&input, ENGINE_RATE, 2);
            assert_eq!(stats.overruns(), 1);
        }
    }

    #[test]
    fn mute_disable_and_source_cycles_are_click_free() {
        // Mute ramps click free drains ring and meters raw input.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            let mut phase = 0.0f32;
            push_sine(&mut producer, PREFILL_FRAMES, 440.0, 0.4, &mut phase);
            let block = 480usize;
            let mut previous = [0.0f32, 0.0f32];
            let mut max_delta = 0.0f32;
            for _ in 0..4 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
            }
            assert_eq!(stats.underruns(), 0);
            let _ = stats.take_peak_levels();

            bus.set_muted(true);
            let mut first_muted = Vec::new();
            for index in 0..6 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
                if index == 0 {
                    first_muted = out;
                }
            }
            assert!(
                first_muted[MUTE_RAMP_FRAMES - 1..]
                    .iter()
                    .all(|frame| frame[0] == 0.0 && frame[1] == 0.0),
                "muted output should reach exact zero after the ramp"
            );
            assert!(
                max_delta < 0.05,
                "mute ramp stepped too far: delta {max_delta}"
            );
            assert_eq!(stats.underruns(), 0);
            let fill = stats.buffer_ms();
            assert!(
                (5.0..60.0).contains(&fill),
                "ring was not kept drained while muted: {fill} ms"
            );
            let (peak_left, peak_right) = stats.take_peak_levels();
            assert!(
                peak_left > 0.2 && peak_right > 0.2,
                "pre-mute peaks missing while muted: {peak_left}, {peak_right}"
            );

            bus.set_muted(false);
            push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
            let out = render_block(&mut bus, block);
            let (step, _) = max_step(previous, &out);
            max_delta = max_delta.max(step);
            let unmute_peak = out
                .iter()
                .map(|frame| frame[0].abs())
                .fold(0.0f32, f32::max);
            assert!(unmute_peak > 0.3, "unmute was not warm: peak {unmute_peak}");
            assert!(
                max_delta < 0.05,
                "unmute ramp stepped too far: delta {max_delta}"
            );
            assert_eq!(stats.underruns(), 0);

            // Muted outages are deliberately silent in the health counters: no false DROPS.
            let before = stats.underruns();
            bus.set_muted(true);
            for _ in 0..8 {
                let _ = render_block(&mut bus, block);
            }
            assert_eq!(
                stats.underruns(),
                before,
                "UR must not increment while muted"
            );
        }

        // Disabled tears down and enabled prefills before sound.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            push_stereo(&mut producer, 0.5, -0.5, PREFILL_FRAMES + 300);
            bus.read_block(480, false);
            for index in 0..480 {
                assert_eq!(bus.frame(index), [0.0, 0.0]);
            }
            assert_eq!(stats.underruns(), 0);
            assert_eq!(stats.buffer_ms(), 0.0);

            // Empty enabled start waits silently in startup grace: no false UR.
            bus.read_block(480, true);
            for index in 0..480 {
                assert_eq!(bus.frame(index), [0.0, 0.0]);
            }
            assert_eq!(stats.underruns(), 0);
            assert_eq!(stats.buffer_ms(), 0.0);

            // Partial prefill below the 25 ms target must not produce sound or count an outage.
            push_stereo(&mut producer, 0.4, -0.3, PREFILL_FRAMES - 200);
            bus.read_block(480, true);
            for index in 0..480 {
                assert_eq!(bus.frame(index), [0.0, 0.0]);
            }
            assert_eq!(stats.underruns(), 0);

            // Completing the prefill starts playback.
            push_stereo(&mut producer, 0.4, -0.3, 400);
            let out = render_block(&mut bus, 480);
            assert!(out.iter().any(|frame| frame[0].abs() > 0.05));
            assert_eq!(stats.underruns(), 0);
            assert!(stats.buffer_ms() > 5.0);

            // Disabling while playing drains stale frames and resets the jitter state.
            push_stereo(&mut producer, 0.5, -0.5, 900);
            bus.read_block(480, false);
            for index in 0..480 {
                assert_eq!(bus.frame(index), [0.0, 0.0]);
            }
            assert_eq!(stats.underruns(), 0);
            assert_eq!(stats.buffer_ms(), 0.0);

            // Re-enabling must prefill again before producing audio.
            push_stereo(&mut producer, 0.4, -0.3, PREFILL_FRAMES - 400);
            bus.read_block(480, true);
            for index in 0..480 {
                assert_eq!(bus.frame(index), [0.0, 0.0]);
            }
            assert_eq!(stats.underruns(), 0);
            push_stereo(&mut producer, 0.4, -0.3, 600);
            let out = render_block(&mut bus, 480);
            assert!(out.iter().any(|frame| frame[0].abs() > 0.05));
            assert_eq!(stats.underruns(), 0);
        }

        // Repeated live file live cycles reset cleanly without static.
        {
            let (producer, consumer) = RingBuffer::new(INPUT_RING_SAMPLES);
            let stats = Arc::new(InputStats::default());
            let mut feed = FeedState {
                producer,
                stats: stats.clone(),
                phase: 0.0,
                last: [0.0, 0.0],
                primed: false,
                session_gen: 0,
                source_rate: 0,
                channels: 0,
                engine_rate: ENGINE_RATE,
            };
            let mut bus = InputBus::new(consumer, stats.clone());
            let block = 480usize;

            for cycle in 0..5 {
                // Reopen as LIVE: new generation, fresh FeedState format, alternate 48k/44.1k to
                // prove the reopened stream adopts its format instead of reusing stale values.
                let source_rate = if cycle % 2 == 0 { ENGINE_RATE } else { 44_100 };
                let generation = stats.begin_session();
                feed.reset_for_session(generation);

                // Simulate stale ring residue from a previous callback, including an odd single
                // sample that must not survive the generation reset or misalign stereo frames.
                let _ = feed.push_frame(0.95, -0.95);
                let _ = feed.push_frame(0.90, -0.90);
                let _ = feed.producer.push(0.77);

                // First enabled render detects the new generation and drains all stale residue
                // before fresh audio; startup grace means no false UR.
                let stale = render_block(&mut bus, block);
                assert!(
                    stale.iter().all(|frame| frame == &[0.0, 0.0]),
                    "cycle {cycle}: stale/odd residue leaked into output"
                );
                assert_eq!(stats.underruns(), 0, "cycle {cycle}: startup UR");
                assert_eq!(stats.overruns(), 0, "cycle {cycle}: startup OR");
                assert_eq!(stats.buffer_ms(), 0.0);

                let mut left_phase = 0.0f32;
                let mut right_phase = 0.0f32;
                let prefill = test_source_frame_count(source_rate, 0.036);
                push_source_sine(
                    &mut feed,
                    source_rate,
                    prefill,
                    &mut left_phase,
                    &mut right_phase,
                );
                let first = render_block(&mut bus, block);
                assert!(
                    first.iter().any(|frame| frame[0].abs() > 0.05),
                    "cycle {cycle}: LIVE did not resume cleanly after re-enable"
                );

                let block_source = test_source_frame_count(source_rate, 0.010);
                let mut steady = Vec::with_capacity(block * 24);
                for _ in 0..24 {
                    push_source_sine(
                        &mut feed,
                        source_rate,
                        block_source,
                        &mut left_phase,
                        &mut right_phase,
                    );
                    let out = render_block(&mut bus, block);
                    steady.extend_from_slice(&out);
                }
                assert_eq!(stats.underruns(), 0, "cycle {cycle}: UR after re-enable");
                assert_eq!(stats.overruns(), 0, "cycle {cycle}: OR after re-enable");
                assert!(
                    steady
                        .iter()
                        .all(|frame| frame[0].is_finite() && frame[1].is_finite()),
                    "cycle {cycle}: non-finite sample after reopen"
                );
                let hz_left = zero_crossing_hz(&steady, 0);
                let hz_right = zero_crossing_hz(&steady, 1);
                assert!(
                    (hz_left - 440.0).abs() < 25.0,
                    "cycle {cycle}: left channel corrupted, {hz_left} Hz"
                );
                assert!(
                    (hz_right - 660.0).abs() < 35.0,
                    "cycle {cycle}: right channel corrupted/swapped, {hz_right} Hz"
                );
                let mut previous = steady[0];
                let mut max_delta = 0.0f32;
                for &frame in &steady[1..] {
                    max_delta = max_delta
                        .max((frame[0] - previous[0]).abs())
                        .max((frame[1] - previous[1]).abs());
                    previous = frame;
                }
                assert!(
                    max_delta < 0.09,
                    "cycle {cycle}: static/click discontinuity, delta {max_delta}"
                );

                // LIVE -> FILE teardown: drains ring, resets resampler/filter state and resets buffer.
                bus.read_block(block, false);
                assert_eq!(stats.buffer_ms(), 0.0);
                assert_eq!(stats.underruns(), 0);
            }
        }
    }

    #[test]
    fn meters_and_waveform_history_reset_correctly() {
        // Stats meter peaks clip buffer and reset.
        {
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            for index in 0..PREFILL_FRAMES {
                if index < 100 {
                    push_stereo(&mut producer, 1.25, -0.5, 1);
                } else {
                    push_stereo(&mut producer, 0.25, -0.25, 1);
                }
            }
            bus.read_block(480, true);
            let (left, right) = stats.take_peak_levels();
            assert!((left - 1.25).abs() < 0.01, "left peak {left}");
            assert!((right - 0.5).abs() < 0.01, "right peak {right}");
            assert!(stats.clip_latched());
            // take_peak_levels is destructive.
            assert_eq!(stats.take_peak_levels(), (0.0, 0.0));
            // peak_levels is a non-destructive latest reading.
            let (latest_left, latest_right) = stats.peak_levels();
            assert!((latest_left - 1.25).abs() < 0.01);
            assert!((latest_right - 0.5).abs() < 0.01);

            bus.read_block(480, true);
            let (left, right) = stats.take_peak_levels();
            assert!((left - 0.25).abs() < 0.01, "left peak {left}");
            assert!((right - 0.25).abs() < 0.01, "right peak {right}");
            assert!(stats.clip_latched(), "clip latch must persist until reset");

            stats.reset();
            assert_eq!(stats.underruns(), 0);
            assert_eq!(stats.overruns(), 0);
            assert!(!stats.clip_latched());
            assert_eq!(stats.take_peak_levels(), (0.0, 0.0));
            assert_eq!(stats.peak_levels(), (0.0, 0.0));
            assert_eq!(stats.buffer_ms(), 0.0);

            push_stereo(&mut producer, 1.5, 0.1, 480);
            bus.read_block(480, true);
            assert!(stats.clip_latched());
            let (latest_left, _) = stats.peak_levels();
            assert!((latest_left - 1.5).abs() < 0.01, "peak {latest_left}");
        }

        // Waveform history wraps chronologically and records pre mute peaks.
        {
            let block = 240usize;
            assert_eq!(INPUT_WAVEFORM_BIN_FRAMES, 1200);
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            let total_bins = INPUT_WAVEFORM_BINS + 10;
            let blocks = total_bins * (INPUT_WAVEFORM_BIN_FRAMES / block);
            let mut pushed = 0usize;
            for frame in 0..PREFILL_FRAMES {
                push_pattern_frame(&mut producer, frame);
                pushed += 1;
            }
            for _ in 0..blocks {
                for _ in 0..block {
                    push_pattern_frame(&mut producer, pushed);
                    pushed += 1;
                }
                let _ = render_block(&mut bus, block);
            }
            assert!(pushed >= total_bins * INPUT_WAVEFORM_BIN_FRAMES);

            // The ring holds 202 bins; the last 192 are bins 10..=201 (oldest -> newest).
            let first_visible = total_bins - INPUT_WAVEFORM_BINS;
            let mut history = vec![0.0f32; INPUT_WAVEFORM_BINS];
            assert_eq!(stats.waveform_into(&mut history), INPUT_WAVEFORM_BINS);
            for (slot, &value) in history.iter().enumerate() {
                assert!(value.is_finite() && (0.0..=1.0).contains(&value));
                let want = pattern_peak(first_visible + slot);
                assert!(
                    (value - want).abs() < 1.0e-4,
                    "slot {slot}: {value} != {want} (chronological order)"
                );
            }
            let newest = pattern_peak(total_bins - 1);
            assert!(
                (history[INPUT_WAVEFORM_BINS - 1] - newest).abs() < 1.0e-4,
                "newest bin must be last: {} != {newest}",
                history[INPUT_WAVEFORM_BINS - 1]
            );

            // A shorter slice still ends at the newest bin.
            let mut short = [0.0f32; 8];
            assert_eq!(stats.waveform_into(&mut short), 8);
            for (slot, &value) in short.iter().enumerate() {
                let want = pattern_peak(total_bins - 8 + slot);
                assert!(
                    (value - want).abs() < 1.0e-4,
                    "short slot {slot}: {value} != {want}"
                );
            }

            // Oversized slices get at most 192 bins and the remainder is zero-filled.
            let mut large = vec![9.9f32; INPUT_WAVEFORM_BINS + 8];
            assert_eq!(stats.waveform_into(&mut large), INPUT_WAVEFORM_BINS);
            assert!(large[INPUT_WAVEFORM_BINS..].iter().all(|&v| v == 0.0));
            assert_eq!(stats.waveform_into(&mut []), 0);

            // Muted output is zero after the ramp, but the waveform still records pre-mute peaks.
            bus.set_muted(true);
            let mut last_muted = Vec::new();
            for _ in 0..6 {
                push_stereo(&mut producer, 0.5, -0.5, block);
                let out = render_block(&mut bus, block);
                last_muted = out;
            }
            assert!(
                last_muted
                    .iter()
                    .all(|frame| frame[0] == 0.0 && frame[1] == 0.0),
                "muted render must be silent after the ramp"
            );
            let (left, right) = stats.take_peak_levels();
            assert!(
                left > 0.45 && right > 0.45,
                "pre-mute meter {left}, {right}"
            );
            let mut muted_history = vec![0.0f32; INPUT_WAVEFORM_BINS];
            stats.waveform_into(&mut muted_history);
            let newest_muted = muted_history[INPUT_WAVEFORM_BINS - 1];
            assert!(
                (newest_muted - 0.5).abs() < 1.0e-3,
                "waveform must record pre-mute peaks while muted: {newest_muted}"
            );

            // Disabled teardown clears both the ring and the in-progress bin accumulator.
            bus.read_block(block, false);
            assert_eq!(stats.waveform_cursor.load(ORDER), 0);
            assert_eq!(stats.waveform_bin_frames.load(ORDER), 0);
            let mut cleared = vec![9.0f32; INPUT_WAVEFORM_BINS];
            assert_eq!(stats.waveform_into(&mut cleared), INPUT_WAVEFORM_BINS);
            assert!(cleared.iter().all(|&v| v == 0.0));
        }

        // Waveform clears on teardown and clear but survives stats reset.
        {
            let block = 240usize;
            let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
            // Prime with 1200 frames, then render 720 frames (< one 25 ms bin) of 0.4 DC so the
            // in-progress accumulator holds a non-zero peak while no full bin exists yet.
            push_stereo(&mut producer, 0.4, -0.4, PREFILL_FRAMES);
            for _ in 0..3 {
                push_stereo(&mut producer, 0.4, -0.4, block);
                let _ = render_block(&mut bus, block);
            }
            let mut history = vec![9.0f32; INPUT_WAVEFORM_BINS];
            stats.waveform_into(&mut history);
            assert!(history.iter().all(|&v| v == 0.0), "no bin completed yet");
            assert!(stats.waveform_bin_frames.load(ORDER) > 0);

            bus.read_block(block, false);
            assert_eq!(stats.waveform_bin_frames.load(ORDER), 0);
            assert_eq!(stats.waveform_cursor.load(ORDER), 0);

            // Re-enabling with 1200 frames of silence must push a zero bin, proving the stale 0.4
            // partial accumulator was cleared by teardown.
            push_stereo(&mut producer, 0.0, 0.0, PREFILL_FRAMES);
            for _ in 0..5 {
                push_stereo(&mut producer, 0.0, 0.0, block);
                let _ = render_block(&mut bus, block);
            }
            stats.waveform_into(&mut history);
            assert!(
                history.iter().all(|&v| v == 0.0),
                "stale partial bin leaked through teardown: {:?}",
                history[INPUT_WAVEFORM_BINS - 1]
            );

            // Feed a full bin of 0.6 and verify reset() keeps the waveform while clear_waveform()
            // blanks it.
            for _ in 0..5 {
                push_stereo(&mut producer, 0.6, 0.6, block);
                let _ = render_block(&mut bus, block);
            }
            let mut before_reset = vec![0.0f32; INPUT_WAVEFORM_BINS];
            stats.waveform_into(&mut before_reset);
            assert!(
                (before_reset[INPUT_WAVEFORM_BINS - 1] - 0.6).abs() < 0.02,
                "newest bin {}",
                before_reset[INPUT_WAVEFORM_BINS - 1]
            );
            stats.reset();
            let mut after_reset = vec![0.0f32; INPUT_WAVEFORM_BINS];
            stats.waveform_into(&mut after_reset);
            assert_eq!(
                before_reset, after_reset,
                "stats.reset must not blank waveform"
            );
            stats.clear_waveform();
            assert_eq!(stats.waveform_cursor.load(ORDER), 0);
            assert_eq!(stats.waveform_bin_frames.load(ORDER), 0);
            let mut after_clear = vec![9.0f32; INPUT_WAVEFORM_BINS];
            stats.waveform_into(&mut after_clear);
            assert!(after_clear.iter().all(|&v| v == 0.0));
        }
    }

    fn push_pattern_frame(producer: &mut Producer<f32>, frame_index: usize) {
        let bin = frame_index / INPUT_WAVEFORM_BIN_FRAMES;
        let within = frame_index % INPUT_WAVEFORM_BIN_FRAMES;
        let value = if (400..800).contains(&within) {
            let index = bin % 200;
            if index == 0 {
                0.01
            } else {
                0.01 + 0.0048 * index as f32
            }
        } else {
            0.0
        };
        producer.push(value).unwrap();
        producer.push(-value).unwrap();
    }

    fn pattern_peak(bin: usize) -> f32 {
        let index = bin % 200;
        if index == 0 {
            0.01
        } else {
            0.01 + 0.0048 * index as f32
        }
    }

    #[test]
    fn live_hpf_and_width_conditioning() {
        // Hpf off bypass matches unfiltered reference exactly.
        {
            let (mut producer_ref, mut bus_ref, _) = test_bus(INPUT_RING_SAMPLES);
            let (mut producer_test, mut bus_test, _) = test_bus(INPUT_RING_SAMPLES);
            bus_test.set_hpf_hz(0.0);
            bus_test.set_width_pct(100.0);
            let mut phase_ref = 0.0f32;
            let mut phase_test = 0.0f32;
            push_sine(
                &mut producer_ref,
                PREFILL_FRAMES,
                440.0,
                0.4,
                &mut phase_ref,
            );
            push_sine(
                &mut producer_test,
                PREFILL_FRAMES,
                440.0,
                0.4,
                &mut phase_test,
            );
            for _ in 0..10 {
                push_sine(&mut producer_ref, 480, 440.0, 0.4, &mut phase_ref);
                push_sine(&mut producer_test, 480, 440.0, 0.4, &mut phase_test);
                let reference = render_block(&mut bus_ref, 480);
                let bypassed = render_block(&mut bus_test, 480);
                assert_eq!(reference, bypassed, "HPF OFF must be a bit-exact bypass");
            }
        }

        // Hpf attenuates lows and keeps highs near unity.
        {
            let reference_rms = 0.4 / 2.0f32.sqrt();
            let low = render_steady_tone(30.0, 0.4, 100.0, 80);
            let low_db = 20.0 * (rms(&low) / reference_rms).log10();
            assert!(
                low_db < -10.0,
                "30 Hz through a 100 Hz HPF should drop >= 10 dB, got {low_db:.2} dB"
            );
            assert!(low_db.is_finite());

            let high = render_steady_tone(1_000.0, 0.4, 100.0, 80);
            let high_db = 20.0 * (rms(&high) / reference_rms).log10();
            assert!(
                high_db.abs() < 0.5,
                "1 kHz reference should stay near unity, got {high_db:.2} dB"
            );
        }

        // Hpf cutoff changes and teardown are click free.
        {
            let (mut producer, mut bus, _stats) = test_bus(INPUT_RING_SAMPLES);
            let block = 240usize;
            let mut phase = 0.0f32;
            push_sine(&mut producer, PREFILL_FRAMES, 440.0, 0.4, &mut phase);
            let mut previous = [0.0f32; 2];
            let mut max_delta = 0.0f32;
            for _ in 0..12 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous, &out);
                max_delta = max_delta.max(step);
                previous = last;
            }

            // Engage from OFF (fades in ~4 ms), then move the cutoff while keeping state.
            for cutoff in [100.0f32, 150.0, 60.0, 20.0, 80.0, 120.0] {
                bus.set_hpf_hz(cutoff);
                for _ in 0..4 {
                    push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                    let out = render_block(&mut bus, block);
                    let (step, last) = max_step(previous, &out);
                    max_delta = max_delta.max(step);
                    previous = last;
                    assert!(
                        out.iter()
                            .all(|frame| frame[0].is_finite() && frame[1].is_finite())
                    );
                }
            }
            assert!(
                max_delta < 0.06,
                "HPF engage/cutoff changes clicked: delta {max_delta}"
            );

            // OFF immediately bypasses (no processing) and resets the filter state.
            bus.set_hpf_hz(0.0);
            assert!(!bus.hpf_active);
            assert_eq!(bus.hpf_hz, 0.0);
            for _ in 0..4 {
                push_sine(&mut producer, block, 440.0, 0.4, &mut phase);
                let out = render_block(&mut bus, block);
                assert!(
                    out.iter()
                        .all(|frame| frame[0].is_finite() && frame[1].is_finite())
                );
            }

            // Teardown resets filter state and fades back in cleanly when live resumes.
            bus.set_hpf_hz(100.0);
            for _ in 0..4 {
                push_stereo(&mut producer, 0.6, -0.6, block);
                let _ = render_block(&mut bus, block);
            }
            bus.read_block(block, false);
            assert_eq!(bus.hpf_wet, 0.0);
            push_stereo(&mut producer, 0.4, -0.4, PREFILL_FRAMES);
            let mut previous_after = [0.0f32; 2];
            let mut after_delta = 0.0f32;
            for _ in 0..6 {
                push_stereo(&mut producer, 0.4, -0.4, block);
                let out = render_block(&mut bus, block);
                let (step, last) = max_step(previous_after, &out);
                after_delta = after_delta.max(step);
                previous_after = last;
                assert!(
                    out.iter()
                        .all(|frame| frame[0].is_finite() && frame[1].is_finite())
                );
            }
            assert!(
                after_delta < 0.08,
                "re-enabling after teardown clicked: delta {after_delta}"
            );
        }

        // Width mid side math and mute gating.
        {
            let left = 0.6f32;
            let right = 0.2f32;
            let mid = (left + right) * 0.5;

            // 0% -> exact mono sum of L and R, both channels identical.
            let mono = steady_dc_last_block(0.0, left, right);
            for frame in &mono {
                assert_eq!(
                    frame[0], frame[1],
                    "0% width must produce identical channels"
                );
                assert!(
                    (frame[0] - mid).abs() < 1.0e-5,
                    "0% width should be the mono sum {mid}, got {frame:?}"
                );
            }

            // 50% -> side component halved: mid +/- 0.5 * original side.
            let half = steady_dc_last_block(50.0, left, right);
            let expected_side = (left - right) * 0.5 * 0.5;
            let last_half = half[half.len() - 1];
            assert!(
                (last_half[0] - (mid + expected_side)).abs() < 1.0e-5
                    && (last_half[1] - (mid - expected_side)).abs() < 1.0e-5,
                "50% width expected ({}, {}), got {:?}",
                mid + expected_side,
                mid - expected_side,
                last_half
            );
            let full_side = (left - right) * 0.5;
            assert!(
                (last_half[0] - last_half[1]).abs() < (left - right).abs()
                    && ((last_half[0] - last_half[1]) * 0.5 - full_side * 0.5).abs() < 1.0e-5
            );

            // 100% (default and explicit) leaves stereo unchanged.
            let full = steady_dc_last_block(100.0, left, right);
            let last_full = full[full.len() - 1];
            assert!(
                (last_full[0] - left).abs() < 1.0e-6 && (last_full[1] - right).abs() < 1.0e-6,
                "100% width must leave stereo unchanged, got {last_full:?}"
            );
            let default = steady_dc_last_block(100.0, left, right);
            assert_eq!(full, default);

            // Fades and mute still work after width processing.
            let (mut producer, mut bus, _) = test_bus(INPUT_RING_SAMPLES);
            bus.set_width_pct(0.0);
            let block = 480usize;
            push_stereo(&mut producer, left, right, PREFILL_FRAMES);
            for _ in 0..3 {
                push_stereo(&mut producer, left, right, block);
                let _ = render_block(&mut bus, block);
            }
            bus.set_muted(true);
            push_stereo(&mut producer, left, right, block);
            let out = render_block(&mut bus, block);
            let tail = &out[out.len() - 64..];
            assert!(
                tail.iter().all(|frame| frame[0] == 0.0 && frame[1] == 0.0),
                "mute should reach exact silence with width active"
            );

            let (mut producer_full, mut bus_full, _) = test_bus(INPUT_RING_SAMPLES);
            let (mut producer_half, mut bus_half, _) = test_bus(INPUT_RING_SAMPLES);
            bus_half.set_width_pct(50.0);
            let block = 480usize;
            let mut phase_full = 0.0f32;
            let mut phase_half = 0.0f32;
            let push_stereo_sine =
                |producer: &mut Producer<f32>, phase: &mut f32, frames: usize| {
                    for _ in 0..frames {
                        let value = phase.sin() * 0.4;
                        producer.push(value).unwrap();
                        producer.push(value * 0.25).unwrap();
                        *phase += TAU * 330.0 / RATE;
                        if *phase >= TAU {
                            *phase -= TAU;
                        }
                    }
                };
            push_stereo_sine(&mut producer_full, &mut phase_full, PREFILL_FRAMES);
            push_stereo_sine(&mut producer_half, &mut phase_half, PREFILL_FRAMES);
            for _ in 0..4 {
                push_stereo_sine(&mut producer_full, &mut phase_full, block);
                push_stereo_sine(&mut producer_half, &mut phase_half, block);
            }
            let full = render_block(&mut bus_full, block);
            let half = render_block(&mut bus_half, block);
            for index in 0..block {
                let full_mid = (full[index][0] + full[index][1]) * 0.5;
                let full_side = (full[index][0] - full[index][1]) * 0.5;
                let half_mid = (half[index][0] + half[index][1]) * 0.5;
                let half_side = (half[index][0] - half[index][1]) * 0.5;
                assert!(
                    (half_mid - full_mid).abs() < 1.0e-5,
                    "mid changed at {index}"
                );
                assert!(
                    (half_side - full_side * 0.5).abs() < 1.0e-5,
                    "side not halved at {index}"
                );
            }
        }

        // Live timing and filter response are equal in ms at both rates.
        {
            let mut low_db = Vec::new();
            let mut high_db = Vec::new();
            for rate in [44_100u32, 48_000] {
                let (_producer, mut bus, _stats) = test_bus(INPUT_RING_SAMPLES);
                bus.set_sample_rate(rate);
                let ms = |frames: usize| frames as f32 * 1000.0 / rate as f32;
                assert!((ms(bus.target_frames) - 25.0).abs() < 0.05, "rate {rate}");
                bus.set_buffer_target_ms(45.0);
                assert!((ms(bus.target_frames) - 45.0).abs() < 0.05, "rate {rate}");
                assert!((ms(bus.fade_frames()) - 4.0).abs() < 0.05, "rate {rate}");
                assert!(
                    (ms(bus.mute_ramp_frames()) - 5.0).abs() < 0.05,
                    "rate {rate}"
                );
                assert!(
                    (ms(bus.long_outage_frames()) - 250.0).abs() < 0.05,
                    "rate {rate}"
                );
                low_db.push(hpf_level_db(rate, 30.0));
                high_db.push(hpf_level_db(rate, 1_000.0));

                // Long outage (> 250 ms) needs the full target before resuming at either rate.
                let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
                bus.set_sample_rate(rate);
                let block = rate as usize / 100;
                let target = bus.target_frames;
                push_stereo(&mut producer, 0.4, -0.3, target);
                let _ = render_block(&mut bus, block);
                for _ in 0..35 {
                    let _ = render_block(&mut bus, block);
                }
                assert_eq!(stats.underruns(), 1, "rate {rate}");
                push_stereo(&mut producer, 0.4, -0.3, target - target / 10);
                let out = render_block(&mut bus, block);
                assert!(
                    out.iter().all(|frame| frame[0] == 0.0),
                    "rate {rate}: long outage resumed before full prefill"
                );
                push_stereo(&mut producer, 0.4, -0.3, target / 10 + 64);
                let out = render_block(&mut bus, block);
                assert!(
                    out.iter().any(|frame| frame[0].abs() > 0.1),
                    "rate {rate}: stream did not resume after full prefill"
                );
            }
            assert!(low_db[0] < -15.0 && low_db[1] < -15.0, "{low_db:?}");
            assert!(
                (low_db[0] - low_db[1]).abs() < 0.2,
                "30 Hz attenuation differs by rate: {low_db:?}"
            );
            assert!(
                high_db.iter().all(|db| db.abs() < 0.5) && (high_db[0] - high_db[1]).abs() < 0.1,
                "1 kHz response differs by rate: {high_db:?}"
            );
        }
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    fn render_steady_tone(frequency: f32, amplitude: f32, hpf_hz: f32, blocks: usize) -> Vec<f32> {
        let (mut producer, mut bus, _) = test_bus(INPUT_RING_SAMPLES);
        bus.set_hpf_hz(hpf_hz);
        let mut phase = 0.0f32;
        push_sine(
            &mut producer,
            PREFILL_FRAMES,
            frequency,
            amplitude,
            &mut phase,
        );
        let block = 480usize;
        let mut samples = Vec::new();
        for index in 0..blocks {
            push_sine(&mut producer, block, frequency, amplitude, &mut phase);
            let out = render_block(&mut bus, block);
            assert!(
                out.iter()
                    .all(|frame| frame[0].is_finite() && frame[1].is_finite()),
                "non-finite output"
            );
            if index >= blocks / 4 {
                samples.extend(out.iter().map(|frame| frame[0]));
            }
        }
        samples
    }

    fn steady_dc_last_block(width_pct: f32, left: f32, right: f32) -> Vec<[f32; 2]> {
        let (mut producer, mut bus, _) = test_bus(INPUT_RING_SAMPLES);
        bus.set_width_pct(width_pct);
        let block = 480usize;
        push_stereo(&mut producer, left, right, PREFILL_FRAMES);
        let mut last = Vec::new();
        for _ in 0..4 {
            push_stereo(&mut producer, left, right, block);
            last = render_block(&mut bus, block);
            assert!(
                last.iter()
                    .all(|frame| frame[0].is_finite() && frame[1].is_finite())
            );
        }
        last
    }

    fn test_source_frame_count(source_rate: u32, seconds: f32) -> usize {
        (source_rate as f32 * seconds).ceil() as usize
    }

    fn push_source_sine(
        feed: &mut FeedState,
        source_rate: u32,
        frames: usize,
        left_phase: &mut f32,
        right_phase: &mut f32,
    ) {
        let mut samples = Vec::with_capacity(frames * 2);
        let left_delta = TAU * 440.0 / source_rate as f32;
        let right_delta = TAU * 660.0 / source_rate as f32;
        for _ in 0..frames {
            samples.push(left_phase.sin() * 0.4);
            samples.push(right_phase.sin() * 0.3);
            *left_phase = (*left_phase + left_delta) % TAU;
            *right_phase = (*right_phase + right_delta) % TAU;
        }
        feed.push_samples(&samples, source_rate, 2);
    }

    fn zero_crossing_hz(frames: &[[f32; 2]], channel: usize) -> f32 {
        if frames.len() < 2 {
            return 0.0;
        }
        let mut crossings = 0usize;
        let mut previous = frames[0][channel];
        for frame in &frames[1..] {
            let current = frame[channel];
            if (previous < 0.0 && current >= 0.0) || (previous > 0.0 && current <= 0.0) {
                crossings += 1;
            }
            previous = current;
        }
        let duration = (frames.len() - 1) as f32 / RATE;
        crossings as f32 / (2.0 * duration)
    }

    fn measure_capture_combo(capture_rate: u32, engine_rate: u32) {
        let (producer, consumer) = RingBuffer::new(INPUT_RING_SAMPLES);
        let stats = Arc::new(InputStats::default());
        let mut feed = FeedState::new(producer, stats.clone());
        feed.set_engine_rate(engine_rate);
        let mut bus = InputBus::new(consumer, stats.clone());
        bus.set_sample_rate(engine_rate);
        assert_eq!(bus.sample_rate(), engine_rate);

        let block = engine_rate as usize / 100; // 10 ms
        let source_block = capture_rate as usize / 100; // 10 ms
        let blocks = 2_000usize; // 20 s
        let delta = std::f64::consts::TAU * 1_000.0 / f64::from(capture_rate);
        let mut source_phase = 0.0f64;
        let mut samples = Vec::with_capacity(source_block * 2);
        let mut previous = 0.0f32;
        let mut crossings = 0usize;
        let mut measured_frames = 0usize;
        let mut early_fill = 0.0f32;
        let mut peak = 0.0f32;
        for index in 0..blocks {
            samples.clear();
            for _ in 0..source_block {
                let value = (source_phase.sin() * 0.4) as f32;
                samples.push(value);
                samples.push(-value);
                source_phase += delta;
                if source_phase >= std::f64::consts::TAU {
                    source_phase -= std::f64::consts::TAU;
                }
            }
            feed.push_samples(&samples, capture_rate, 2);
            let out = render_block(&mut bus, block);
            if index == 500 {
                early_fill = stats.buffer_ms();
            }
            if index >= 100 {
                for frame in &out {
                    peak = peak.max(frame[0].abs());
                    if (previous < 0.0 && frame[0] >= 0.0) || (previous > 0.0 && frame[0] <= 0.0) {
                        crossings += 1;
                    }
                    previous = frame[0];
                    measured_frames += 1;
                }
            }
        }
        assert_eq!(
            stats.underruns(),
            0,
            "{capture_rate} -> {engine_rate}: underruns"
        );
        assert_eq!(
            stats.overruns(),
            0,
            "{capture_rate} -> {engine_rate}: overruns"
        );
        assert!(peak > 0.3, "{capture_rate} -> {engine_rate}: peak {peak}");
        let duration = measured_frames as f32 / engine_rate as f32;
        let measured_hz = crossings as f32 / (2.0 * duration);
        assert!(
            (measured_hz - 1_000.0).abs() < 1.0,
            "{capture_rate} -> {engine_rate}: tone {measured_hz} Hz"
        );
        let late_fill = stats.buffer_ms();
        assert!(
            (early_fill - 15.0).abs() < 4.0,
            "{capture_rate} -> {engine_rate}: early fill {early_fill} ms"
        );
        assert!(
            (late_fill - early_fill).abs() < 2.0,
            "{capture_rate} -> {engine_rate}: fill drifted {early_fill} -> {late_fill} ms"
        );
    }

    fn hpf_level_db(rate: u32, frequency: f32) -> f32 {
        let (mut producer, mut bus, stats) = test_bus(INPUT_RING_SAMPLES);
        bus.set_sample_rate(rate);
        bus.set_hpf_hz(100.0);
        let block = rate as usize / 100;
        let target = bus.target_frames;
        let delta = TAU * frequency / rate as f32;
        let mut phase = 0.0f32;
        let push = |producer: &mut Producer<f32>, frames: usize, phase: &mut f32| {
            for _ in 0..frames {
                let value = phase.sin() * 0.4;
                producer.push(value).unwrap();
                producer.push(value).unwrap();
                *phase += delta;
                if *phase >= TAU {
                    *phase -= TAU;
                }
            }
        };
        push(&mut producer, target, &mut phase);
        let mut samples = Vec::new();
        for index in 0..80 {
            push(&mut producer, block, &mut phase);
            let out = render_block(&mut bus, block);
            if index >= 20 {
                samples.extend(out.iter().map(|frame| frame[0]));
            }
        }
        assert_eq!(stats.underruns(), 0);
        let reference = 0.4 / 2.0f32.sqrt();
        20.0 * (rms(&samples) / reference).log10()
    }
}
