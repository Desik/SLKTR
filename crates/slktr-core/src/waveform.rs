//! Fixed-grid 3-band peak/RMS waveform cache and display-rate playhead interpolation.
//!
//! Peak columns are anchored to track time (`column * stride_frames / sample_rate`), so zooming
//! and scrolling select fixed bins instead of recomputing buckets from the viewport origin. Units
//! are quantized to `u8` (`0..=255`) to keep long tracks compact in memory. Building the cache runs
//! off the audio thread from stereo PCM; [`VisualPlayhead`] is a pure UI-thread helper that reads
//! [`crate::audio::transport::DeckTransportSnapshot`] without touching the audio callback.

use crate::audio::biquad::LinkwitzRiley;
use crate::audio::transport::DeckTransportSnapshot;
use std::sync::Arc;

/// Frames aggregated into one fixed-grid peak column (~2.67 ms at 48 kHz).
///
/// Matches `ZOOM_PEAK_STRIDE_FRAMES` so the cache aligns with existing zoom-peak data.
pub const WAVEFORM_STRIDE_FRAMES: usize = 128;

/// Low-band crossover: below this frequency energy belongs to slot 1.
const LOW_CROSSOVER_HZ: f32 = 250.0;
/// High-band crossover: above this frequency energy belongs to slot 3.
const HIGH_CROSSOVER_HZ: f32 = 2_500.0;
/// Number of band slots in every [`WaveformPeakCol`].
const BAND_SLOTS: usize = 4;
/// Maximum drift before [`VisualPlayhead`] snaps instead of interpolating.
const MAX_PLAYHEAD_JUMP_SEC: f64 = 0.08;
/// Upper bound on `dt` so a stalled UI cannot extrapolate far ahead of the audio thread.
const MAX_PLAYHEAD_DT_SEC: f64 = 0.1;
/// Exponential drift-correction rate (per second) used by [`VisualPlayhead`].
const PLAYHEAD_DRIFT_RATE: f64 = 12.0;
/// Upper bound on one frame's drift-correction blend.
const PLAYHEAD_MAX_BLEND: f64 = 0.35;

/// One fixed-grid column of quantized peak and RMS values for all four band slots.
///
/// Slot order: `0` full-band mono, `1` low (< ~250 Hz), `2` mid (~250 Hz..~2.5 kHz),
/// `3` high (> ~2.5 kHz). Each value is quantized to `0..=255` for `0.0..=1.0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WaveformPeakCol {
    pub peaks: [u8; 4],
    pub rms: [u8; 4],
}

/// Deterministic, fixed-grid peak + RMS cache built once per track.
#[derive(Debug, Clone)]
pub struct WaveformCache {
    columns: Arc<[WaveformPeakCol]>,
    stride_frames: usize,
    sample_rate: u32,
    total_frames: u64,
}

/// Fixed-grid viewport slice returned by [`WaveformCache::sample_window`].
#[derive(Debug, Clone, Default)]
pub struct WaveformWindow {
    /// Fixed-grid columns covering the viewport plus one trailing column for sub-pixel overhang.
    pub columns: Vec<WaveformPeakCol>,
    /// Fractional column offset in `[0.0, 1.0)` for smooth sub-pixel translation.
    pub subpixel_offset: f32,
    /// Number of logical columns spanning the viewport width.
    pub visible_columns: usize,
}

#[derive(Debug, Clone, Copy, Default)]
struct ColumnAccumulator {
    peaks: [f32; BAND_SLOTS],
    sum_sq: [f64; BAND_SLOTS],
    count: u32,
}

impl ColumnAccumulator {
    #[inline]
    fn push(&mut self, values: [f32; BAND_SLOTS]) {
        for (slot, value) in values.into_iter().enumerate() {
            let value = if value.is_finite() { value } else { 0.0 };
            let magnitude = value.abs();
            if magnitude > self.peaks[slot] {
                self.peaks[slot] = magnitude;
            }
            self.sum_sq[slot] += f64::from(value) * f64::from(value);
        }
        self.count += 1;
    }

    fn finish(self) -> WaveformPeakCol {
        let count = f64::from(self.count.max(1));
        let mut peaks = [0u8; BAND_SLOTS];
        let mut rms = [0u8; BAND_SLOTS];
        for slot in 0..BAND_SLOTS {
            peaks[slot] = quantize_unit(f64::from(self.peaks[slot]));
            rms[slot] = quantize_unit((self.sum_sq[slot] / count).sqrt());
        }
        WaveformPeakCol { peaks, rms }
    }
}

#[inline]
fn sanitize_sample(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

#[inline]
fn quantize_unit(value: f64) -> u8 {
    if !value.is_finite() {
        return 0;
    }
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn sanitize_seconds(seconds: f64) -> f64 {
    if seconds.is_finite() {
        seconds.max(0.0)
    } else {
        0.0
    }
}

impl WaveformCache {
    /// Builds a fixed-grid cache from interleaved stereo `f32` frames.
    ///
    /// Runs a one-pass Linkwitz-Riley crossover (4th-order at ~250 Hz and ~2.5 kHz) to split each
    /// downmixed frame into low, mid and high bands, accumulating true peak and true RMS per
    /// [`WAVEFORM_STRIDE_FRAMES`] frame column. Never allocates after its single output buffer.
    pub fn from_stereo_pcm(samples: &[f32], sample_rate: u32) -> Self {
        let total_frames = (samples.len() / 2) as u64;
        let column_count = (total_frames as usize).div_ceil(WAVEFORM_STRIDE_FRAMES);
        let mut columns = Vec::with_capacity(column_count);

        let rate = sample_rate.max(1) as f32;
        let mut low = LinkwitzRiley::lowpass(rate, LOW_CROSSOVER_HZ);
        let mut high_from_full = LinkwitzRiley::highpass(rate, LOW_CROSSOVER_HZ);
        let mut mid = LinkwitzRiley::lowpass(rate, HIGH_CROSSOVER_HZ);
        let mut high = LinkwitzRiley::highpass(rate, HIGH_CROSSOVER_HZ);

        let mut acc = ColumnAccumulator::default();
        for frame in samples.as_chunks::<2>().0 {
            let left = sanitize_sample(frame[0]);
            let right = sanitize_sample(frame[1]);
            let mono = left * 0.5 + right * 0.5;

            let low_band = low.process(mono);
            let above_low = high_from_full.process(mono);
            let mid_band = mid.process(above_low);
            let high_band = high.process(above_low);

            acc.push([mono, low_band, mid_band, high_band]);
            if acc.count as usize == WAVEFORM_STRIDE_FRAMES {
                columns.push(acc.finish());
                acc = ColumnAccumulator::default();
            }
        }
        if acc.count > 0 {
            columns.push(acc.finish());
        }

        Self {
            columns: Arc::from(columns),
            stride_frames: WAVEFORM_STRIDE_FRAMES,
            sample_rate,
            total_frames,
        }
    }

    /// Builds a cache from existing mono zoom peaks (one peak per `stride_frames` frames).
    ///
    /// Every band slot receives the quantized mono peak (for both peaks and RMS) since a mono
    /// envelope carries no band separation.
    pub fn from_mono_peaks(peaks: &[f32], stride_frames: usize, sample_rate: u32) -> Self {
        let stride_frames = stride_frames.max(1);
        let columns: Vec<WaveformPeakCol> = peaks
            .iter()
            .map(|&peak| {
                let peak = if peak.is_finite() { peak.abs() } else { 0.0 };
                let q = quantize_unit(f64::from(peak));
                WaveformPeakCol {
                    peaks: [q; BAND_SLOTS],
                    rms: [q; BAND_SLOTS],
                }
            })
            .collect();
        let total_frames = (columns.len() as u64).saturating_mul(stride_frames as u64);
        Self {
            columns: Arc::from(columns),
            stride_frames,
            sample_rate,
            total_frames,
        }
    }

    /// Fixed-grid peak columns for the whole track.
    pub fn columns(&self) -> &[WaveformPeakCol] {
        &self.columns
    }

    /// Number of fixed-grid columns in the cache.
    pub fn len(&self) -> usize {
        self.columns.len()
    }

    /// True when the cache holds no columns.
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    /// Number of audio frames represented by one base column.
    pub fn stride_frames(&self) -> usize {
        self.stride_frames
    }

    /// Sample rate the columns were built at.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Duration of one base column in seconds.
    pub fn column_seconds(&self) -> f64 {
        self.stride_frames.max(1) as f64 / f64::from(self.sample_rate.max(1))
    }

    /// Total track duration represented by the cache in seconds.
    pub fn duration_seconds(&self) -> f64 {
        self.total_frames as f64 / f64::from(self.sample_rate.max(1))
    }

    /// Samples a viewport anchored to the fixed track-time grid.
    ///
    /// Writes `visible_columns + 1` columns into `out` (clearing it first so allocations are
    /// reused) and returns `(subpixel_offset, visible_columns)`. The integer grid index is fixed
    /// to track time, so moving `center_sec` changes only `subpixel_offset` between grid steps and
    /// overlapping columns keep identical values instead of boiling.
    pub fn sample_window(
        &self,
        center_sec: f64,
        span_sec: f64,
        target_columns: usize,
        out: &mut Vec<WaveformPeakCol>,
    ) -> (f32, usize) {
        out.clear();

        let target = target_columns.max(1);
        let col_sec = self.column_seconds();
        let center = if center_sec.is_finite() {
            center_sec
        } else {
            0.0
        };
        let span = if span_sec.is_finite() && span_sec > 0.0 {
            span_sec
        } else {
            col_sec * target as f64
        };

        let raw_step = (span / col_sec) / target as f64;
        let step = if raw_step.is_finite() {
            raw_step.round().max(1.0) as usize
        } else {
            1
        };
        let grid_sec = step as f64 * col_sec;

        let t0 = center - span * 0.5;
        let exact_grid_pos = t0 / grid_sec;
        let first_grid_idx = exact_grid_pos.floor() as i64;
        let subpixel_offset = (exact_grid_pos - first_grid_idx as f64).clamp(0.0, 0.999_999) as f32;
        let raw_visible = (span / grid_sec).ceil().max(1.0) as usize;
        let visible_columns = raw_visible.min(target.saturating_mul(2).saturating_add(2));

        out.reserve(visible_columns.saturating_add(1));
        for offset in 0..=visible_columns {
            let grid_idx = first_grid_idx.saturating_add(offset as i64);
            out.push(self.aggregate_grid_column(grid_idx, step));
        }
        (subpixel_offset, visible_columns)
    }

    fn aggregate_grid_column(&self, grid_idx: i64, step: usize) -> WaveformPeakCol {
        let Ok(index) = usize::try_from(grid_idx) else {
            return WaveformPeakCol::default();
        };
        let Some(start) = index.checked_mul(step) else {
            return WaveformPeakCol::default();
        };
        if start >= self.columns.len() {
            return WaveformPeakCol::default();
        }
        let end = start.saturating_add(step).min(self.columns.len());
        let slice = &self.columns[start..end];
        if slice.len() == 1 {
            return slice[0];
        }

        let mut peaks = [0u8; BAND_SLOTS];
        let mut rms_sq = [0.0f64; BAND_SLOTS];
        for col in slice {
            for slot in 0..BAND_SLOTS {
                peaks[slot] = peaks[slot].max(col.peaks[slot]);
                let rms = f64::from(col.rms[slot]);
                rms_sq[slot] += rms * rms;
            }
        }
        let count = slice.len() as f64;
        let mut rms = [0u8; BAND_SLOTS];
        for slot in 0..BAND_SLOTS {
            rms[slot] = (rms_sq[slot] / count).sqrt().round().clamp(0.0, 255.0) as u8;
        }
        WaveformPeakCol { peaks, rms }
    }
}

/// UI-thread playhead smoother that hides audio-callback step granularity.
///
/// Between transport snapshots it extrapolates at `playback_rate * direction`, gently pulls
/// toward the true snapshot position, and snaps immediately on seeks, loop wraps, pauses, play
/// toggles and direction reversals (DVS scratches).
#[derive(Debug, Clone, Copy)]
pub struct VisualPlayhead {
    visual_sec: f64,
    last_time_sec: Option<f64>,
    last_snapshot_samples: u64,
    last_direction: i8,
    last_playing: bool,
    initialized: bool,
}

impl VisualPlayhead {
    /// Creates a playhead parked at `initial_sec`; the next update snaps to the transport.
    pub fn new(initial_sec: f64) -> Self {
        Self {
            visual_sec: sanitize_seconds(initial_sec),
            last_time_sec: None,
            last_snapshot_samples: 0,
            last_direction: 0,
            last_playing: false,
            initialized: false,
        }
    }

    /// Immediately snaps to `seconds` and clears tracking state (track load or explicit seek).
    pub fn reset(&mut self, seconds: f64) {
        *self = Self::new(seconds);
    }

    /// Current smoothed position in seconds.
    pub fn position(&self) -> f64 {
        self.visual_sec
    }

    /// Advances the visual playhead at `now_sec` from the latest transport `snapshot`.
    ///
    /// `sample_rate` converts snapshot sample counts to seconds (zero is treated as one) and
    /// `duration_sec` clamps the result to the track bounds. Non-finite timestamps and backwards
    /// `dt` are ignored rather than producing NaN or rewinding the playhead.
    pub fn update(
        &mut self,
        now_sec: f64,
        snapshot: DeckTransportSnapshot,
        sample_rate: u32,
        duration_sec: f64,
    ) -> f64 {
        let max_sec = if duration_sec.is_finite() {
            duration_sec.max(0.0)
        } else {
            0.0
        };
        let rate = if snapshot.playback_rate.is_finite() {
            f64::from(snapshot.playback_rate)
        } else {
            1.0
        };
        let dir = snapshot.direction.clamp(-1, 1);
        let sr = f64::from(sample_rate.max(1));
        let snap_sec = snapshot.playhead_samples as f64 / sr;

        let dt = match self.last_time_sec {
            Some(previous) if now_sec.is_finite() && previous.is_finite() => {
                (now_sec - previous).clamp(0.0, MAX_PLAYHEAD_DT_SEC)
            }
            _ => 0.0,
        };

        let predicted = (self.visual_sec + dt * rate * f64::from(dir)).clamp(0.0, max_sec);
        let delta = snap_sec - predicted;
        let snapshot_against_direction = match dir {
            1 => self
                .last_snapshot_samples
                .saturating_sub(snapshot.playhead_samples),
            -1 => snapshot
                .playhead_samples
                .saturating_sub(self.last_snapshot_samples),
            _ => 0,
        };
        let unexpected_step = snapshot_against_direction as f64 / sr > MAX_PLAYHEAD_JUMP_SEC;
        let snap_now = !self.initialized
            || !snapshot.is_playing
            || dir == 0
            || !self.last_playing
            || dir != self.last_direction
            || delta.abs() > MAX_PLAYHEAD_JUMP_SEC
            || unexpected_step;

        if snap_now {
            self.visual_sec = sanitize_seconds(snap_sec).clamp(0.0, max_sec);
        } else {
            let alpha = (dt * PLAYHEAD_DRIFT_RATE).clamp(0.0, PLAYHEAD_MAX_BLEND);
            let corrected = predicted + delta * alpha;
            self.visual_sec = if corrected.is_finite() {
                corrected.clamp(0.0, max_sec)
            } else {
                sanitize_seconds(snap_sec).clamp(0.0, max_sec)
            };
        }

        if now_sec.is_finite() {
            self.last_time_sec = Some(now_sec);
        }
        self.last_snapshot_samples = snapshot.playhead_samples;
        self.last_direction = dir;
        self.last_playing = snapshot.is_playing;
        self.initialized = true;

        self.visual_sec
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo_sine(freq_hz: f32, amplitude: f32, seconds: f32, sample_rate: u32) -> Vec<f32> {
        let frames = (seconds * sample_rate as f32).round() as usize;
        let mut out = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let phase = std::f32::consts::TAU * freq_hz * frame as f32 / sample_rate as f32;
            let sample = amplitude * phase.sin();
            out.push(sample);
            out.push(sample);
        }
        out
    }

    fn transport(
        playhead_samples: u64,
        playback_rate: f32,
        direction: i8,
        is_playing: bool,
    ) -> DeckTransportSnapshot {
        DeckTransportSnapshot {
            playhead_samples,
            playback_rate,
            direction,
            is_playing,
        }
    }

    #[test]
    fn peak_columns_follow_bands_rate_and_stay_steady() {
        {
            // Three band peaks separate low mid high and rms never exceeds peak.
            let sample_rate = 48_000;
            let cases = [
                (60.0_f32, 1usize), // Low
                (1_000.0, 2),       // Mid
                (8_000.0, 3),       // High
            ];

            for (freq_hz, target_slot) in cases {
                let pcm = stereo_sine(freq_hz, 0.8, 1.0, sample_rate);
                let cache = WaveformCache::from_stereo_pcm(&pcm, sample_rate);

                assert_eq!(cache.stride_frames(), WAVEFORM_STRIDE_FRAMES);
                assert_eq!(cache.len(), 48_000usize.div_ceil(WAVEFORM_STRIDE_FRAMES));
                assert!(!cache.is_empty());
                assert!((cache.column_seconds() - 128.0 / 48_000.0).abs() < 1e-12);
                assert!((cache.duration_seconds() - 1.0).abs() < 1e-9);

                for col in cache.columns() {
                    for slot in 0..BAND_SLOTS {
                        assert!(
                            col.rms[slot] <= col.peaks[slot],
                            "{freq_hz} Hz column has RMS {} > peak {} in slot {slot}",
                            col.rms[slot],
                            col.peaks[slot]
                        );
                    }
                }

                // Skip the crossover filter's startup transient at the head and edge at the tail.
                let steady = &cache.columns()[16..350];
                let mut band_peak = [0u8; BAND_SLOTS];
                for col in steady {
                    for (peak, &col_peak) in band_peak.iter_mut().zip(&col.peaks) {
                        *peak = (*peak).max(col_peak);
                    }
                }

                assert!(
                    band_peak[0] > 150,
                    "{freq_hz} Hz full-band peak too low: {}",
                    band_peak[0]
                );
                assert!(
                    band_peak[target_slot] > 150,
                    "{freq_hz} Hz target slot {target_slot} peak too low: {}",
                    band_peak[target_slot]
                );
                for slot in 1..BAND_SLOTS {
                    if slot != target_slot {
                        assert!(
                            band_peak[target_slot] > band_peak[slot].saturating_mul(4),
                            "{freq_hz} Hz: target slot {target_slot} ({}) should dominate slot {slot} ({})",
                            band_peak[target_slot],
                            band_peak[slot]
                        );
                    }
                }
            }
        }
        {
            // Length and playhead use the given sample rate.
            for sample_rate in [44_100u32, 48_000] {
                let pcm = stereo_sine(440.0, 0.5, 1.0, sample_rate);
                let cache = WaveformCache::from_stereo_pcm(&pcm, sample_rate);
                assert_eq!(cache.sample_rate(), sample_rate);
                assert!(
                    (cache.duration_seconds() - 1.0).abs() < 1e-9,
                    "{}: {} s",
                    sample_rate,
                    cache.duration_seconds()
                );
                assert!(
                    (cache.column_seconds()
                        - WAVEFORM_STRIDE_FRAMES as f64 / f64::from(sample_rate))
                    .abs()
                        < 1e-12,
                    "{sample_rate}"
                );
                let mut playhead = VisualPlayhead::new(0.0);
                let samples = (1.5 * f64::from(sample_rate)) as u64;
                let position =
                    playhead.update(0.0, transport(samples, 1.0, 1, true), sample_rate, 10.0);
                assert!(
                    (position - 1.5).abs() < 1e-9,
                    "{sample_rate}: playhead {position}"
                );
            }
        }
        {
            // Fixed grid window columns do not boil between subpixel centers.
            let sample_rate = 48_000;
            let stride = WAVEFORM_STRIDE_FRAMES;
            // 4 seconds of synthetic mono envelopes with distinct fixed-grid values.
            let peaks: Vec<f32> = (0..1_500)
                .map(|index| ((index % 23) as f32 + 1.0) / 24.0)
                .collect();
            let cache = WaveformCache::from_mono_peaks(&peaks, stride, sample_rate);

            let span = 0.86;
            let target = 81usize;
            let centers = [2.0_f64, 2.001, 2.002, 2.005];

            let mut outputs: Vec<Vec<WaveformPeakCol>> = Vec::new();
            let mut offsets = Vec::new();
            let mut visible = 0usize;
            let mut out: Vec<WaveformPeakCol> = vec![WaveformPeakCol::default()];

            for &center in &centers {
                let (subpixel, columns) = cache.sample_window(center, span, target, &mut out);
                assert_eq!(columns, 81);
                assert_eq!(out.len(), columns + 1);
                assert!((0.0..1.0).contains(&subpixel));
                visible = columns;
                offsets.push(subpixel);
                outputs.push(out.clone());
            }

            for pair in offsets.windows(2) {
                assert!(
                    pair[0] < pair[1],
                    "subpixel offsets must advance monotonically: {offsets:?}"
                );
            }
            assert!(
                (offsets[0] - 0.1875).abs() < 1e-4,
                "unexpected first offset: {}",
                offsets[0]
            );
            for output in &outputs[1..] {
                assert_eq!(
                    output, &outputs[0],
                    "fixed-grid columns changed while moving within one grid step"
                );
            }

            // Moving forward by exactly one grid step must shift the same fixed bins by one column.
            let grid_sec = 4.0 * stride as f64 / f64::from(sample_rate);
            let mut shifted = Vec::new();
            let (shifted_subpixel, shifted_visible) =
                cache.sample_window(2.0 + grid_sec, span, target, &mut shifted);
            assert_eq!(shifted_visible, visible);
            assert!((shifted_subpixel - offsets[0]).abs() < 1e-4);
            assert_eq!(&shifted[..visible], &outputs[0][1..=visible]);
        }
    }

    #[test]
    fn visual_playhead_smooths_snaps_and_survives_bad_input() {
        {
            // Visual playhead extrapolates between identical snapshots.
            let sample_rate = 48_000;
            let duration = 240.0;
            let snapshot = transport(96_000, 1.0, 1, true); // 2.0 s

            for fps in [60.0_f64, 120.0] {
                let dt = 1.0 / fps;
                let mut playhead = VisualPlayhead::new(0.0);
                let mut now = 10.0;
                let first = playhead.update(now, snapshot, sample_rate, duration);
                assert!((first - 2.0).abs() < 1e-9, "initial update must snap");

                let mut previous = first;
                for frame in 1..=8 {
                    now += dt;
                    let position = playhead.update(now, snapshot, sample_rate, duration);
                    assert!(position.is_finite());
                    assert!(
                        position > previous,
                        "{fps} Hz frame {frame}: {position} did not advance beyond {previous}"
                    );
                    assert!(
                        position < 2.0 + frame as f64 * dt + 1e-9,
                        "{fps} Hz frame {frame}: playhead outran the audio clock"
                    );
                    assert!(
                        position < 2.0 + MAX_PLAYHEAD_JUMP_SEC,
                        "{fps} Hz frame {frame}: playhead drifted beyond snap threshold"
                    );
                    previous = position;
                }
                assert!(
                    previous > 2.03,
                    "{fps} Hz playhead should visibly advance between callbacks: {previous}"
                );
            }
        }
        {
            // Visual playhead converges gently to small drift.
            let sample_rate = 48_000;
            let duration = 240.0;
            let base_sec = 2.0;
            let base_samples = (base_sec * f64::from(sample_rate)) as u64;
            let dt = 1.0 / 60.0;
            let alpha = dt * PLAYHEAD_DRIFT_RATE;

            for lead_samples in [480_i64, -480] {
                // +/- 10 ms at 48 kHz.
                let lead_sec = lead_samples as f64 / f64::from(sample_rate);
                let mut playhead = VisualPlayhead::new(0.0);
                let mut now = 20.0;
                let initial = playhead.update(
                    now,
                    transport(base_samples, 1.0, 1, true),
                    sample_rate,
                    duration,
                );
                assert!((initial - base_sec).abs() < 1e-9);

                let mut previous_error = 0.0;
                for frame in 1..=30 {
                    now += dt;
                    let true_sec = base_sec + frame as f64 * dt;
                    let snap_samples =
                        (base_samples as i64 + (frame as i64 * 800) + lead_samples) as u64;
                    let position = playhead.update(
                        now,
                        transport(snap_samples, 1.0, 1, true),
                        sample_rate,
                        duration,
                    );
                    assert!(position.is_finite());
                    let error = position - true_sec;

                    if frame == 1 {
                        // A snap would jump the whole 10 ms; drift correction only moves 20% of it.
                        assert!(
                            error.abs() < lead_sec.abs() * (alpha + 0.05),
                            "10 ms drift must blend gently, got error {error} for lead {lead_sec}"
                        );
                    }
                    if lead_sec > 0.0 {
                        assert!(
                            error > previous_error,
                            "frame {frame}: lead error {error} did not grow toward {lead_sec}"
                        );
                        assert!(
                            error < lead_sec + 1e-9,
                            "frame {frame}: overshot lead: {error}"
                        );
                    } else {
                        assert!(
                            error < previous_error,
                            "frame {frame}: lag error {error} did not move toward {lead_sec}"
                        );
                        assert!(
                            error > lead_sec - 1e-9,
                            "frame {frame}: overshot lag: {error}"
                        );
                    }
                    previous_error = error;
                }
                assert!(
                    (previous_error - lead_sec).abs() < 5e-4,
                    "error should converge toward {lead_sec}, ended at {previous_error}"
                );
            }
        }
        {
            // Visual playhead snaps on seek wrap pause and direction change.
            let sample_rate = 48_000;
            let duration = 240.0;
            let mut playhead = VisualPlayhead::new(0.0);
            let mut now = 5.0;

            let start = transport(96_000, 1.0, 1, true); // 2.0 s
            assert!((playhead.update(now, start, sample_rate, duration) - 2.0).abs() < 1e-9);

            // Seek forward by 3 s.
            now += 1.0 / 60.0;
            let seek =
                playhead.update(now, transport(240_000, 1.0, 1, true), sample_rate, duration);
            assert!((seek - 5.0).abs() < 1e-9, "seek must snap, got {seek}");

            // Loop wrap / hot cue backwards to 0.5 s.
            now += 1.0 / 60.0;
            let wrap = playhead.update(now, transport(24_000, 1.0, 1, true), sample_rate, duration);
            assert!((wrap - 0.5).abs() < 1e-9, "wrap must snap, got {wrap}");

            // Pause: snap to the stopped position even though direction is still forward.
            now += 1.0 / 60.0;
            let paused_sec = 26_000.0 / 48_000.0;
            let paused = transport(26_000, 1.0, 1, false);
            let position = playhead.update(now, paused, sample_rate, duration);
            assert!(
                (position - paused_sec).abs() < 1e-9,
                "pause must snap, got {position}"
            );
            now += 1.0 / 60.0;
            let position = playhead.update(now, paused, sample_rate, duration);
            assert!((position - paused_sec).abs() < 1e-9);

            // Resume: play-state toggle snaps to the new snapshot even when within the drift window.
            now += 1.0 / 60.0;
            let resumed_sec = 26_400.0 / 48_000.0;
            let position =
                playhead.update(now, transport(26_400, 1.0, 1, true), sample_rate, duration);
            assert!(
                (position - resumed_sec).abs() < 1e-9,
                "play toggle must snap, got {position}"
            );

            // Direction reversal (DVS scratch backwards): snaps immediately despite tiny delta.
            now += 1.0 / 120.0;
            let reverse_sec = 26_300.0 / 48_000.0;
            let reverse = transport(26_300, 1.0, -1, true);
            let position = playhead.update(now, reverse, sample_rate, duration);
            assert!(
                (position - reverse_sec).abs() < 1e-9,
                "direction reversal must snap, got {position}"
            );

            // Reverse playback between identical snapshots extrapolates backwards smoothly.
            let mut previous = position;
            for _ in 0..4 {
                now += 1.0 / 120.0;
                let position = playhead.update(now, reverse, sample_rate, duration);
                assert!(
                    position < previous,
                    "reverse playback must move backwards: {position} >= {previous}"
                );
                assert!(position >= 0.0);
                previous = position;
            }

            // Zero direction while marked playing is also a discontinuity.
            now += 1.0 / 120.0;
            let parked_sec = 26_200.0 / 48_000.0;
            let position =
                playhead.update(now, transport(26_200, 1.0, 0, true), sample_rate, duration);
            assert!((position - parked_sec).abs() < 1e-9);
        }
        {
            // Visual playhead survives invalid inputs.
            let sample_rate = 48_000;
            let duration = 30.0;

            let mut playhead = VisualPlayhead::new(f64::NAN);
            assert_eq!(playhead.position(), 0.0);

            // Non-finite timestamp + zero sample rate + non-finite rate + huge playhead.
            let bad = transport(u64::MAX, f32::NAN, 1, true);
            let position = playhead.update(f64::NAN, bad, 0, duration);
            assert!(position.is_finite());
            assert!((0.0..=duration).contains(&position));
            assert!((position - duration).abs() < 1e-9);

            // Non-finite duration collapses to a finite zero position.
            let position =
                playhead.update(1.0, transport(48_000, 1.0, 1, true), sample_rate, f64::NAN);
            assert!(position.is_finite());
            assert_eq!(position, 0.0);

            // Negative dt must not rewind or produce NaN.
            let mut playhead = VisualPlayhead::new(0.0);
            let snapshot = transport(48_000, 1.0, 1, true); // 1.0 s
            let start = playhead.update(10.0, snapshot, sample_rate, duration);
            assert!((start - 1.0).abs() < 1e-9);
            let backwards = playhead.update(9.0, snapshot, sample_rate, duration);
            assert!(backwards.is_finite());
            assert!((backwards - start).abs() < 1e-9);

            // Non-finite playback rate and infinite timestamp stay finite and in range.
            let position = playhead.update(
                f64::INFINITY,
                transport(60_000, f32::INFINITY, 1, true),
                sample_rate,
                duration,
            );
            assert!(position.is_finite());
            assert!((0.0..=duration).contains(&position));

            // Huge playhead clamps to duration.
            let position = playhead.update(
                11.0,
                transport(u64::MAX, 2.0, 1, true),
                sample_rate,
                duration,
            );
            assert!(position.is_finite());
            assert!((position - duration).abs() < 1e-9);

            // Reset with non-finite seconds snaps to 0.0.
            playhead.reset(f64::NEG_INFINITY);
            assert_eq!(playhead.position(), 0.0);
            let position = playhead.update(12.0, transport(48_000, 1.0, 1, true), sample_rate, 2.0);
            assert!(position.is_finite());
            assert!((0.0..=2.0).contains(&position));
        }
    }
}
