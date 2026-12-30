//! Minimal cookbook biquads and Linkwitz-Riley crossover sections.
//!
//! The engine keeps its DSP free of allocations so the render callback can run on the audio
//! thread without touching the heap.

#![allow(dead_code)]

use std::f32::consts::{FRAC_1_SQRT_2, TAU};

/// A direct-form II transposed biquad.
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Default for Biquad {
    fn default() -> Self {
        Self::identity()
    }
}

impl Biquad {
    pub const fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn from_coeffs(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Second-order low-pass with cutoff `freq` and quality `q`.
    pub fn lowpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let freq = freq.clamp(10.0, sample_rate * 0.49);
        let q = q.max(0.05);
        let omega = TAU * freq / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let alpha = sin / (2.0 * q);
        Self::from_coeffs(
            (1.0 - cos) * 0.5,
            1.0 - cos,
            (1.0 - cos) * 0.5,
            1.0 + alpha,
            -2.0 * cos,
            1.0 - alpha,
        )
    }

    /// Second-order high-pass with cutoff `freq` and quality `q`.
    pub fn highpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let freq = freq.clamp(10.0, sample_rate * 0.49);
        let q = q.max(0.05);
        let omega = TAU * freq / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let alpha = sin / (2.0 * q);
        Self::from_coeffs(
            (1.0 + cos) * 0.5,
            -(1.0 + cos),
            (1.0 + cos) * 0.5,
            1.0 + alpha,
            -2.0 * cos,
            1.0 - alpha,
        )
    }

    /// Second-order peaking EQ, used by the graphic/parametric EQ later.
    pub fn peak(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let freq = freq.clamp(10.0, sample_rate * 0.49);
        let q = q.max(0.05);
        let omega = TAU * freq / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let alpha = sin / (2.0 * q);
        let a = 10f32.powf(gain_db / 40.0);
        Self::from_coeffs(
            1.0 + alpha * a,
            -2.0 * cos,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos,
            1.0 - alpha / a,
        )
    }

    /// Second-order low-shelf EQ with slope `S = 1.0`.
    pub fn low_shelf(sample_rate: f32, freq: f32, gain_db: f32) -> Self {
        let freq = freq.clamp(10.0, sample_rate * 0.49);
        let a = 10f32.powf(gain_db / 40.0);
        let omega = TAU * freq / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let two_sqrt_a_alpha = sin * (2.0 * a).sqrt();
        Self::from_coeffs(
            a * ((a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha,
        )
    }

    /// Second-order high-shelf EQ with slope `S = 1.0`.
    pub fn high_shelf(sample_rate: f32, freq: f32, gain_db: f32) -> Self {
        let freq = freq.clamp(10.0, sample_rate * 0.49);
        let a = 10f32.powf(gain_db / 40.0);
        let omega = TAU * freq / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let two_sqrt_a_alpha = sin * (2.0 * a).sqrt();
        Self::from_coeffs(
            a * ((a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
            a * ((a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha),
            (a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha,
            2.0 * ((a - 1.0) - (a + 1.0) * cos),
            (a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha,
        )
    }

    /// Second-order band-pass with cutoff `freq` and quality `q`.
    pub fn bandpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let freq = freq.clamp(10.0, sample_rate * 0.49);
        let q = q.max(0.05);
        let omega = TAU * freq / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let alpha = sin / (2.0 * q);
        Self::from_coeffs(alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos, 1.0 - alpha)
    }

    /// Second-order allpass with cutoff `freq` and quality `q`.
    pub fn allpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let freq = freq.clamp(10.0, sample_rate * 0.49);
        let q = q.max(0.05);
        let omega = TAU * freq / sample_rate;
        let (sin, cos) = omega.sin_cos();
        let alpha = sin / (2.0 * q);
        Self::from_coeffs(
            1.0 - alpha,
            -2.0 * cos,
            1.0 + alpha,
            1.0 + alpha,
            -2.0 * cos,
            1.0 - alpha,
        )
    }

    /// Replaces this filter's coefficients while preserving its state.
    fn replace_preserving_state(&mut self, next: Self) {
        let z1 = self.z1;
        let z2 = self.z2;
        *self = next;
        self.z1 = z1;
        self.z2 = z2;
    }

    pub fn set_lowpass(&mut self, sample_rate: f32, freq: f32, q: f32) {
        self.replace_preserving_state(Self::lowpass(sample_rate, freq, q));
    }

    pub fn set_highpass(&mut self, sample_rate: f32, freq: f32, q: f32) {
        self.replace_preserving_state(Self::highpass(sample_rate, freq, q));
    }

    pub fn set_allpass(&mut self, sample_rate: f32, freq: f32, q: f32) {
        self.replace_preserving_state(Self::allpass(sample_rate, freq, q));
    }

    pub fn set_bandpass(&mut self, sample_rate: f32, freq: f32, q: f32) {
        self.replace_preserving_state(Self::bandpass(sample_rate, freq, q));
    }

    pub fn set_low_shelf(&mut self, sample_rate: f32, freq: f32, gain_db: f32) {
        self.replace_preserving_state(Self::low_shelf(sample_rate, freq, gain_db));
    }

    pub fn set_high_shelf(&mut self, sample_rate: f32, freq: f32, gain_db: f32) {
        self.replace_preserving_state(Self::high_shelf(sample_rate, freq, gain_db));
    }

    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        let out = self.b0 * input + self.z1;
        let z1 = self.b1 * input - self.a1 * out + self.z2;
        let z2 = self.b2 * input - self.a2 * out;
        // Flush subnormals to zero to prevent x86 denormal stalls during silence.
        self.z1 = if z1.abs() < 1.0e-20 { 0.0 } else { z1 };
        self.z2 = if z2.abs() < 1.0e-20 { 0.0 } else { z2 };
        out
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Fourth-order Linkwitz-Riley section: two cascaded Butterworth biquads.
#[derive(Clone, Copy, Debug)]
pub struct LinkwitzRiley {
    first: Biquad,
    second: Biquad,
}

impl LinkwitzRiley {
    pub fn lowpass(sample_rate: f32, freq: f32) -> Self {
        Self {
            first: Biquad::lowpass(sample_rate, freq, FRAC_1_SQRT_2),
            second: Biquad::lowpass(sample_rate, freq, FRAC_1_SQRT_2),
        }
    }

    pub fn highpass(sample_rate: f32, freq: f32) -> Self {
        Self {
            first: Biquad::highpass(sample_rate, freq, FRAC_1_SQRT_2),
            second: Biquad::highpass(sample_rate, freq, FRAC_1_SQRT_2),
        }
    }

    pub fn set_lowpass(&mut self, sample_rate: f32, freq: f32) {
        self.first.set_lowpass(sample_rate, freq, FRAC_1_SQRT_2);
        self.second.set_lowpass(sample_rate, freq, FRAC_1_SQRT_2);
    }

    pub fn set_highpass(&mut self, sample_rate: f32, freq: f32) {
        self.first.set_highpass(sample_rate, freq, FRAC_1_SQRT_2);
        self.second.set_highpass(sample_rate, freq, FRAC_1_SQRT_2);
    }

    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        self.second.process(self.first.process(input))
    }

    pub fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
    }
}

/// One-pole low-pass used for damping and tone controls.
#[derive(Clone, Copy, Debug, Default)]
pub struct OnePole {
    z: f32,
    coeff: f32,
}

impl OnePole {
    pub fn new(sample_rate: f32, freq: f32) -> Self {
        let mut pole = Self::default();
        pole.set_cutoff(sample_rate, freq);
        pole
    }

    pub fn set_cutoff(&mut self, sample_rate: f32, freq: f32) {
        let freq = freq.clamp(1.0, sample_rate * 0.49);
        self.coeff = 1.0 - (-TAU * freq / sample_rate).exp();
    }

    #[inline]
    pub fn process(&mut self, input: f32) -> f32 {
        let z = self.z + self.coeff * (input - self.z);
        self.z = if z.abs() < 1.0e-20 { 0.0 } else { z };
        self.z
    }

    #[inline]
    pub fn highpass(&mut self, input: f32) -> f32 {
        input - self.process(input)
    }

    pub fn reset(&mut self) {
        self.z = 0.0;
    }
}

/// Converts a per-sample one-pole coefficient tuned at 48 kHz to `sample_rate`, keeping its time
/// constant. Returns `coeff_48k` unchanged at 48 kHz.
pub fn coeff_at_rate(coeff_48k: f32, sample_rate: f32) -> f32 {
    if sample_rate == 48_000.0 {
        return coeff_48k;
    }
    1.0 - (1.0 - coeff_48k).powf(48_000.0 / sample_rate.max(1.0))
}

/// Per-sample coefficient of a one-pole whose time constant is `seconds` at `sample_rate`.
pub fn coeff_for_seconds(seconds: f32, sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (seconds * sample_rate.max(1.0))).exp()
}

/// A one-pole smoother with a fixed per-sample coefficient.
#[derive(Clone, Copy, Debug)]
pub struct Smoothed {
    current: f32,
    target: f32,
    coeff: f32,
}

impl Smoothed {
    pub fn new(value: f32) -> Self {
        Self {
            current: value,
            target: value,
            coeff: 0.002,
        }
    }

    pub fn with_coeff(value: f32, coeff: f32) -> Self {
        Self {
            current: value,
            target: value,
            coeff,
        }
    }

    /// A smoother that takes the same time at every engine rate. `coeff_48k` is its per-sample
    /// coefficient at 48 kHz, where the result is exactly [`Self::with_coeff`].
    pub fn at_rate(value: f32, coeff_48k: f32, sample_rate: f32) -> Self {
        Self::with_coeff(value, coeff_at_rate(coeff_48k, sample_rate))
    }

    /// A smoother with a time constant of `seconds` at `sample_rate`.
    pub fn seconds(value: f32, seconds: f32, sample_rate: f32) -> Self {
        Self::with_coeff(value, coeff_for_seconds(seconds, sample_rate))
    }

    pub fn set(&mut self, value: f32) {
        self.target = value;
    }

    pub fn snap(&mut self, value: f32) {
        self.current = value;
        self.target = value;
    }

    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> f32 {
        let next = self.current + self.coeff * (self.target - self.current);
        // A one-pole smoother approaches its target asymptotically, and near zero the
        // remaining step can underflow f32 and stall one ULP short. Snap that no-progress
        // step so a settled smoother means exactly the target, never a subnormal residue.
        self.current = if next == self.current {
            self.target
        } else {
            next
        };
        self.current
    }

    pub fn current(&self) -> f32 {
        self.current
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    /// Lands on the target once within `tolerance` of it. Returns whether it is now there.
    #[inline]
    pub fn settle_within(&mut self, tolerance: f32) -> bool {
        if (self.target - self.current).abs() <= tolerance {
            self.current = self.target;
        }
        self.current == self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_crossover_respond_correctly() {
        {
            // Biquad lowpass and highpass response.
            let sr = 48_000.0;
            let mut lp = Biquad::lowpass(sr, 200.0, FRAC_1_SQRT_2);
            let mut dc = 0.0;
            for _ in 0..10_000 {
                dc = lp.process(1.0);
            }
            assert!((dc - 1.0).abs() < 0.01, "DC should pass, got {dc}");

            let mut lp = Biquad::lowpass(sr, 200.0, FRAC_1_SQRT_2);
            let mut peak = 0.0f32;
            for i in 0..10_000 {
                let x = (TAU * 8_000.0 * i as f32 / sr).sin();
                peak = peak.max(lp.process(x).abs());
            }
            assert!(
                peak < 0.02,
                "8 kHz should be strongly attenuated, got {peak}"
            );

            let mut hp = Biquad::highpass(sr, 2_000.0, FRAC_1_SQRT_2);
            let mut dc = 0.0;
            for _ in 0..10_000 {
                dc = hp.process(1.0);
            }
            assert!(dc.abs() < 0.001, "DC should be blocked, got {dc}");

            let mut hp = Biquad::highpass(sr, 2_000.0, FRAC_1_SQRT_2);
            let mut peak = 0.0f32;
            for i in 0..10_000 {
                let x = (TAU * 8_000.0 * i as f32 / sr).sin();
                peak = peak.max(hp.process(x).abs());
            }
            assert!(
                peak > 0.8,
                "8 kHz should pass through the 2 kHz high-pass, got peak {peak}"
            );
        }
        {
            // Linkwitz riley bands sum flat and cross at minus 6 db.
            let sr = 48_000.0;
            for (freq, lowpass_gain) in [(30.0, 1.0), (120.0, 0.5), (1_000.0, 0.0)] {
                let mut lp = LinkwitzRiley::lowpass(sr, 120.0);
                let mut hp = LinkwitzRiley::highpass(sr, 120.0);
                let (mut low_peak, mut sum_peak) = (0.0f32, 0.0f32);
                for i in 0..48_000 {
                    let x = (TAU * freq * i as f32 / sr).sin();
                    let (low, high) = (lp.process(x), hp.process(x));
                    assert!(low.is_finite() && high.is_finite());
                    if i >= 24_000 {
                        low_peak = low_peak.max(low.abs());
                        sum_peak = sum_peak.max((low + high).abs());
                    }
                }
                assert!(
                    (low_peak - lowpass_gain).abs() < 0.02,
                    "{freq} Hz low band: {low_peak}"
                );
                assert!((sum_peak - 1.0).abs() < 0.02, "{freq} Hz sum: {sum_peak}");
            }
        }
    }

    #[test]
    fn smoothers_settle_exactly_and_keep_time_across_rates() {
        {
            // Smoother settles exactly on zero and one.
            let mut down = Smoothed::with_coeff(std::f32::consts::FRAC_1_SQRT_2, 0.002);
            down.set(0.0);
            for _ in 0..192_000 {
                down.next();
            }
            assert_eq!(down.current(), 0.0, "silence must be exact");

            let mut up = Smoothed::with_coeff(0.0, 0.002);
            up.set(1.0);
            for _ in 0..192_000 {
                up.next();
            }
            assert_eq!(up.current(), 1.0, "unity must be exact");
        }
        {
            // Smoothed at rate is exact at 48k and keeps its time at 44k.
            let exact = Smoothed::at_rate(0.0, 0.004, 48_000.0);
            assert_eq!(exact.coeff.to_bits(), 0.004f32.to_bits());

            let mut times = [0.0f64; 2];
            for (slot, rate) in [44_100.0f32, 48_000.0].into_iter().enumerate() {
                let mut smoother = Smoothed::at_rate(0.0, 0.002, rate);
                smoother.set(1.0);
                let mut frames = 0usize;
                while smoother.next() < 0.9 {
                    frames += 1;
                    assert!(frames < 100_000, "smoother never reached 90% at {rate}");
                }
                times[slot] = frames as f64 / f64::from(rate);
            }
            let difference = (times[1] - times[0]).abs() / times[1];
            assert!(
                difference < 0.01,
                "90% time differed by {:.2}%: {:?}",
                difference * 100.0,
                times
            );
        }
    }
}
