//! Zero-latency hybrid master limiter and master bus DC blocker.
//!
//! The limiter has no delay line: a stereo-linked peak detector applies instant gain reduction
//! on the offending sample, releases smoothly (~150 ms), and feeds an analog-style soft-clip
//! safety stage with a hard ceiling guard. Normal playback below the soft-clip knee passes
//! through untouched at unity gain.

use std::f64::consts::TAU;

/// Release time constant of the limiter gain envelope.
const RELEASE_SECONDS: f32 = 0.15;
/// The soft-clip knee starts at this fraction of the ceiling (0.85 is ~1.4 dB below it).
const KNEE_RATIO: f32 = 0.85;
/// Largest input magnitude accepted (+36 dBFS); keeps extreme or hostile sums finite.
const MAX_INPUT: f32 = 64.0;

/// Master bus DC blocker cutoff.
const DC_CUTOFF_HZ: f64 = 10.0;

pub struct LookaheadLimiter {
    gain: f32,
    release_coeff: f32,
}

impl LookaheadLimiter {
    /// Creates a zero-latency limiter for the given sample rate.
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate_f = sample_rate.max(8_000) as f32;
        let release_coeff = 1.0 - (-1.0 / (RELEASE_SECONDS * sample_rate_f)).exp();
        Self {
            gain: 1.0,
            release_coeff,
        }
    }

    /// Clears gain envelope state.
    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    /// The limiter is zero-latency; kept so callers can align timing expectations.
    #[cfg(test)]
    pub fn lookahead_samples(&self) -> usize {
        0
    }

    /// Processes one stereo frame and returns `(left, right, linear_gain, limited_l, limited_r)`.
    ///
    /// Avoiding `log10` per sample lets the audio block compute gain reduction in dB once from
    /// the minimum gain across the block.
    #[inline]
    pub fn process_gain(
        &mut self,
        left: f32,
        right: f32,
        ceiling: f32,
    ) -> (f32, f32, f32, bool, bool) {
        let ceiling = if ceiling.is_finite() {
            ceiling.clamp(0.01, 1.0)
        } else {
            1.0
        };
        let left = sanitize(left);
        let right = sanitize(right);
        if !self.gain.is_finite() {
            self.gain = 1.0;
        }

        let peak_l = left.abs();
        let peak_r = right.abs();
        let peak = peak_l.max(peak_r);
        let desired = if peak > ceiling { ceiling / peak } else { 1.0 };

        if desired < self.gain {
            // Instant stereo-linked attack catches transients on sample 0 with no overshoot.
            self.gain = desired;
        } else {
            // Smooth exponential release toward unity. Snap the vanishing tail so subnormal
            // values never linger on the audio thread.
            self.gain += self.release_coeff * (desired - self.gain);
            if desired - self.gain < 1.0e-6 {
                self.gain = desired;
            }
        }

        let knee = ceiling * KNEE_RATIO;
        let scaled_l = left * self.gain;
        let scaled_r = right * self.gain;
        let (out_l, soft_l, hard_l) = soft_clip(scaled_l, knee, ceiling);
        let (out_r, soft_r, hard_r) = soft_clip(scaled_r, knee, ceiling);

        // Report channels that were actively reduced, soft-clipped or clamped by the limiter
        // or safety stage, not merely raw pre-limiter peaks above the ceiling.
        let limited_l = soft_l || hard_l || peak_l > knee;
        let limited_r = soft_r || hard_r || peak_r > knee;
        (out_l, out_r, self.gain, limited_l, limited_r)
    }

    /// Processes one stereo frame and returns `(left, right, gain_reduction_db, clipped)`.
    ///
    /// `ceiling` is a linear amplitude. The output is clamped to the ceiling even after the gain
    /// and soft-clip stages, so the guarantee is absolute apart from floating-point rounding.
    #[inline]
    #[cfg(test)]
    pub fn process(&mut self, left: f32, right: f32, ceiling: f32) -> (f32, f32, f32, bool) {
        let (reduced_l, reduced_r, gain, clipped_l, clipped_r) =
            self.process_gain(left, right, ceiling);
        let reduction_db = if gain < 1.0 {
            -20.0 * gain.max(1.0e-6).log10()
        } else {
            0.0
        };
        (reduced_l, reduced_r, reduction_db, clipped_l || clipped_r)
    }
}

#[inline]
fn sanitize(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-MAX_INPUT, MAX_INPUT)
    } else {
        0.0
    }
}

/// Analog-style soft-clip safety stage: identity up to `knee`, smooth `tanh` saturation toward
/// `ceiling`, then a hard clamp guard. Returns `(output, soft_clipped, hard_clamped)`.
#[inline]
fn soft_clip(x: f32, knee: f32, ceiling: f32) -> (f32, bool, bool) {
    let magnitude = x.abs();
    if magnitude <= knee {
        return (x, false, false);
    }
    let span = ceiling - knee;
    let normalized = (magnitude - knee) / span;
    let shaped = knee + span * normalized.tanh();
    let clamped = shaped.clamp(-ceiling, ceiling);
    let signed = if x < 0.0 { -clamped } else { clamped };
    (signed, true, magnitude > ceiling)
}

/// Replaces non-finite and subnormal-range samples with silence and bounds corrupt spikes.
#[inline]
fn sanitize_dc(sample: f32) -> f64 {
    if sample.is_finite() {
        flush_dc(f64::from(sample)).clamp(-MAX_DC_INPUT, MAX_DC_INPUT)
    } else {
        0.0
    }
}

/// Flushes vanishing filter state to zero to prevent x86 denormal stalls during silence.
#[inline]
fn flush_dc(value: f64) -> f64 {
    if value.abs() < 1.0e-20 { 0.0 } else { value }
}

/// Largest sample magnitude the master DC blocker accepts (+36 dBFS).
const MAX_DC_INPUT: f64 = 64.0;

/// Stereo first-order 10 Hz high-pass that removes master bus DC offset.
///
/// Both channels share one response, so the stereo image is unchanged. Internal state is `f64`
/// for a clean low-frequency response at any sample rate, with zero heap allocations.
#[derive(Clone, Copy, Debug)]
pub struct MasterDcBlocker {
    coeff: f64,
    gain: f64,
    offset: [f64; 2],
}

impl MasterDcBlocker {
    pub fn new(sample_rate: f32) -> Self {
        let rate = if sample_rate.is_finite() {
            f64::from(sample_rate.max(8_000.0))
        } else {
            48_000.0
        };
        let coeff = 1.0 - (-TAU * DC_CUTOFF_HZ / rate).exp();
        Self {
            coeff,
            // Unity gain at Nyquist keeps the whole passband flat.
            gain: 1.0 - coeff * 0.5,
            offset: [0.0; 2],
        }
    }

    pub fn reset(&mut self) {
        self.offset = [0.0; 2];
    }

    #[inline]
    pub fn process(&mut self, left: f32, right: f32) -> (f32, f32) {
        let [left_offset, right_offset] = &mut self.offset;
        (
            Self::channel(self.coeff, self.gain, left_offset, left),
            Self::channel(self.coeff, self.gain, right_offset, right),
        )
    }

    #[inline]
    fn channel(coeff: f64, gain: f64, offset: &mut f64, input: f32) -> f32 {
        let high = sanitize_dc(input) - *offset;
        *offset = flush_dc(*offset + coeff * high);
        flush_dc(high * gain) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DBFS_1: f32 = 0.891_250_9; // 10^( -1 / 20 )

    #[test]
    fn limiter_is_zero_latency_and_releases_across_rates() {
        for rate in [44_100u32, 48_000, 96_000] {
            let mut limiter = LookaheadLimiter::new(rate);
            assert_eq!(
                limiter.lookahead_samples(),
                0,
                "limiter must be zero-latency at {rate} Hz"
            );
            // A unit impulse at frame 0 appears on frame 0, not after a delay line.
            let (left, right, gain, limited_l, limited_r) = limiter.process_gain(0.5, -0.5, DBFS_1);
            assert_eq!(
                (left, right, gain, limited_l, limited_r),
                (0.5, -0.5, 1.0, false, false)
            );
            assert_eq!(limiter.process_gain(0.0, 0.0, DBFS_1).0, 0.0);

            // A hot impulse is caught on sample 0 as well.
            limiter.reset();
            let (hot_l, hot_r, hot_gain, ..) = limiter.process_gain(1.5, -1.5, DBFS_1);
            assert!(hot_l.abs() > 0.0 && hot_r.abs() > 0.0);
            assert!(hot_l.abs() <= DBFS_1 + 1.0e-6 && hot_r.abs() <= DBFS_1 + 1.0e-6);
            assert!(hot_gain < 1.0);
        }

        // Release time constant (~150 ms) is consistent across sample rates.
        let mut release_ms = [0.0f64; 3];
        for (slot, rate) in [44_100u32, 48_000, 96_000].into_iter().enumerate() {
            let mut limiter = LookaheadLimiter::new(rate);
            let ceiling = 0.1f32;
            for _ in 0..32 {
                let _ = limiter.process_gain(1.0, 1.0, ceiling);
            }
            // Time for the remaining deviation from unity to shrink by 1/e.
            let target = 1.0 - (1.0 - 0.1) * (-1.0f32).exp();
            let mut recovered = None;
            for frame in 0..rate as usize * 2 {
                let (_, _, gain, _, _) = limiter.process_gain(0.0, 0.0, ceiling);
                if gain >= target {
                    recovered = Some(frame + 1);
                    break;
                }
            }
            let frames = recovered.expect("limiter never released");
            release_ms[slot] = frames as f64 * 1_000.0 / f64::from(rate);
        }
        for &ms in &release_ms {
            assert!(
                (120.0..=180.0).contains(&ms),
                "release {ms:.2} ms outside the 120-180 ms window: {release_ms:?}"
            );
        }
        let min = release_ms.iter().cloned().fold(f64::MAX, f64::min);
        let max = release_ms.iter().cloned().fold(f64::MIN, f64::max);
        assert!(
            (max - min) / min < 0.01,
            "release time varied across rates: {release_ms:?}"
        );

        // Gain reduction report matches the linear gain.
        let mut limiter = LookaheadLimiter::new(48_000);
        let (_, _, gr, clipped) = limiter.process(1.0, 1.0, 0.5);
        assert!((gr - 6.0206).abs() < 0.01, "gain reduction {gr} dB");
        assert!(clipped);
        limiter.reset();
        let (l, r, gain, limited_l, limited_r) = limiter.process_gain(0.2, 0.2, 0.9);
        assert_eq!(
            (l, r, gain, limited_l, limited_r),
            (0.2, 0.2, 1.0, false, false)
        );
    }

    #[test]
    fn limiter_holds_ceiling_under_extreme_stress_and_survives_hostile_input() {
        let ceiling = DBFS_1;
        for db_over in [24.0f32, 30.0] {
            let level = 10.0f32.powf(db_over / 20.0);
            let mut limiter = LookaheadLimiter::new(48_000);
            let mut peak = 0.0f32;
            let mut reduction = 0.0f32;
            for frame in 0..48_000 {
                let sample = (std::f32::consts::TAU * 80.0 * frame as f32 / 48_000.0).sin() * level;
                let (left, right, gr, _) = limiter.process(sample, sample, ceiling);
                peak = peak.max(left.abs().max(right.abs()));
                reduction = reduction.max(gr);
            }
            assert!(peak <= ceiling + 1.0e-6, "+{db_over} dB peak {peak}");
            assert!(
                peak > 0.5 * ceiling,
                "+{db_over} dB output collapsed: {peak}"
            );
            assert!(reduction > 0.0);
        }

        // Hostile input stays finite and never poisons filter state.
        let ceiling = 0.95f32;
        let mut limiter = LookaheadLimiter::new(48_000);
        for bad in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            f32::from_bits(1),
        ] {
            let (left, right, gain, ..) = limiter.process_gain(bad, -bad, ceiling);
            assert!(left.is_finite() && right.is_finite());
            assert!(left.abs() <= ceiling && right.abs() <= ceiling);
            assert!(gain.is_finite() && (0.0..=1.0).contains(&gain));
        }
        limiter.reset();
        let (left, right, gain, limited_l, limited_r) =
            limiter.process_gain(f32::NAN, 0.25, ceiling);
        assert_eq!(
            (left, right, gain, limited_l, limited_r),
            (0.0, 0.25, 1.0, false, false)
        );
        assert_eq!(limiter.process_gain(0.0, 0.0, f32::NAN).1, 0.0);
    }

    #[test]
    fn limiter_is_transparent_below_the_soft_clip_knee() {
        let ceiling = DBFS_1;
        let rate = 48_000.0f32;
        let frames = 4_800usize; // 100 exact 1 kHz cycles at 48 kHz.
        for peak_db in [-6.0f32, -3.0] {
            let amplitude = 10.0f32.powf(peak_db / 20.0);
            let mut limiter = LookaheadLimiter::new(48_000);
            let mut input = Vec::with_capacity(frames);
            let mut output = Vec::with_capacity(frames);
            for frame in 0..frames {
                let sample =
                    (std::f32::consts::TAU * 1_000.0 * frame as f32 / rate).sin() * amplitude;
                let (left, right, gain, limited_l, limited_r) =
                    limiter.process_gain(sample, sample, ceiling);
                assert_eq!(gain, 1.0, "{peak_db} dBFS: limiter engaged below knee");
                assert!(
                    !limited_l && !limited_r,
                    "{peak_db} dBFS: false limited flag"
                );
                assert_eq!(left, sample);
                assert_eq!(right, sample);
                input.push(sample);
                output.push(left);
            }
            let input_rms = (input
                .iter()
                .map(|&x| f64::from(x) * f64::from(x))
                .sum::<f64>()
                / frames as f64)
                .sqrt();
            let output_rms = (output
                .iter()
                .map(|&x| f64::from(x) * f64::from(x))
                .sum::<f64>()
                / frames as f64)
                .sqrt();
            let gain_db = 20.0 * (output_rms / input_rms).log10();
            assert!(
                gain_db.abs() < 0.01,
                "{peak_db} dBFS: gain error {gain_db} dB"
            );
            let fundamental = dft_magnitude(&output, 1_000.0, f64::from(rate));
            let harmonics: f64 = (2..=5)
                .map(|h| dft_magnitude(&output, 1_000.0 * h as f64, f64::from(rate)).powi(2))
                .sum::<f64>()
                .sqrt();
            let thd = harmonics / fundamental.max(1.0e-12);
            assert!(thd < 1.0e-3, "{peak_db} dBFS: THD {thd}");
        }
    }

    #[test]
    fn limiter_reports_gain_and_per_channel_limiting() {
        let ceiling = 0.95f32;
        // Left excursion drives linked gain reduction; quiet right channel is not flagged.
        let mut limiter = LookaheadLimiter::new(48_000);
        let (out_l, out_r, gain, limited_l, limited_r) = limiter.process_gain(1.5, 0.2, ceiling);
        assert!((gain - ceiling / 1.5).abs() < 1.0e-4, "gain {gain}");
        assert!(out_l.abs() <= ceiling && out_r.abs() <= ceiling);
        assert!((out_r - 0.2 * gain).abs() < 1.0e-5);
        assert!(limited_l);
        assert!(!limited_r);

        // Right excursion mirrored.
        limiter.reset();
        let (_, _, _, limited_l, limited_r) = limiter.process_gain(0.2, -1.5, ceiling);
        assert!(!limited_l);
        assert!(limited_r);

        // Between knee (0.8075) and ceiling: safety stage engages with unity envelope gain.
        limiter.reset();
        let (out_l, out_r, gain, limited_l, limited_r) = limiter.process_gain(0.9, 0.2, ceiling);
        assert_eq!(gain, 1.0);
        assert!(out_l > 0.8075 && out_l < 0.9 && out_l <= ceiling);
        assert_eq!(out_r, 0.2);
        assert!(limited_l);
        assert!(!limited_r);
    }

    #[test]
    fn master_dc_blocker_strips_dc_passes_audio_and_survives_non_finite() {
        // Constant +0.25 DC offset decays below 0.001 within 0.5 s at every rate.
        for rate in [44_100.0f32, 48_000.0, 96_000.0] {
            let frames = (rate * 0.5).round() as usize;
            let mut blocker = MasterDcBlocker::new(rate);
            let mut last = (0.0f32, 0.0f32);
            for _ in 0..frames {
                last = blocker.process(0.25, -0.25);
            }
            assert!(
                last.0.abs() < 0.001 && last.1.abs() < 0.001,
                "{rate}: DC residual {last:?}"
            );
        }

        // One kHz sine passes flat (<0.01 dB) while DC is removed.
        for rate in [44_100.0f32, 48_000.0, 96_000.0] {
            let mut blocker = MasterDcBlocker::new(rate);
            let one_sec = rate.round() as usize;
            let (mut mean, mut energy) = ([0.0f64; 2], [0.0f64; 2]);
            for n in 0..one_sec * 2 {
                let (sin, cos) = (TAU * 1_000.0 * n as f64 / f64::from(rate)).sin_cos();
                let (l, r) = blocker.process((0.5 * sin + 0.3) as f32, (0.5 * cos - 0.2) as f32);
                if n >= one_sec {
                    for (i, y) in [f64::from(l), f64::from(r)].into_iter().enumerate() {
                        mean[i] += y / f64::from(rate);
                        energy[i] += y * y / f64::from(rate);
                    }
                }
            }
            for i in 0..2 {
                assert!(
                    mean[i].abs() < 1.0e-4,
                    "{rate} ch{i}: residual DC {}",
                    mean[i]
                );
                let gain_db = 10.0 * (energy[i] / 0.125).log10();
                assert!(gain_db.abs() < 0.01, "{rate} ch{i}: sine gain {gain_db} dB");
            }
        }

        // Hostile input stays finite, reset clears state, silence settles to zero.
        let mut blocker = MasterDcBlocker::new(48_000.0);
        for bad in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            f32::from_bits(1),
        ] {
            let (l, r) = blocker.process(bad, -bad);
            assert!(l.is_finite() && r.is_finite());
        }
        blocker.reset();
        for _ in 0..48_000 {
            let _ = blocker.process(0.0, 0.0);
        }
        assert_eq!(blocker.offset, [0.0; 2]);
        assert_eq!(blocker.process(1.0e-30, f32::NAN), (0.0, 0.0));
    }

    fn dft_magnitude(samples: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (n, &sample) in samples.iter().enumerate() {
            let phase = std::f64::consts::TAU * freq_hz * n as f64 / sample_rate;
            let (sin, cos) = phase.sin_cos();
            re += f64::from(sample) * cos;
            im += f64::from(sample) * sin;
        }
        (re * re + im * im).sqrt()
    }
}
