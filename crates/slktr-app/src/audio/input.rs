//! Per-deck live input capture: lock-free SPSC transport, same-device fan-out and stream health.
//!
//! Each deck owns an SPSC ring and an `InputBus`. Capture streams are opened only for decks whose
//! source is `LIVE`; when both decks point at the same endpoint, one stream fans the resampled
//! frames into both rings so WASAPI/CoreAudio never sees a duplicate capture open. A deck joins and
//! leaves a stream by itself, so changing one deck never interrupts the other.

use rtrb::{Consumer, Producer, RingBuffer};
use rune::{AudioInputConfig, AudioInputDevice, AudioInputState, AudioInputStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::biquad::Biquad;
use super::capture::{CaptureHost, CaptureState};
use super::track::ENGINE_RATE;
use std::f32::consts::FRAC_1_SQRT_2;

/// A physical or virtual input endpoint advertised by the host.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDeviceInfo {
    pub name: String,
    pub is_default: bool,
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

impl From<&AudioInputDevice> for InputDeviceInfo {
    fn from(device: &AudioInputDevice) -> Self {
        Self {
            name: device.name().to_owned(),
            is_default: device.is_default(),
        }
    }
}

pub const MAX_INPUT_BLOCK_FRAMES: usize = 4_096;
/// Maximum stale capture frames discarded in one render block after a source/session switch.
/// A full four-second ring is drained over bounded blocks while the deck stays silent, so no
/// render callback ever pays for draining the whole ring at once.
const INPUT_DRAIN_FRAMES_PER_BLOCK: usize = MAX_INPUT_BLOCK_FRAMES;
const INPUT_CHANNELS: usize = 2;
pub const INPUT_RING_SAMPLES: usize = ENGINE_RATE as usize * INPUT_CHANNELS * 4; // 4 seconds stereo
const _: () = assert!(INPUT_RING_SAMPLES.is_multiple_of(INPUT_CHANNELS));
const _: () = assert!(INPUT_RING_SAMPLES >= INPUT_CHANNELS);
/// Rolling peak-envelope history bins per live deck (~4.8 s at 25 ms per bin).
pub const INPUT_WAVEFORM_BINS: usize = 192;
/// 25 ms of engine-rate frames per waveform bin (1200 frames at 48 kHz).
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

const PREFILL_FRAMES: usize = (ENGINE_RATE as usize * 25) / 1000;
const FADE_FRAMES: usize = (ENGINE_RATE as usize * 4) / 1000;
const HPF_FADE_FRAMES: usize = FADE_FRAMES;
const MUTE_RAMP_FRAMES: usize = (ENGINE_RATE as usize * 5) / 1000;
/// Soft backlog ceiling: target + 55 ms (default 25 ms target -> ~80 ms total). Virtual-cable
/// bursts above this are trimmed straight back to the current target so live monitoring never
/// drifts toward 100 ms.
const TRIM_MARGIN_MS: usize = 55;
const HPF_Q: f32 = FRAC_1_SQRT_2;
const LONG_OUTAGE_FRAMES: usize = (ENGINE_RATE as usize * 250) / 1000;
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
fn target_frames_for_ms(ms: f32) -> usize {
    (ms * ENGINE_RATE as f32 / 1000.0).round().max(1.0) as usize
}

/// Soft backlog trim ceiling for a target: target + 55 ms.
#[inline]
fn trim_high_frames(target_frames: usize) -> usize {
    target_frames + (ENGINE_RATE as usize * TRIM_MARGIN_MS) / 1000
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

/// Converts normalized stereo frames (already divided by the two channels) at the engine rate
/// into milliseconds. Do not pass raw interleaved sample counts here: that would double stereo.
#[inline]
fn frames_to_ms(frames: usize) -> f32 {
    frames as f32 * 1000.0 / ENGINE_RATE as f32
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
            target_frames: PREFILL_FRAMES,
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
            width: 1.0,
            session_generation,
            drain_pending: false,
        }
    }

    #[cfg(test)]
    pub fn set_muted(&mut self, muted: bool) {
        self.stats.set_muted(muted);
    }

    /// Sets the jitter-buffer target in milliseconds, clamped to 15..=80 ms (default 25 ms).
    /// The prefill threshold and soft trim ceiling scale with the target; an existing stream
    /// glides to the new target through the fill servo or the click-free crossfade trim.
    pub fn set_buffer_target_ms(&mut self, ms: f32) {
        let ms = clamp_live_buffer_ms(ms);
        self.target_frames = target_frames_for_ms(ms);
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
            self.hpf_left = Biquad::highpass(ENGINE_RATE as f32, hz, HPF_Q);
            self.hpf_right = Biquad::highpass(ENGINE_RATE as f32, hz, HPF_Q);
            self.hpf_hz = hz;
            self.hpf_active = true;
            self.hpf_wet = 0.0;
        } else if (hz - self.hpf_hz).abs() > 0.01 {
            self.hpf_left.set_highpass(ENGINE_RATE as f32, hz, HPF_Q);
            self.hpf_right.set_highpass(ENGINE_RATE as f32, hz, HPF_Q);
            self.hpf_hz = hz;
        }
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
            self.hpf_left = Biquad::highpass(ENGINE_RATE as f32, hz, HPF_Q);
            self.hpf_right = Biquad::highpass(ENGINE_RATE as f32, hz, HPF_Q);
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

        if frame_count == 0 {
            let fill_ms = frames_to_ms(self.available_frames());
            self.stats.record_block(0.0, 0.0, fill_ms);
            return;
        }

        let trim_high = trim_high_frames(self.target_frames);
        if !self.primed {
            let available = self.available_frames();
            if available > trim_high {
                let excess = available.saturating_sub(self.target_frames);
                self.discard_frames(excess);
                self.drift = 0.0;
            }
            let available = self.available_frames();
            let long_outage = self.outage_frames >= LONG_OUTAGE_FRAMES;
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
                    remaining: FADE_FRAMES,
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
                        remaining: FADE_FRAMES,
                        from,
                    };
                }
            }
            let available = self.available_frames();
            self.update_servo(available);
        }

        let mut block_peak_left = 0.0f32;
        let mut block_peak_right = 0.0f32;
        // The ring has already been resampled to ENGINE_RATE by FeedState (capture_rate /
        // ENGINE_RATE, not inverted), so the base consumption ratio here is exactly 1.0 ring
        // frame per output frame. Positive servo drift raises the step above 1.0 to consume
        // more ring frames and drain an over-full buffer; negative drift slows consumption to
        // refill a low buffer.
        let step = 1.0 + self.drift;
        let target_mute = if self.muted { 0.0 } else { 1.0 };
        let mute_step = 1.0 / MUTE_RAMP_FRAMES as f32;
        // Waveform history accumulates pre-mute raw input peaks into 25 ms bins. The in-progress
        // bin lives in InputStats so teardown/clear_waveform can reset it atomically with the ring.
        let mut waveform_peak = bits_to_peak(self.stats.waveform_bin_peak.load(ORDER));
        let mut waveform_frames = self.stats.waveform_bin_frames.load(ORDER) as usize;
        if waveform_frames >= INPUT_WAVEFORM_BIN_FRAMES {
            waveform_frames = 0;
            waveform_peak = 0.0;
        }
        let hpf_fade_step = 1.0 / HPF_FADE_FRAMES as f32;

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
                                remaining: FADE_FRAMES,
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
            if waveform_frames >= INPUT_WAVEFORM_BIN_FRAMES {
                self.stats.push_waveform_bin(waveform_peak);
                waveform_peak = 0.0;
                waveform_frames = 0;
            }

            // 12 dB/oct Butterworth high-pass before fade/width/mute. OFF bypasses bit-exactly.
            let filtered = if self.hpf_active {
                let wet_left = sanitize_sample(self.hpf_left.process(raw[0]));
                let wet_right = sanitize_sample(self.hpf_right.process(raw[1]));
                if self.hpf_wet >= 1.0 {
                    [wet_left, wet_right]
                } else {
                    self.hpf_wet = (self.hpf_wet + hpf_fade_step).min(1.0);
                    let blend = self.hpf_wet;
                    [
                        raw[0] + (wet_left - raw[0]) * blend,
                        raw[1] + (wet_right - raw[1]) * blend,
                    ]
                }
            } else {
                raw
            };

            let shaped = match self.fade {
                FadeState::Steady => filtered,
                FadeState::Out { remaining, from } => {
                    let gain = remaining as f32 / FADE_FRAMES as f32;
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
                    let progress = (FADE_FRAMES - remaining) as f32 / FADE_FRAMES as f32;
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

        let fill_ms = frames_to_ms(self.available_frames());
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

struct FeedState {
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
}

#[inline]
fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

#[inline]
fn pack_stream_format(sample_rate: u32, channels: u16) -> u64 {
    ((u64::from(sample_rate)) << 16) | u64::from(channels)
}

#[inline]
fn unpack_stream_format(packed: u64) -> Option<(u32, u16)> {
    if packed == 0 {
        return None;
    }
    let sample_rate = (packed >> 16) as u32;
    let channels = (packed & 0xFFFF) as u16;
    if sample_rate == 0 || channels == 0 {
        return None;
    }
    Some((sample_rate, channels))
}

impl FeedState {
    fn new(producer: Producer<f32>, stats: Arc<InputStats>) -> Self {
        Self {
            producer,
            stats,
            phase: 0.0,
            last: [0.0, 0.0],
            primed: false,
            session_gen: 0,
            source_rate: 0,
            channels: 0,
        }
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

    fn push_samples(&mut self, samples: &[f32], source_rate: u32, channels: u16) {
        if source_rate == 0 || channels == 0 || samples.len() < usize::from(channels) {
            return;
        }
        self.configure_format(source_rate, channels);
        let channels = usize::from(channels.max(1));
        // Capture-to-output resampling ratio. step > 1.0 (e.g. 96 kHz -> 48 kHz) consumes more
        // source frames per output frame; step < 1.0 (44.1 kHz -> 48 kHz) emits more output
        // frames per source frame. The InputBus then sees a ring already at ENGINE_RATE.
        let step = source_rate as f32 / ENGINE_RATE as f32;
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

/// The session each capture slot listens to a stream under, or zero while it does not.
type Listeners = [AtomicU64; CAPTURE_SLOTS];

struct CaptureStream {
    stream: AudioInputStream,
    id: String,
    listeners: Arc<Listeners>,
}

impl CaptureStream {
    fn is_heard_by(&self, slot: usize) -> bool {
        self.listeners[slot].load(Ordering::Acquire) != 0
    }
}

/// The device a capture slot's settings resolve to right now.
struct ResolvedDevice {
    id: String,
    name: String,
    fallback: bool,
}

pub struct LiveInputController {
    host: CaptureHost,
    feeds: [Arc<Mutex<FeedState>>; CAPTURE_SLOTS],
    feed_formats: [Arc<AtomicU64>; CAPTURE_SLOTS],
    stats: [Arc<InputStats>; CAPTURE_SLOTS],
    devices: Vec<AudioInputDevice>,
    desired: [Option<String>; CAPTURE_SLOTS],
    live: [bool; CAPTURE_SLOTS],
    /// One per device in use.
    streams: Vec<CaptureStream>,
    /// The device id each slot was last connected to. Kept when that failed, so a broken device
    /// is not retried on every poll.
    connected: [Option<String>; CAPTURE_SLOTS],
    state: [CaptureState; CAPTURE_SLOTS],
}

impl LiveInputController {
    pub fn new(
        producers: [Producer<f32>; CAPTURE_SLOTS],
        stats: [Arc<InputStats>; CAPTURE_SLOTS],
        host: CaptureHost,
    ) -> Self {
        let [producer_a, producer_b, producer_mic] = producers;
        let feeds = [
            Arc::new(Mutex::new(FeedState::new(producer_a, stats[0].clone()))),
            Arc::new(Mutex::new(FeedState::new(producer_b, stats[1].clone()))),
            Arc::new(Mutex::new(FeedState::new(producer_mic, stats[2].clone()))),
        ];
        Self {
            devices: (host.list)(),
            host,
            feeds,
            feed_formats: std::array::from_fn(|_| Arc::new(AtomicU64::new(0))),
            stats,
            desired: std::array::from_fn(|_| None),
            live: [false; CAPTURE_SLOTS],
            streams: Vec::new(),
            connected: std::array::from_fn(|_| None),
            state: Default::default(),
        }
    }

    pub fn devices(&self) -> Vec<InputDeviceInfo> {
        self.devices.iter().map(InputDeviceInfo::from).collect()
    }

    pub fn refresh_devices(&mut self) {
        self.devices = (self.host.list)();
    }

    pub fn set_device(&mut self, deck: usize, name: Option<String>) {
        if let Some(desired) = self.desired.get_mut(deck) {
            *desired = name;
        }
    }

    pub fn device(&self, deck: usize) -> Option<&str> {
        self.desired.get(deck).and_then(Option::as_deref)
    }

    pub fn set_live(&mut self, deck: usize, live: bool) {
        if let Some(current) = self.live.get_mut(deck) {
            *current = live;
        }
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

    /// Configured capture format (sample rate, channel count) for a deck's open stream.
    pub fn stream_format(&self, deck: usize) -> Option<(u32, u16)> {
        self.feed_formats
            .get(deck)
            .and_then(|format| unpack_stream_format(format.load(Ordering::Acquire)))
    }

    /// Brings the streams in line with each slot's LIVE switch and device. Only slots whose
    /// device changed are touched; every other slot's stream and session carry on.
    pub fn sync(&mut self) {
        let wanted: [Option<ResolvedDevice>; CAPTURE_SLOTS] =
            std::array::from_fn(|slot| self.live[slot].then(|| self.resolve(slot)).flatten());
        let changed: [bool; CAPTURE_SLOTS] = std::array::from_fn(|slot| {
            self.connected[slot].as_deref() != wanted[slot].as_ref().map(|device| &*device.id)
        });

        // Leave and close first: a device may allow only one capture at a time.
        for (slot, changed) in changed.into_iter().enumerate() {
            if changed {
                self.disconnect(slot);
            }
        }
        self.close_unheard_streams();

        let mut failed: [Option<String>; CAPTURE_SLOTS] = std::array::from_fn(|_| None);
        for slot in 0..CAPTURE_SLOTS {
            if changed[slot]
                && let Some(device) = &wanted[slot]
            {
                self.connected[slot] = Some(device.id.clone());
                failed[slot] = self.connect(slot, &device.id).err();
            }
        }

        for (slot, device) in wanted.into_iter().enumerate() {
            let active_stream = self.streams.iter().find(|s| s.is_heard_by(slot));
            let next = match device {
                None if self.live[slot] => CaptureState::NoDevice,
                None => CaptureState::Off,
                Some(device) if active_stream.is_some() => {
                    let shared = active_stream.is_some_and(|stream| {
                        (0..CAPTURE_SLOTS)
                            .filter(|&other| stream.is_heard_by(other))
                            .count()
                            > 1
                    });
                    CaptureState::Open {
                        device: device.name,
                        shared,
                        fallback: device.fallback,
                    }
                }
                // Not listening: this attempt failed, or an earlier one did and stands.
                Some(_) => match failed[slot].take() {
                    Some(error) => CaptureState::Failed(error),
                    None => continue,
                },
            };
            self.state[slot] = next;
        }
    }

    /// Takes a slot off its stream. Its new session makes a callback already under way drop the
    /// slot's samples, and the render bus drain what is left in the ring.
    fn disconnect(&mut self, slot: usize) {
        for stream in &self.streams {
            stream.listeners[slot].store(0, Ordering::Release);
        }
        self.connected[slot] = None;
        self.feed_formats[slot].store(0, Ordering::Release);
        let session = self.stats[slot].begin_session();
        self.feeds[slot]
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .reset_for_session(session);
    }

    fn close_unheard_streams(&mut self) {
        self.streams.retain(|stream| {
            let heard = (0..CAPTURE_SLOTS).any(|slot| stream.is_heard_by(slot));
            if !heard {
                stream.stream.stop();
            }
            heard
        });
    }

    /// Puts a disconnected slot on the device's stream, opening it if no slot uses it yet.
    fn connect(&mut self, slot: usize, id: &str) -> Result<(), String> {
        let index = match self.streams.iter().position(|stream| stream.id == id) {
            Some(index) => index,
            None => {
                let listeners = Arc::new(Listeners::default());
                let config = AudioInputConfig::new(ENGINE_RATE, 2)
                    .device_id(id)
                    .buffer_duration(Duration::from_millis(80))
                    .on_samples(self.capture_callback(listeners.clone()));
                self.streams.push(CaptureStream {
                    stream: (self.host.open)(config)?,
                    id: id.to_owned(),
                    listeners,
                });
                self.streams.len() - 1
            }
        };
        let CaptureStream {
            stream, listeners, ..
        } = &self.streams[index];
        let format = pack_stream_format(stream.sample_rate(), stream.channels());
        self.feed_formats[slot].store(format, Ordering::Release);
        // Last: from here on the callback feeds the slot.
        listeners[slot].store(self.stats[slot].session_generation(), Ordering::Release);
        Ok(())
    }

    fn capture_callback(
        &self,
        listeners: Arc<Listeners>,
    ) -> impl Fn(&[f32]) + Send + Sync + 'static {
        let feeds = self.feeds.clone();
        let formats = self.feed_formats.clone();
        move |samples| {
            for slot in 0..CAPTURE_SLOTS {
                let session = listeners[slot].load(Ordering::Acquire);
                if session == 0 {
                    continue;
                }
                let Some((source_rate, channels)) =
                    unpack_stream_format(formats[slot].load(Ordering::Acquire))
                else {
                    continue;
                };
                let Ok(mut feed) = feeds[slot].try_lock() else {
                    continue;
                };
                // Checked under the lock: the slot may have left this stream meanwhile.
                if feed.session_gen == session {
                    feed.push_samples(samples, source_rate, channels);
                }
            }
        }
    }

    fn resolve(&self, slot: usize) -> Option<ResolvedDevice> {
        let requested = self.desired[slot].as_deref();
        let resolved = |device: &AudioInputDevice, fallback| ResolvedDevice {
            id: device.id.clone(),
            name: device.name.clone(),
            fallback,
        };
        if let Some(name) = requested
            && let Some(device) = self
                .devices
                .iter()
                .find(|device| device.name() == name || device.id() == name)
        {
            return Some(resolved(device, false));
        }
        self.devices
            .iter()
            .find(|device| device.is_default())
            .or_else(|| self.devices.first())
            .map(|device| resolved(device, requested.is_some()))
    }

    /// Reports streams that ended by themselves. Their slots leave LIVE; separate streams for
    /// other slots are untouched.
    pub fn poll(&mut self) -> [Option<CaptureState>; CAPTURE_SLOTS] {
        let mut ended: [Option<CaptureState>; CAPTURE_SLOTS] = std::array::from_fn(|_| None);
        for index in (0..self.streams.len()).rev() {
            let reason = match self.streams[index].stream.state() {
                _ if self.streams[index].stream.is_running() => continue,
                AudioInputState::DeviceLost(reason) => reason,
                _ => "the stream stopped".to_owned(),
            };
            let dead = self.streams.remove(index);
            dead.stream.stop();
            for slot in (0..CAPTURE_SLOTS).filter(|&slot| dead.is_heard_by(slot)) {
                self.live[slot] = false;
                self.disconnect(slot);
                self.state[slot] = CaptureState::Lost(reason.clone());
                ended[slot] = Some(self.state[slot].clone());
                if slot == CAPTURE_MIC {
                    eprintln!("slktr input: Mic {}", self.state[slot]);
                } else {
                    eprintln!("slktr input: Deck {} {}", slot + 1, self.state[slot]);
                }
            }
        }
        ended
    }

    /// Disables only the two deck LIVE slots (0 and 1), leaving the Mic slot untouched.
    #[allow(dead_code)]
    pub fn disable_decks(&mut self) {
        self.live[CAPTURE_DECK_A] = false;
        self.live[CAPTURE_DECK_B] = false;
        self.sync();
    }

    pub fn disable_all(&mut self) {
        self.live = [false; CAPTURE_SLOTS];
        self.sync();
    }
}

/// Creates the SPSC ring shared by one capture callback and one deck's render path.
pub fn input_ring() -> (Producer<f32>, Consumer<f32>) {
    RingBuffer::new(INPUT_RING_SAMPLES)
}

#[cfg(test)]
mod tests {
    use super::*;

    type Opened = Arc<Mutex<Vec<(String, rune::AudioInputFeeder)>>>;

    /// A controller over code-driven devices, plus one that refuses to open.
    fn test_controller() -> (LiveInputController, [Consumer<f32>; CAPTURE_SLOTS], Opened) {
        let opened = Opened::default();
        let log = opened.clone();
        let host = CaptureHost {
            list: Box::new(|| {
                [
                    ("one", true),
                    ("two", false),
                    ("mic", false),
                    ("broken", false),
                ]
                .map(|(id, default)| AudioInputDevice::new(id, id, default, 2, ENGINE_RATE))
                .to_vec()
            }),
            open: Box::new(move |config| {
                let (stream, feeder) =
                    AudioInputStream::open_synthetic(config).map_err(|e| e.to_string())?;
                let id = stream.device_id().unwrap_or_default();
                if id == "broken" {
                    return Err("access denied".into());
                }
                log.lock().unwrap().push((id, feeder));
                Ok(stream)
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
            shared,
            fallback,
        }
    }

    #[test]
    fn changing_one_deck_never_interrupts_the_others_stream() {
        let (mut input, rings, opened) = test_controller();
        let opens = || opened.lock().unwrap().len();
        let feed = |stream: usize| {
            let samples = [0.5_f32; 64];
            opened.lock().unwrap()[stream].1.push_samples(&samples);
        };
        input.set_live(1, true);
        input.sync();
        assert_eq!(input.state(1), &open_state("one", false, false));
        let session = input.stats[1].session_generation();
        feed(0);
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
            assert_eq!(input.state(0).device().is_some(), live);
            assert_eq!(input.state(1), &open_state("one", shared, false));
            assert_eq!(input.stats[1].session_generation(), session);
            let before = rings[0].slots();
            feed(0);
            assert!(rings[1].slots() > heard);
            heard = rings[1].slots();
            assert_eq!(
                rings[0].slots() > before,
                shared,
                "Deck A hears its own device only"
            );
        }
        assert_eq!(opens(), 2, "each device opened once");
        assert_eq!(input.streams.len(), 1, "the device nobody uses is closed");
    }

    #[test]
    fn capture_failures_are_typed_and_stay_on_their_own_deck() {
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

        // Losing Deck A's device leaves Deck B capturing.
        opened.lock().unwrap()[1].1.disconnect("unplugged");
        let lost = CaptureState::Lost("unplugged".into());
        assert_eq!(input.poll(), [Some(lost), None, None]);
        input.sync();
        assert_eq!(input.state(0), &CaptureState::Off);
        assert_eq!(input.state(1), &open_state("one", false, false));

        input.devices.clear();
        input.sync();
        assert_eq!(input.state(1), &CaptureState::NoDevice);
        assert!(input.state(1).is_failure());
    }

    #[test]
    fn mic_slot_is_isolated_from_deck_live_streams_and_shares_device_without_reopen() {
        let (mut input, rings, opened) = test_controller();
        let opens = || opened.lock().unwrap().len();
        let feed = |stream: usize| {
            let samples = [0.25_f32; 64];
            opened.lock().unwrap()[stream].1.push_samples(&samples);
        };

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
        opened.lock().unwrap()[2].1.disconnect("usb pulled");
        let lost = CaptureState::Lost("usb pulled".into());
        assert_eq!(input.poll(), [None, None, Some(lost)]);
        assert_eq!(input.stats[CAPTURE_DECK_A].session_generation(), session_a);
        assert_eq!(input.stats[CAPTURE_DECK_B].session_generation(), session_b);
        let before_a = rings[CAPTURE_DECK_A].slots();
        let before_b = rings[CAPTURE_DECK_B].slots();
        feed(0);
        feed(1);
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
        feed(0);
        assert!(rings[CAPTURE_MIC].slots() > before_mic);

        // disable_decks closes Deck A & B without interrupting Mic.
        let session_mic = input.stats[CAPTURE_MIC].session_generation();
        input.disable_decks();
        assert_eq!(input.state(CAPTURE_DECK_A), &CaptureState::Off);
        assert_eq!(input.state(CAPTURE_DECK_B), &CaptureState::Off);
        assert_eq!(input.state(CAPTURE_MIC), &open_state("one", false, false));
        assert_eq!(input.stats[CAPTURE_MIC].session_generation(), session_mic);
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
    fn feed_sanitizes_non_finite_samples() {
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

    #[test]
    fn feed_overrun_keeps_phase_non_negative_and_counts_once() {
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

    #[test]
    fn feed_extracts_channel_zero_and_one_from_eight_channel_streams() {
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

    #[test]
    fn feed_preserves_44k1_duration_amplitude_and_frequency() {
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

    #[test]
    fn jitter_buffer_absorbs_varying_10_to_40ms_callbacks() {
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
    fn clock_drift_is_absorbed_by_gentle_servo() {
        run_clock_drift(48_100); // ~0.21 % faster than 48 kHz
        run_clock_drift(47_900); // ~0.21 % slower than 48 kHz
    }

    #[test]
    fn underrun_counts_once_fades_cleanly_and_recovers() {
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

    #[test]
    fn long_outage_requires_full_prefill_before_resuming() {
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

    #[test]
    fn burst_backlog_is_trimmed_near_target_without_clicks() {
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

    #[test]
    fn servo_direction_and_buffer_ms_units_are_correct() {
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
        assert!(1.0 + high > 1.0, "high-fill step ratio consumes faster");
        assert!(1.0 + low < 1.0, "low-fill step ratio consumes slower");

        // buffer_ms takes normalized frames, not raw interleaved stereo samples.
        assert!((frames_to_ms(PREFILL_FRAMES) - 25.0).abs() < 1.0e-4);
        let raw_stereo_samples = PREFILL_FRAMES * INPUT_CHANNELS;
        assert!((frames_to_ms(raw_stereo_samples / INPUT_CHANNELS) - 25.0).abs() < 1.0e-4);
        // Soft trim ceiling stays in the ~80-90 ms live-mixing budget, not 175 ms.
        let trim_high = trim_high_frames(PREFILL_FRAMES);
        assert!(
            trim_high >= PREFILL_FRAMES + (ENGINE_RATE as usize * 50) / 1000,
            "trim ceiling must leave a small burst cushion above target"
        );
        assert!(
            trim_high <= (ENGINE_RATE as usize * 90) / 1000,
            "trim ceiling must stay <= 90 ms"
        );
    }

    #[test]
    fn mute_ramps_click_free_drains_ring_and_meters_raw_input() {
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

    #[test]
    fn disabled_tears_down_and_enabled_prefills_before_sound() {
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

    #[test]
    fn ring_reset_drains_stale_backlog_within_per_block_budget() {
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

    #[test]
    fn stats_meter_peaks_clip_buffer_and_reset() {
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
    fn waveform_history_wraps_chronologically_and_records_pre_mute_peaks() {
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

    #[test]
    fn waveform_clears_on_teardown_and_clear_but_survives_stats_reset() {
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

    #[test]
    fn live_conditioning_clamps_are_correct() {
        let (_producer, mut bus, _stats) = test_bus(64);
        assert_eq!(bus.target_frames, PREFILL_FRAMES);
        assert_eq!(target_frames_for_ms(25.0), 1200);
        assert_eq!(target_frames_for_ms(45.0), 2160);
        assert_eq!(target_frames_for_ms(15.0), 720);
        assert_eq!(target_frames_for_ms(80.0), 3840);
        // Soft trim ceiling = target + 55 ms of frames (2640 at 48 kHz).
        assert_eq!(trim_high_frames(target_frames_for_ms(25.0)), 3840); // 80 ms
        assert_eq!(trim_high_frames(target_frames_for_ms(45.0)), 4800); // 100 ms
        assert_eq!(trim_high_frames(target_frames_for_ms(15.0)), 3360); // 70 ms
        assert_eq!(trim_high_frames(target_frames_for_ms(80.0)), 6480); // 135 ms
        bus.set_buffer_target_ms(45.0);
        assert_eq!(bus.target_frames, 2160);
        assert_eq!(trim_high_frames(bus.target_frames), 4800);
        bus.set_buffer_target_ms(1.0);
        assert_eq!(bus.target_frames, 720);
        bus.set_buffer_target_ms(1000.0);
        assert_eq!(bus.target_frames, 3840);
        bus.set_buffer_target_ms(f32::NAN);
        assert_eq!(bus.target_frames, 1200);

        assert_eq!(clamp_live_hpf_hz(f32::NAN), 0.0);
        assert_eq!(clamp_live_hpf_hz(f32::INFINITY), 0.0);
        assert_eq!(clamp_live_hpf_hz(-10.0), 0.0);
        assert_eq!(clamp_live_hpf_hz(0.0), 0.0);
        assert_eq!(clamp_live_hpf_hz(19.99), 0.0);
        assert_eq!(clamp_live_hpf_hz(20.0), 20.0);
        assert_eq!(clamp_live_hpf_hz(95.5), 95.5);
        assert_eq!(clamp_live_hpf_hz(150.0), 150.0);
        assert_eq!(clamp_live_hpf_hz(400.0), 150.0);
        bus.set_hpf_hz(f32::NAN);
        assert_eq!(bus.hpf_hz, 0.0);
        assert!(!bus.hpf_active);
        bus.set_hpf_hz(30.0);
        assert_eq!(bus.hpf_hz, 30.0);
        assert!(bus.hpf_active);
        bus.set_hpf_hz(500.0);
        assert_eq!(bus.hpf_hz, 150.0);
        bus.set_hpf_hz(5.0);
        assert_eq!(bus.hpf_hz, 0.0);
        assert!(!bus.hpf_active);

        assert_eq!(clamp_live_width_pct(f32::NAN), 100.0);
        assert_eq!(clamp_live_width_pct(f32::NEG_INFINITY), 100.0);
        assert_eq!(clamp_live_width_pct(-5.0), 0.0);
        assert_eq!(clamp_live_width_pct(50.0), 50.0);
        assert_eq!(clamp_live_width_pct(150.0), 100.0);
        bus.set_width_pct(0.0);
        assert_eq!(bus.width, 0.0);
        bus.set_width_pct(50.0);
        assert_eq!(bus.width, 0.5);
        bus.set_width_pct(100.0);
        assert_eq!(bus.width, 1.0);
        bus.set_width_pct(f32::NAN);
        assert_eq!(bus.width, 1.0);
    }

    #[test]
    fn dynamic_buffer_target_glides_and_trims_without_clicks() {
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

    #[test]
    fn hpf_off_bypass_matches_unfiltered_reference_exactly() {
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

    #[test]
    fn hpf_attenuates_lows_and_keeps_highs_near_unity() {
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

    #[test]
    fn hpf_cutoff_changes_and_teardown_are_click_free() {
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

    #[test]
    fn width_mid_side_math_and_mute_gating() {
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
        let push_stereo_sine = |producer: &mut Producer<f32>, phase: &mut f32, frames: usize| {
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

    #[test]
    fn repeated_live_file_live_cycles_reset_cleanly_without_static() {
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

    #[test]
    fn startup_grace_waits_150ms_without_underrun_then_counts_real_outage() {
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

    #[test]
    fn muted_stall_keeps_ur_silent_and_unmuted_prefilled_outage_counts() {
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

    #[test]
    fn muted_or_prerender_overruns_do_not_trip_drops() {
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

    #[test]
    fn feed_reopen_adopts_new_format_and_resets_resampler_state() {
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
}
