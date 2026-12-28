//! Performance dub filter routing and the band-pass filters used by the FX punch sends.
//!
//! The dub filter is a topology-preserving state-variable filter. Cutoff, resonance and mode are
//! smoothed per sample, and switching between low-pass, high-pass and band-pass crossfades the
//! three simultaneous outputs instead of resetting the filter state.

use super::biquad::{Biquad, Smoothed};
use super::svf::{StateVariableFilter, svf_g};

const FILTER_GLIDE_SECONDS: f32 = 0.004;
const MODE_GLIDE_SECONDS: f32 = 0.003;
const SEND_BYPASS_HZ: f32 = 19_000.0;

fn glide(sample_rate: f32, seconds: f32) -> f32 {
    1.0 - (-1.0 / (seconds * sample_rate.max(1.0))).exp()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterMode {
    Low = 0,
    High = 1,
    Band = 2,
}

impl FilterMode {
    pub fn from_choice(choice: usize) -> Self {
        match choice {
            1 => Self::High,
            2 => Self::Band,
            _ => Self::Low,
        }
    }
}

/// Stereo dub filter with a click-free bypass and mode crossfade.
pub struct DubFilter {
    left: StateVariableFilter,
    right: StateVariableFilter,
    log_cutoff: Smoothed,
    q: Smoothed,
    mode_weights: [Smoothed; 3],
    enabled: Smoothed,
    sample_rate: f32,
    cached_log_cutoff: f32,
    cached_g: f32,
    bypassed: bool,
}

impl DubFilter {
    pub fn new(sample_rate: f32) -> Self {
        let cutoff = 18_000.0f32;
        let log_cutoff = cutoff.ln();
        let coeff = glide(sample_rate, FILTER_GLIDE_SECONDS);
        let mode_coeff = glide(sample_rate, MODE_GLIDE_SECONDS);
        Self {
            left: StateVariableFilter::default(),
            right: StateVariableFilter::default(),
            log_cutoff: Smoothed::with_coeff(log_cutoff, coeff),
            q: Smoothed::with_coeff(0.7, coeff),
            mode_weights: [
                Smoothed::with_coeff(1.0, mode_coeff),
                Smoothed::with_coeff(0.0, mode_coeff),
                Smoothed::with_coeff(0.0, mode_coeff),
            ],
            enabled: Smoothed::with_coeff(0.0, coeff),
            sample_rate,
            cached_log_cutoff: log_cutoff,
            cached_g: svf_g(sample_rate, cutoff),
            bypassed: true,
        }
    }

    /// Sets block-rate targets. The audio keeps gliding for a few milliseconds.
    pub fn set_targets(&mut self, cutoff_hz: f32, q: f32, mode: FilterMode, enabled: bool) {
        let cutoff = cutoff_hz.clamp(20.0, self.sample_rate * 0.49);
        self.log_cutoff.set(cutoff.ln());
        self.q.set(q.clamp(0.2, 12.0));
        for (index, weight) in self.mode_weights.iter_mut().enumerate() {
            weight.set(if index == mode as usize { 1.0 } else { 0.0 });
        }
        self.enabled.set(if enabled { 1.0 } else { 0.0 });
    }

    /// Clears stale integrator energy when this routing path is settled at zero weight.
    #[inline]
    pub fn reset_if_active(&mut self) {
        if !self.bypassed {
            self.left.reset();
            self.right.reset();
            self.bypassed = true;
        }
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let log_cutoff = self.log_cutoff.next();
        let q = self.q.next();
        let low = self.mode_weights[0].next();
        let high = self.mode_weights[1].next();
        let band = self.mode_weights[2].next();
        let enabled = self.enabled.next();

        if enabled <= 1.0e-5 {
            self.reset_if_active();
            return input;
        }
        self.bypassed = false;

        if (log_cutoff - self.cached_log_cutoff).abs() > 1.0e-4 {
            self.cached_log_cutoff = log_cutoff;
            self.cached_g = svf_g(self.sample_rate, log_cutoff.exp());
        }
        let g = self.cached_g;
        let k = 1.0 / q;

        let (low_l, high_l, band_l) = self.left.process(input[0], g, k);
        let (low_r, high_r, band_r) = self.right.process(input[1], g, k);

        let filtered_l = low_l * low + high_l * high + band_l * band;
        let filtered_r = low_r * low + high_r * high + band_r * band;

        [
            input[0] + (filtered_l - input[0]) * enabled,
            input[1] + (filtered_r - input[1]) * enabled,
        ]
    }
}

/// Band-pass used on the punch send inputs. `19 kHz` and above means wide open.
pub struct SendBandpass {
    left: Biquad,
    right: Biquad,
    hz: f32,
    q: f32,
    sample_rate: f32,
    bypass: bool,
}

impl SendBandpass {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            left: Biquad::identity(),
            right: Biquad::identity(),
            hz: SEND_BYPASS_HZ,
            q: 0.707,
            sample_rate,
            bypass: true,
        }
    }

    pub fn set(&mut self, hz: f32, q: f32) {
        let hz = hz.clamp(20.0, self.sample_rate * 0.49);
        let q = q.clamp(0.2, 12.0);
        if (hz - self.hz).abs() < 0.01 && (q - self.q).abs() < 0.0001 {
            return;
        }
        self.hz = hz;
        self.q = q;
        self.bypass = hz >= SEND_BYPASS_HZ;
        if !self.bypass {
            self.left.set_bandpass(self.sample_rate, hz, q);
            self.right.set_bandpass(self.sample_rate, hz, q);
        }
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        if self.bypass {
            input
        } else {
            [self.left.process(input[0]), self.right.process(input[1])]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn dub_filter_modes_crossfade_without_a_jump() {
        let mut filter = DubFilter::new(48_000.0);
        filter.set_targets(900.0, 1.2, FilterMode::Low, true);
        let mut previous = 0.0f32;
        for index in 0..4_800 {
            let x = (TAU * 440.0 * index as f32 / 48_000.0).sin() * 0.5;
            previous = filter.process([x, x])[0];
        }
        filter.set_targets(900.0, 1.2, FilterMode::High, true);
        let mut peak_step = 0.0f32;
        for index in 4_800..9_600 {
            let x = (TAU * 440.0 * index as f32 / 48_000.0).sin() * 0.5;
            let output = filter.process([x, x]);
            peak_step = peak_step.max((output[0] - previous).abs());
            previous = output[0];
        }
        assert!(peak_step < 0.2, "mode switch stepped by {peak_step}");
    }

    #[test]
    fn dub_filter_bandpass_center_and_stability() {
        let mut filter = DubFilter::new(48_000.0);
        filter.set_targets(1_000.0, 2.0, FilterMode::Band, true);
        let mut energy = 0.0f32;
        for index in 0..48_000 {
            let x = (TAU * 1_000.0 * index as f32 / 48_000.0).sin() * 0.5;
            let output = filter.process([x, x]);
            if index > 9_600 {
                energy += output[0] * output[0];
            }
        }
        let center_rms = (energy / (48_000.0 - 9_600.0)).sqrt();
        assert!(
            center_rms > 0.1,
            "band-pass output RMS was only {center_rms}"
        );

        let mut filter = DubFilter::new(48_000.0);
        filter.set_targets(120.0, 8.0, FilterMode::Band, true);
        let mut output = Vec::new();
        for index in 0..48_000 {
            let x = (TAU * 1_000.0 * index as f32 / 48_000.0).sin() * 0.5;
            output.push(filter.process([x, x])[0]);
        }
        assert!(
            output.iter().all(|sample| sample.is_finite()),
            "low-passed resonant band output must stay finite"
        );
        assert!(
            rms(&output[24_000..]) > 0.001,
            "band-pass at 120 Hz with Q 8 should pass some signal"
        );
    }

    #[test]
    fn send_bandpass_is_wide_open_at_the_default() {
        let mut filter = SendBandpass::new(48_000.0);
        for index in 0..128 {
            let x = index as f32 / 128.0;
            assert_eq!(filter.process([x, x]), [x, x]);
        }
        filter.set(1_000.0, 1.0);
        assert!(filter.process([0.5, 0.5])[0].is_finite());
    }

    fn dub_lowpass_gain(sample_rate: f32, freq: f32) -> f32 {
        let mut filter = DubFilter::new(sample_rate);
        filter.set_targets(
            1_000.0,
            std::f32::consts::FRAC_1_SQRT_2,
            FilterMode::Low,
            true,
        );
        let settle = (sample_rate * 0.1) as usize;
        for _ in 0..settle {
            let _ = filter.process([0.0, 0.0]);
        }
        let frames = (sample_rate * 0.1) as usize;
        let amp = 0.5f32;
        let mut energy = 0.0f32;
        for index in 0..frames {
            let x = (TAU * freq * index as f32 / sample_rate).sin() * amp;
            let y = filter.process([x, x])[0];
            if index >= frames / 2 {
                energy += y * y;
            }
        }
        let rms = (energy / (frames / 2) as f32).sqrt();
        rms / (amp / std::f32::consts::SQRT_2)
    }

    #[test]
    fn dub_filter_cutoff_and_stability_match_across_rates() {
        let gain_44 = dub_lowpass_gain(44_100.0, 1_000.0);
        let gain_48 = dub_lowpass_gain(48_000.0, 1_000.0);
        let target = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (gain_44 - target).abs() < 0.03 && (gain_48 - target).abs() < 0.03,
            "cutoff gain should be -3 dB: 44.1k={gain_44}, 48k={gain_48}"
        );
        let relative = (gain_44 - gain_48).abs() / gain_48;
        assert!(
            relative < 0.02,
            "-3 dB point differed by {:.2}% between rates: 44.1k={gain_44}, 48k={gain_48}",
            relative * 100.0
        );

        let mut filter = DubFilter::new(44_100.0);
        filter.set_targets(20_000.0, 8.0, FilterMode::Low, true);
        for index in 0..4_410 {
            let x = (TAU * 1_000.0 * index as f32 / 44_100.0).sin() * 0.8;
            let output = filter.process([x, x]);
            assert!(
                output[0].is_finite() && output[1].is_finite(),
                "20 kHz cutoff at 44.1 kHz must stay finite"
            );
            assert!(
                output[0].abs() < 20.0 && output[1].abs() < 20.0,
                "20 kHz cutoff at 44.1 kHz ran away: {output:?}"
            );
        }
    }
}
