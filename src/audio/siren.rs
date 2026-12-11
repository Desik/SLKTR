//! Dub siren voice with band-limited carriers, an exponential multi-octave sweep LFO and a
//! rhythmic VCA chopper.
//!
//! The LFO phase resets on the rising edge of the trigger gate, so every FIRE starts from the top
//! of the sweep or chop cycle. Square and ramp transitions pass through a short one-pole slew to
//! remove DC clicks without softening the character of the sweep.

#![allow(dead_code)]

use super::biquad::OnePole;
use std::f32::consts::TAU;

const GATE_COEFF: f32 = 0.02; // ~4 ms to 99% at 48 kHz
const OUTPUT_GAIN: f32 = 0.30;
/// One-pole slew for square/ramp pitch edges (~1.5 ms at 48 kHz).
const PITCH_SLEW_COEFF: f32 = 0.014;
/// One-pole anti-click slew for the chopper VCA (~2 ms at 48 kHz).
const CHOP_SLEW_COEFF: f32 = 0.010;
/// `SIREN_DEPTH = 1.0` sweeps ±1.5 octaves around the base pitch.
const DEPTH_OCTAVES: f32 = 1.5;
const MIN_PITCH_HZ: f32 = 25.0;
const MAX_PITCH_HZ: f32 = 14_000.0;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SirenLfoShape {
    Sine = 0,
    Square = 1,
    RampDown = 2,
    RampUp = 3,
    Chopper = 4,
}

impl SirenLfoShape {
    pub fn from_choice(choice: usize) -> Self {
        match choice {
            1 => Self::Square,
            2 => Self::RampDown,
            3 => Self::RampUp,
            4 => Self::Chopper,
            _ => Self::Sine,
        }
    }

    /// Bipolar shape in `-1.0..=1.0` at the top of a cycle (`phase = 0`).
    ///
    /// Sine starts centred; the two-tone square starts high; the falling ramp starts at its top
    /// and the rising ramp at its bottom. The chopper uses the same square values as its VCA
    /// target, high for the first half of the cycle.
    #[inline]
    fn value(self, phase: f32) -> f32 {
        match self {
            Self::Sine => (TAU * phase).sin(),
            Self::Square | Self::Chopper => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            Self::RampDown => 1.0 - 2.0 * phase,
            Self::RampUp => 2.0 * phase - 1.0,
        }
    }

    #[inline]
    fn is_chopper(self) -> bool {
        matches!(self, Self::Chopper)
    }
}

pub struct Siren {
    phase: f32,
    lfo_phase: f32,
    lfo_slew: f32,
    chop_slew: f32,
    gate: f32,
    on: bool,
    waveform: SirenWaveform,
    lfo_shape: SirenLfoShape,
    last_pitch_hz: f32,
    lowpass: OnePole,
    sample_rate: f32,
}

impl Siren {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            phase: 0.0,
            lfo_phase: 0.0,
            lfo_slew: 0.0,
            chop_slew: 1.0,
            gate: 0.0,
            on: false,
            waveform: SirenWaveform::Sine,
            lfo_shape: SirenLfoShape::Sine,
            last_pitch_hz: 0.0,
            lowpass: OnePole::new(sample_rate, 9_000.0),
            sample_rate,
        }
    }

    pub fn set_waveform(&mut self, waveform: SirenWaveform) {
        self.waveform = waveform;
    }

    pub fn set_lfo_shape(&mut self, shape: SirenLfoShape) {
        if self.lfo_shape != shape {
            // Re-seed the slews so a mode change cannot drag the previous shape's value across
            // the carve. The trigger edge remains the only phase reset.
            self.lfo_slew = shape.value(self.lfo_phase);
            self.chop_slew = if shape.is_chopper() {
                shape.value(self.lfo_phase)
            } else {
                1.0
            };
            self.lfo_shape = shape;
        }
    }

    #[inline]
    pub fn process(&mut self, on: bool, pitch: f32, rate: f32, depth: f32) -> f32 {
        let rising = on && !self.on;
        self.on = on;
        if rising {
            self.lfo_phase = 0.0;
            self.lfo_slew = self.lfo_shape.value(0.0);
            self.chop_slew = if self.lfo_shape.is_chopper() {
                self.lfo_shape.value(0.0)
            } else {
                1.0
            };
        }

        let target = if on { 1.0 } else { 0.0 };
        self.gate += (target - self.gate) * GATE_COEFF;
        if self.gate < 0.00001 && !on {
            return 0.0;
        }

        let depth = depth.clamp(0.0, 1.0);
        let shape = self.lfo_shape.value(self.lfo_phase);
        if self.lfo_shape.is_chopper() {
            self.chop_slew += (shape - self.chop_slew) * CHOP_SLEW_COEFF;
            self.lfo_slew = 0.0;
        } else {
            self.lfo_slew += (shape - self.lfo_slew) * PITCH_SLEW_COEFF;
            self.chop_slew = 1.0;
        }

        // One-pole slews make the exponential exponent continuous even across square/ramp wraps.
        let pitch_hz = if self.lfo_shape.is_chopper() {
            pitch
        } else {
            pitch * 2.0f32.powf(self.lfo_slew * depth * DEPTH_OCTAVES)
        }
        .clamp(MIN_PITCH_HZ, MAX_PITCH_HZ);
        self.last_pitch_hz = pitch_hz;

        let step = (pitch_hz / self.sample_rate).clamp(0.0, 0.45);
        self.phase += step;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }

        self.lfo_phase += rate.max(0.0) / self.sample_rate;
        if self.lfo_phase >= 1.0 {
            self.lfo_phase -= 1.0;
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

        let amplitude = if self.lfo_shape.is_chopper() {
            1.0 - depth * 0.5 * (1.0 - self.chop_slew)
        } else {
            1.0
        };

        let tone = self.lowpass.process(tone);
        (tone * OUTPUT_GAIN * self.gate * amplitude).tanh()
    }

    /// The pitch carried into the phase accumulator on the last rendered sample.
    pub(crate) fn last_pitch_hz(&self) -> f32 {
        self.last_pitch_hz
    }

    /// Current normalized LFO phase, useful for reset and determinism assertions.
    pub(crate) fn lfo_phase(&self) -> f32 {
        self.lfo_phase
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

    #[test]
    fn depth_one_reaches_the_full_octave_sweep() {
        let mut siren = Siren::new(48_000.0);
        siren.set_waveform(SirenWaveform::Sine);
        siren.set_lfo_shape(SirenLfoShape::Sine);
        let mut low = f32::INFINITY;
        let mut high = 0.0f32;
        let start = 330.0;
        for _ in 0..96_000 {
            let _ = siren.process(true, start, 1.0, 1.0);
            let pitch = siren.last_pitch_hz();
            low = low.min(pitch);
            high = high.max(pitch);
        }
        let low_ratio = start / low;
        let high_ratio = high / start;
        assert!(
            low_ratio > 2.5 && high_ratio > 2.5,
            "the sweep must exceed the old ±8% limit: {low:.1}..{high:.1} Hz"
        );
        assert!(
            low >= 25.0 && high <= 14_000.0,
            "sweep escaped its safe bounds: {low}..{high}"
        );
    }

    #[test]
    fn chopper_keeps_pitch_steady_and_modulates_amplitude() {
        let mut siren = Siren::new(48_000.0);
        siren.set_waveform(SirenWaveform::Sine);
        siren.set_lfo_shape(SirenLfoShape::Chopper);
        let mut low = f32::INFINITY;
        let mut high = 0.0f32;
        let mut peak = 0.0f32;
        for _ in 0..48_000 {
            let output = siren.process(true, 330.0, 8.0, 1.0);
            let pitch = siren.last_pitch_hz();
            low = low.min(pitch);
            high = high.max(pitch);
            peak = peak.max(output.abs());
        }
        assert!(
            (low - high).abs() < 0.01,
            "chopper should not modulate pitch: {low}..{high}"
        );
        assert!(peak <= 0.31, "chopper ran hot: {peak}");
    }

    #[test]
    fn trigger_edge_resets_lfo_phase() {
        let mut siren = Siren::new(48_000.0);
        siren.set_waveform(SirenWaveform::Square);
        siren.set_lfo_shape(SirenLfoShape::RampDown);
        for _ in 0..24_000 {
            let _ = siren.process(true, 330.0, 2.0, 0.8);
        }
        for _ in 0..4_800 {
            let _ = siren.process(false, 330.0, 2.0, 0.8);
        }
        let _ = siren.process(true, 330.0, 2.0, 0.8);
        assert!(
            siren.lfo_phase() < 0.001,
            "attack should restart the LFO at the top: {}",
            siren.lfo_phase()
        );
        let expected = 330.0 * 2.0f32.powf(0.8 * DEPTH_OCTAVES);
        assert!(
            (siren.last_pitch_hz() - expected).abs() < 1.0,
            "ramp down should attack from its top: {} vs {expected}",
            siren.last_pitch_hz()
        );
    }

    #[test]
    fn all_lfo_shapes_stay_finite_and_bounded() {
        for choice in 0..5 {
            let mut siren = Siren::new(48_000.0);
            siren.set_waveform(SirenWaveform::Sawtooth);
            siren.set_lfo_shape(SirenLfoShape::from_choice(choice));
            let mut peak = 0.0f32;
            for index in 0..96_000 {
                let on = (index / 4_800) % 2 == 0;
                let output = siren.process(on, 480.0, 12.0, 1.0);
                assert!(output.is_finite(), "shape {choice} produced NaN");
                peak = peak.max(output.abs());
            }
            assert!(peak < 0.35, "shape {choice} ran away to {peak}");
        }
    }
}
