//! Topology-preserving state-variable filter used by the performance dub filter.

#![allow(dead_code)]

use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, Default)]
pub struct StateVariableFilter {
    ic1: f32,
    ic2: f32,
}

impl StateVariableFilter {
    /// Processes one sample. `g` is `tan(pi * cutoff / sample_rate)` and `k` is `1 / Q`.
    #[inline]
    pub fn process(&mut self, input: f32, g: f32, k: f32) -> (f32, f32, f32) {
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = input - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        let ic1 = 2.0 * v1 - self.ic1;
        let ic2 = 2.0 * v2 - self.ic2;
        self.ic1 = if ic1.abs() < 1.0e-20 { 0.0 } else { ic1 };
        self.ic2 = if ic2.abs() < 1.0e-20 { 0.0 } else { ic2 };
        let lowpass = v2;
        let highpass = input - k * v1 - v2;
        let bandpass = v1;
        (lowpass, highpass, bandpass)
    }

    pub fn reset(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
    }

    /// Sum of the two integrator magnitudes. A settled reset reads exactly `0.0`; tests use
    /// this to prove no stale resonant energy survives a centre park.
    pub fn energy(&self) -> f32 {
        self.ic1.abs() + self.ic2.abs()
    }
}

#[inline]
pub fn svf_g(sample_rate: f32, cutoff: f32) -> f32 {
    (PI * cutoff.clamp(20.0, sample_rate * 0.49) / sample_rate).tan()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowpass_is_stable_at_high_resonance() {
        let sr = 48_000.0;
        let g = svf_g(sr, 800.0);
        let mut filter = StateVariableFilter::default();
        for i in 0..48_000 {
            let x = (2.0 * PI * 55.0 * i as f32 / sr).sin();
            let (low, high, band) = filter.process(x, g, 0.1);
            assert!(low.is_finite() && high.is_finite() && band.is_finite());
            assert!(low.abs() < 1.5, "low-pass ran away to {low}");
        }
    }
}
