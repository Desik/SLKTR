//! Dub siren voice with band-limited waveforms and a momentary de-click envelope.

#![allow(dead_code)]

use super::biquad::OnePole;
use std::f32::consts::TAU;

const GATE_COEFF: f32 = 0.02; // ~4 ms to 99% at 48 kHz
const OUTPUT_GAIN: f32 = 0.30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SirenWaveform {
    Sine = 0,
    Square = 1,
    Sawtooth = 2,
    Triangle = 3,
}

impl SirenWaveform {
    pub fn from_choice(choice: usize) -> Self {
        match choice {
            1 => Self::Square,
            2 => Self::Sawtooth,
            3 => Self::Triangle,
            _ => Self::Sine,
        }
    }
}

pub struct Siren {
    phase: f32,
    lfo: f32,
    gate: f32,
    waveform: SirenWaveform,
    lowpass: OnePole,
    sample_rate: f32,
}

impl Siren {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            phase: 0.0,
            lfo: 0.0,
            gate: 0.0,
            waveform: SirenWaveform::Sine,
            lowpass: OnePole::new(sample_rate, 9_000.0),
            sample_rate,
        }
    }

    pub fn set_waveform(&mut self, waveform: SirenWaveform) {
        self.waveform = waveform;
    }

    #[inline]
    pub fn process(&mut self, on: bool, pitch: f32, rate: f32, depth: f32) -> f32 {
        let target = if on { 1.0 } else { 0.0 };
        self.gate += (target - self.gate) * GATE_COEFF;
        if self.gate < 0.00001 && !on {
            return 0.0;
        }

        self.lfo += rate / self.sample_rate;
        if self.lfo >= 1.0 {
            self.lfo -= 1.0;
        }
        let wobble = (TAU * self.lfo).sin();
        let frequency = pitch * (1.0 + wobble * depth * 0.08);
        let step = (frequency / self.sample_rate).clamp(0.0, 0.45);
        self.phase += step;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }

        let tone = match self.waveform {
            SirenWaveform::Sine => (TAU * self.phase).sin(),
            SirenWaveform::Square => {
                let square = if self.phase < 0.5 { 1.0 } else { -1.0 };
                square + poly_blep(self.phase, step) - poly_blep((self.phase + 0.5).fract(), step)
            }
            SirenWaveform::Sawtooth => 2.0 * self.phase - 1.0 - poly_blep(self.phase, step),
            SirenWaveform::Triangle => 1.0 - 4.0 * (self.phase - 0.5).abs(),
        };

        let tone = self.lowpass.process(tone);
        (tone * OUTPUT_GAIN * self.gate).tanh()
    }
}

/// PolyBLEP correction for a discontinuity at `phase` with per-sample step `dt`.
#[inline]
fn poly_blep(phase: f32, dt: f32) -> f32 {
    if dt <= 0.0 {
        return 0.0;
    }
    if phase < dt {
        let x = phase / dt;
        x + x - x * x - 1.0
    } else if phase > 1.0 - dt {
        let x = (phase - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_waveforms_are_finite_and_bounded() {
        for waveform in [
            SirenWaveform::Sine,
            SirenWaveform::Square,
            SirenWaveform::Sawtooth,
            SirenWaveform::Triangle,
        ] {
            let mut siren = Siren::new(48_000.0);
            siren.set_waveform(waveform);
            let mut peak = 0.0f32;
            for index in 0..48_000 {
                let output = siren.process(index < 24_000, 330.0, 0.55, 0.45);
                assert!(output.is_finite());
                peak = peak.max(output.abs());
            }
            assert!(peak < 0.35, "{waveform:?} ran away to {peak}");
        }
    }

    #[test]
    fn momentary_release_is_smooth() {
        let mut siren = Siren::new(48_000.0);
        siren.set_waveform(SirenWaveform::Sine);
        for _ in 0..4_800 {
            let _ = siren.process(true, 220.0, 0.0, 0.0);
        }
        let mut previous = siren.process(true, 220.0, 0.0, 0.0);
        let mut peak_step = 0.0f32;
        for _ in 0..4_800 {
            let output = siren.process(false, 220.0, 0.0, 0.0);
            peak_step = peak_step.max((output - previous).abs());
            previous = output;
        }
        assert!(peak_step < 0.03, "release stepped by {peak_step}");
    }
}
