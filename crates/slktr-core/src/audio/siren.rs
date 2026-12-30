//! Dub siren voice with band-limited carriers, an exponential multi-octave sweep LFO and a
//! rhythmic VCA chopper.
//!
//! The LFO phase resets on the rising edge of the trigger gate, so every FIRE starts from the top
//! of the sweep or chop cycle. Square and ramp transitions pass through a short one-pole slew to
//! remove DC clicks without softening the character of the sweep. Live shape changes reuse those
//! slews, so cycling modes on a latched note glides instead of re-seeding mid-note.

#![allow(dead_code)]

use super::biquad::{OnePole, coeff_at_rate};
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
    Reed = 4,
}

impl SirenWaveform {
    pub fn from_choice(choice: usize) -> Self {
        match choice {
            1 => Self::Square,
            2 => Self::Sawtooth,
            3 => Self::Triangle,
            4 => Self::Reed,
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
    Clash = 5,
}

impl SirenLfoShape {
    pub fn from_choice(choice: usize) -> Self {
        match choice {
            1 => Self::Square,
            2 => Self::RampDown,
            3 => Self::RampUp,
            4 => Self::Chopper,
            5 => Self::Clash,
            _ => Self::Sine,
        }
    }

    /// Bipolar (pitch, VCA) targets. A VCA value of 1 leaves the voice open.
    #[inline]
    fn targets(self, phase: f32) -> (f32, f32) {
        match self {
            Self::Sine => ((TAU * phase).sin(), 1.0),
            Self::Square => (if phase < 0.5 { 1.0 } else { -1.0 }, 1.0),
            Self::Chopper => (0.0, if phase < 0.5 { 1.0 } else { -1.0 }),
            Self::RampDown => (1.0 - 2.0 * phase, 1.0),
            Self::RampUp => (2.0 * phase - 1.0, 1.0),
            Self::Clash => {
                // Fast pickup, a dip in the middle of the call, then a second swell.
                let pitch = -0.80 * (-6.65 * phase).exp2();
                let attack = (phase * 20.0).min(1.0);
                let release = ((0.94 - phase) * 10.0).clamp(0.0, 1.0);
                (pitch, 2.0 * attack * release - 1.0)
            }
        }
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
    gate_coeff: f32,
    pitch_slew_coeff: f32,
    chop_slew_coeff: f32,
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
            gate_coeff: coeff_at_rate(GATE_COEFF, sample_rate),
            pitch_slew_coeff: coeff_at_rate(PITCH_SLEW_COEFF, sample_rate),
            chop_slew_coeff: coeff_at_rate(CHOP_SLEW_COEFF, sample_rate),
        }
    }

    pub fn set_waveform(&mut self, waveform: SirenWaveform) {
        self.waveform = waveform;
    }

    pub fn set_lfo_shape(&mut self, shape: SirenLfoShape) {
        if self.lfo_shape != shape {
            // Re-seed only while the voice is idle. On a live/latched note the existing
            // one-pole slews carry the current pitch and chopper value into the new shape,
            // so cycling modes cannot step the note. The trigger edge remains the only
            // phase reset.
            let live = self.on || self.gate > 1.0e-3;
            if !live {
                (self.lfo_slew, self.chop_slew) = shape.targets(self.lfo_phase);
            }
            self.lfo_shape = shape;
        }
    }

    #[inline]
    pub fn process(&mut self, on: bool, pitch: f32, rate: f32, depth: f32) -> f32 {
        let rising = on && !self.on;
        self.on = on;
        if rising {
            self.lfo_phase = 0.0;
            (self.lfo_slew, self.chop_slew) = self.lfo_shape.targets(0.0);
        }

        let target = if on { 1.0 } else { 0.0 };
        self.gate += (target - self.gate) * self.gate_coeff;
        if self.gate < 0.00001 && !on {
            return 0.0;
        }

        let depth = depth.clamp(0.0, 1.0);
        let (bend, level) = self.lfo_shape.targets(self.lfo_phase);
        self.lfo_slew += (bend - self.lfo_slew) * self.pitch_slew_coeff;
        self.chop_slew += (level - self.chop_slew) * self.chop_slew_coeff;

        // One-pole slews make the exponential exponent continuous even across square/ramp wraps.
        let pitch_hz = (pitch * 2.0f32.powf(self.lfo_slew * depth * DEPTH_OCTAVES))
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
            SirenWaveform::Reed => self.reed(step, depth),
        };

        // Depth scales the pitch bend and gate together.
        let amplitude = 1.0 - depth * 0.5 * (1.0 - self.chop_slew);

        let tone = self.lowpass.process(tone);
        (tone * OUTPUT_GAIN * self.gate * amplitude).tanh()
    }

    fn reed(&self, step: f32, depth: f32) -> f32 {
        let motion = if self.lfo_shape == SirenLfoShape::Clash {
            depth
        } else {
            0.0
        };
        let t = self.lfo_phase;
        let ramp = |start: f32, end: f32| ((t - start) / (end - start)).clamp(0.0, 1.0);
        let peak = |center: f32, width: f32| (1.0 - (t - center).abs() / width).max(0.0);
        // The octave speaks first. The fundamental takes over as the reed opens.
        let body = (0.22 + 0.68 * ramp(0.19, 0.32) - 0.33 * peak(0.58, 0.09)
            + 0.1 * peak(0.76, 0.09))
            * ramp(0.92, 0.80);
        let gains = [
            body,
            0.34 * peak(0.085, 0.08) + 0.11 * peak(0.15, 0.06),
            0.36 * peak(0.59, 0.07) + 0.13 * peak(0.75, 0.07),
            0.22 * peak(0.24, 0.08),
            0.38 * peak(0.46, 0.19) + 0.18 * peak(0.63, 0.14),
            0.34 * peak(0.20, 0.12),
            0.24 * peak(0.15, 0.10),
        ];
        let steady = [0.82, 0.0, 0.15, 0.0, 0.19, 0.0, 0.05];
        let mut tone = 0.0;
        for (i, gain) in gains.into_iter().enumerate() {
            let n = (i + 1) as f32;
            let fade = (10.0 - 20.0 * n * step).clamp(0.0, 1.0);
            tone += (steady[i] + motion * (gain - steady[i])) * fade * (TAU * self.phase * n).sin();
        }
        (tone * 1.12).tanh()
    }

    /// The pitch carried into the phase accumulator on the last rendered sample.
    pub fn last_pitch_hz(&self) -> f32 {
        self.last_pitch_hz
    }

    /// Current normalized LFO phase, useful for reset and determinism assertions.
    pub fn lfo_phase(&self) -> f32 {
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
    fn siren_is_bounded_and_transitions_smoothly() {
        {
            // Every waveform and lfo shape stays finite and bounded.
            for waveform in [
                SirenWaveform::Sine,
                SirenWaveform::Square,
                SirenWaveform::Sawtooth,
                SirenWaveform::Triangle,
                SirenWaveform::Reed,
            ] {
                for choice in 0..=5 {
                    let shape = SirenLfoShape::from_choice(choice);
                    // A slow held note, then fast full-depth modulation under a rapid gate.
                    for (pitch, rate, depth, gate_frames) in
                        [(330.0, 0.55, 0.45, 12_000), (480.0, 12.0, 1.0, 4_800)]
                    {
                        let mut siren = Siren::new(48_000.0);
                        siren.set_waveform(waveform);
                        siren.set_lfo_shape(shape);
                        let mut peak = 0.0f32;
                        for index in 0..24_000 {
                            let on = (index / gate_frames) % 2 == 0;
                            let output = siren.process(on, pitch, rate, depth);
                            assert!(output.is_finite(), "{waveform:?} {shape:?}");
                            peak = peak.max(output.abs());
                        }
                        assert!(
                            (0.01..0.35).contains(&peak),
                            "{waveform:?} {shape:?} peaked at {peak}"
                        );
                    }
                }
            }
        }
        {
            // Clash rises then mutes before each reset.
            for sample_rate in [44_100.0, 48_000.0] {
                let mut siren = Siren::new(sample_rate);
                siren.set_waveform(SirenWaveform::Reed);
                siren.set_lfo_shape(SirenLfoShape::Clash);
                let period = sample_rate / 2.8;
                for i in 0..(period * 3.0) as usize {
                    let output = siren.process(true, 655.0, 2.8, 1.0);
                    let ms = (i as f32 % period) * 1000.0 / sample_rate;
                    if (69.0..71.0).contains(&ms) {
                        assert!((450.0..490.0).contains(&siren.last_pitch_hz()));
                    }
                    if (255.0..275.0).contains(&ms) {
                        assert!((625.0..650.0).contains(&siren.last_pitch_hz()));
                    }
                    if ms > 335.0 {
                        assert!(output.abs() < 0.001);
                    }
                }
            }
        }
        {
            // Momentary release is smooth.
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
        {
            // Lfo shape change glides instead of reseeding mid note.
            let mut siren = Siren::new(48_000.0);
            siren.set_waveform(SirenWaveform::Sine);
            siren.set_lfo_shape(SirenLfoShape::Sine);
            // Hold a latched note at phase 0, where sine is centred and square is high.
            for _ in 0..4_800 {
                let _ = siren.process(true, 330.0, 0.0, 0.8);
            }
            let before = siren.last_pitch_hz();
            siren.set_lfo_shape(SirenLfoShape::Square);
            let _ = siren.process(true, 330.0, 0.0, 0.8);
            let after = siren.last_pitch_hz();
            assert!(
                after / before < 1.05,
                "live shape change stepped the pitch: {before} -> {after}"
            );

            // The one-pole still reaches the new shape, so this is a glide rather than a freeze.
            for _ in 0..4_800 {
                let _ = siren.process(true, 330.0, 0.0, 0.8);
            }
            assert!(
                siren.last_pitch_hz() / before > 2.0,
                "glide never arrived at the square target: {}",
                siren.last_pitch_hz()
            );
        }
        {
            // Switching to chopper glides pitch and amplitude.
            let mut siren = Siren::new(48_000.0);
            siren.set_waveform(SirenWaveform::Sine);
            siren.set_lfo_shape(SirenLfoShape::Sine);
            // A second of sweep lands in the second half of the cycle, where the chopper closes.
            for _ in 0..36_000 {
                let _ = siren.process(true, 330.0, 1.0, 0.8);
            }
            let before_pitch = siren.last_pitch_hz();
            let before_chop = siren.chop_slew;
            siren.set_lfo_shape(SirenLfoShape::Chopper);
            let _ = siren.process(true, 330.0, 1.0, 0.8);
            let after_pitch = siren.last_pitch_hz();
            assert!(
                after_pitch / before_pitch < 1.05,
                "chopper entry stepped the pitch: {before_pitch} -> {after_pitch}"
            );
            assert!(
                (before_chop - siren.chop_slew).abs() < 0.03,
                "chopper entry stepped the VCA: {before_chop} -> {}",
                siren.chop_slew
            );

            for _ in 0..4_800 {
                let _ = siren.process(true, 330.0, 1.0, 0.8);
            }
            assert!(
                (siren.last_pitch_hz() - 330.0).abs() < 1.0,
                "chopper should settle on the base pitch: {}",
                siren.last_pitch_hz()
            );
        }
    }

    #[test]
    fn pitch_and_lfo_rate_agree_between_rates() {
        let mut pitch_hz = [0.0f64; 2];
        let mut lfo_hz = [0.0f64; 2];
        for (slot, sample_rate) in [44_100.0f32, 48_000.0].into_iter().enumerate() {
            let mut siren = Siren::new(sample_rate);
            siren.set_waveform(SirenWaveform::Sine);
            siren.set_lfo_shape(SirenLfoShape::Sine);
            let warmup = (sample_rate * 0.1) as usize;
            for _ in 0..warmup {
                let _ = siren.process(true, 440.0, 2.0, 0.0);
            }
            let frames = sample_rate as usize;
            let start_phase = siren.phase;
            let mut wraps = 0usize;
            let mut previous = start_phase;
            for _ in 0..frames {
                let _ = siren.process(true, 440.0, 2.0, 0.0);
                if siren.phase < previous {
                    wraps += 1;
                }
                previous = siren.phase;
            }
            let cycles = wraps as f64 + f64::from(siren.phase) - f64::from(start_phase);
            pitch_hz[slot] = cycles;

            let start_lfo = siren.lfo_phase;
            let mut lfo_wraps = 0usize;
            let mut previous_lfo = start_lfo;
            for _ in 0..frames {
                let _ = siren.process(true, 440.0, 2.0, 1.0);
                if siren.lfo_phase < previous_lfo {
                    lfo_wraps += 1;
                }
                previous_lfo = siren.lfo_phase;
            }
            let lfo_cycles = lfo_wraps as f64 + f64::from(siren.lfo_phase) - f64::from(start_lfo);
            lfo_hz[slot] = lfo_cycles;
        }
        let pitch_diff = (pitch_hz[0] - pitch_hz[1]).abs() / pitch_hz[1];
        assert!(
            pitch_diff < 0.005,
            "pitch differed by {:.2}%: 44.1k={} Hz, 48k={} Hz",
            pitch_diff * 100.0,
            pitch_hz[0],
            pitch_hz[1]
        );
        assert!(
            (pitch_hz[1] - 440.0).abs() / 440.0 < 0.005,
            "pitch at 48 kHz was {} Hz",
            pitch_hz[1]
        );
        let lfo_diff = (lfo_hz[0] - lfo_hz[1]).abs() / lfo_hz[1];
        assert!(
            lfo_diff < 0.005,
            "LFO rate differed by {:.2}%: 44.1k={} Hz, 48k={} Hz",
            lfo_diff * 100.0,
            lfo_hz[0],
            lfo_hz[1]
        );
        assert!(
            (lfo_hz[1] - 2.0).abs() / 2.0 < 0.005,
            "LFO rate at 48 kHz was {} Hz",
            lfo_hz[1]
        );
    }
}
