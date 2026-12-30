//! Dispersive spring reverb.
//!
//! Three short delay lines per channel run through cascaded allpasses. The allpasses supply the
//! metallic dispersion of a spring tank; damping and decay live in the feedback path.

#![allow(dead_code)]

use super::biquad::{OnePole, Smoothed};
use super::tape_echo::DelayLine;

const SPRING_COUNT: usize = 3;
const DISPERSION_COUNT: usize = 6;
const BASE_DELAYS_MS: [f32; SPRING_COUNT] = [29.0, 37.0, 47.0];
const BASE_DISPERSION_MS: [f32; DISPERSION_COUNT] = [3.1, 5.3, 7.7, 11.3, 13.9, 17.1];
/// Loop low-pass: `DAMP_BASE_HZ * TONE_RATIO^tone * DAMPING_RATIO^damping`. Tone and damping
/// each act over their whole range, from about 440 Hz up to 9.9 kHz.
const DAMP_BASE_HZ: f32 = 1_100.0;
const TONE_RATIO: f32 = 9.0;
const DAMPING_RATIO: f32 = 0.4;

struct Allpass {
    buffer: Box<[f32]>,
    index: usize,
    gain: f32,
}

impl Allpass {
    fn new(seconds: f32, sample_rate: f32, gain: f32) -> Self {
        let length = ((seconds * sample_rate).round() as usize).max(1);
        Self {
            buffer: vec![0.0; length].into_boxed_slice(),
            index: 0,
            gain,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let delayed = self.buffer[self.index];
        let output = delayed - self.gain * input;
        let next = input + self.gain * output;
        self.buffer[self.index] = if next.abs() < 1.0e-20 { 0.0 } else { next };
        self.index += 1;
        if self.index >= self.buffer.len() {
            self.index = 0;
        }
        output
    }

    fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.index = 0;
    }
}

struct SpringLine {
    delay: DelayLine,
    delay_samples: f32,
    allpasses: [Allpass; DISPERSION_COUNT],
    damp: OnePole,
    highpass: OnePole,
    /// Seconds-per-pass relative to the matching left line, so both sides decay equally fast.
    loop_ratio: f32,
    feedback: f32,
}

impl SpringLine {
    fn new(sample_rate: f32, delay_ms: f32, spread: f32) -> Self {
        Self {
            delay: DelayLine::new(0.25, sample_rate),
            delay_samples: delay_ms * sample_rate / 1_000.0,
            allpasses: std::array::from_fn(|index| {
                let seconds = BASE_DISPERSION_MS[index] * (1.0 + spread) / 1_000.0;
                Allpass::new(seconds, sample_rate, 0.58)
            }),
            damp: OnePole::new(sample_rate, 6_000.0),
            highpass: OnePole::new(sample_rate, 90.0),
            loop_ratio: 1.0,
            feedback: 0.0,
        }
    }

    /// Delay plus the average delay of the dispersion chain, in milliseconds.
    fn loop_ms(delay_ms: f32, spread: f32) -> f32 {
        delay_ms + BASE_DISPERSION_MS.iter().sum::<f32>() * (1.0 + spread)
    }

    #[inline]
    fn set_cutoff(&mut self, sample_rate: f32, cutoff: f32) {
        self.damp.set_cutoff(sample_rate, cutoff);
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let delayed = self.delay.read(self.delay_samples);
        let mut dispersed = delayed;
        for allpass in &mut self.allpasses {
            dispersed = allpass.process(dispersed);
        }
        let damped = self.damp.process(dispersed);
        let feedback_signal = self.highpass.highpass(damped);
        let next = 2.0 * ((input + feedback_signal * self.feedback) * 0.5).tanh();
        self.delay
            .write(if next.abs() < 1.0e-20 { 0.0 } else { next });
        dispersed
    }

    fn clear(&mut self) {
        self.delay.clear();
        for allpass in &mut self.allpasses {
            allpass.clear();
        }
        self.damp.reset();
        self.highpass.reset();
    }
}

pub struct SpringReverb {
    left: [SpringLine; SPRING_COUNT],
    right: [SpringLine; SPRING_COUNT],
    decay: Smoothed,
    damping: Smoothed,
    tone: Smoothed,
    cached_tone: f32,
    cached_damping: f32,
    cached_feedback: f32,
    dc_left: OnePole,
    dc_right: OnePole,
    sample_rate: f32,
}

impl SpringReverb {
    pub fn new(sample_rate: f32) -> Self {
        let mut reverb = Self {
            left: std::array::from_fn(|index| {
                SpringLine::new(sample_rate, BASE_DELAYS_MS[index], index as f32 * 0.04)
            }),
            right: std::array::from_fn(|index| {
                let delay_ms = BASE_DELAYS_MS[index] * 1.11;
                let spread = 0.035 + index as f32 * 0.05;
                let mut line = SpringLine::new(sample_rate, delay_ms, spread);
                line.loop_ratio = SpringLine::loop_ms(delay_ms, spread)
                    / SpringLine::loop_ms(BASE_DELAYS_MS[index], index as f32 * 0.04);
                line
            }),
            decay: Smoothed::at_rate(0.7, 0.001, sample_rate),
            damping: Smoothed::at_rate(0.42, 0.001, sample_rate),
            tone: Smoothed::at_rate(0.5, 0.001, sample_rate),
            cached_tone: -1.0,
            cached_damping: -1.0,
            cached_feedback: -1.0,
            dc_left: OnePole::new(sample_rate, 55.0),
            dc_right: OnePole::new(sample_rate, 55.0),
            sample_rate,
        };
        reverb.update_tone_cutoffs(0.5, 0.42);
        reverb
    }

    #[inline]
    fn update_tone_cutoffs(&mut self, tone: f32, damping: f32) {
        self.cached_tone = tone;
        self.cached_damping = damping;
        let cutoff = DAMP_BASE_HZ * TONE_RATIO.powf(tone) * DAMPING_RATIO.powf(damping);
        for spring in &mut self.left {
            spring.set_cutoff(self.sample_rate, cutoff);
        }
        for spring in &mut self.right {
            spring.set_cutoff(self.sample_rate, cutoff);
        }
    }

    pub fn set_decay(&mut self, amount: f32) {
        self.decay.set(amount.clamp(0.0, 1.0));
    }

    pub fn set_damping(&mut self, amount: f32) {
        self.damping.set(amount.clamp(0.0, 1.0));
    }

    pub fn set_tone(&mut self, amount: f32) {
        self.tone.set(amount.clamp(0.0, 1.0));
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let decay = self.decay.next();
        let damping = self.damping.next();
        let tone = self.tone.next();
        let feedback = 0.46 + decay * 0.49;
        if (tone - self.cached_tone).abs() > 2.0e-3
            || (damping - self.cached_damping).abs() > 2.0e-3
        {
            self.update_tone_cutoffs(tone, damping);
        }
        if feedback != self.cached_feedback {
            self.cached_feedback = feedback;
            for spring in self.left.iter_mut().chain(&mut self.right) {
                spring.feedback = feedback.powf(spring.loop_ratio);
            }
        }
        let input_gain = 0.20;

        let mut left = 0.0;
        let mut right = 0.0;
        for spring in &mut self.left {
            left += spring.process(input[0] * input_gain);
        }
        for spring in &mut self.right {
            right += spring.process(input[1] * input_gain);
        }

        left = self.dc_left.highpass(left) * 0.55;
        right = self.dc_right.highpass(right) * 0.55;
        [left, right]
    }

    pub fn clear(&mut self) {
        for spring in &mut self.left {
            spring.clear();
        }
        for spring in &mut self.right {
            spring.clear();
        }
        self.dc_left.reset();
        self.dc_right.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn spring_rings_bounded_and_decays_the_same_at_both_rates() {
        {
            // Impulse rings and stays finite.
            let mut reverb = SpringReverb::new(48_000.0);
            reverb.set_decay(0.8);
            reverb.set_tone(0.6);
            let mut energy = 0.0;
            for index in 0..48_000 * 2 {
                let input = if index == 0 { 1.0 } else { 0.0 };
                let output = reverb.process([input, input]);
                assert!(output[0].is_finite() && output[1].is_finite());
                if index > 4_800 {
                    energy += output[0].abs() + output[1].abs();
                }
            }
            assert!(energy > 0.001, "spring reverb should ring out");
        }
        {
            // Decay time to minus 40 db agrees between rates.
            let cd = decay_seconds_to_minus_40_db(44_100.0);
            let full = decay_seconds_to_minus_40_db(48_000.0);
            let difference = (cd - full).abs() / full;
            assert!(
                difference < 0.05,
                "-40 dB decay differed by {:.2}%: 44.1k={cd:.4}s, 48k={full:.4}s",
                difference * 100.0
            );
        }
        {
            // Maximum decay with continuous input remains bounded.
            let mut reverb = SpringReverb::new(48_000.0);
            reverb.set_decay(1.0);
            reverb.set_tone(0.0);
            let mut peak = 0.0f32;
            for index in 0..48_000 * 4 {
                let input = (TAU * 110.0 * index as f32 / 48_000.0).sin() * 0.5;
                let output = reverb.process([input, input]);
                peak = peak.max(output[0].abs().max(output[1].abs()));
                assert!(output[0].is_finite() && output[1].is_finite());
            }
            assert!(peak < 4.0, "spring reverb ran away to {peak}");
        }
    }

    #[test]
    fn left_and_right_tanks_stay_balanced() {
        for damping in [0.0, 0.5, 1.0] {
            let mut reverb = SpringReverb::new(48_000.0);
            reverb.set_decay(0.9);
            reverb.set_damping(damping);
            let mut noise = 0x1234_5678u32;
            let mut energy = [0.0f64; 2];
            for index in 0..48_000 * 4 {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let x = if index < 48_000 {
                    (noise as f32 / u32::MAX as f32 - 0.5) * 0.5
                } else {
                    0.0
                };
                let out = reverb.process([x, x]);
                energy[0] += f64::from(out[0] * out[0]);
                energy[1] += f64::from(out[1] * out[1]);
            }
            let balance_db = 10.0 * (energy[1] / energy[0]).log10();
            assert!(
                balance_db.abs() < 2.0,
                "damping={damping}: right/left {balance_db:.2} dB"
            );
        }
    }

    fn decay_seconds_to_minus_40_db(sample_rate: f32) -> f64 {
        let mut reverb = SpringReverb::new(sample_rate);
        let window = ((sample_rate * 0.02) as usize).max(1);
        let frames = (sample_rate * 5.0) as usize;
        let mut windows = Vec::new();
        let mut sum = 0.0f64;
        let mut count = 0usize;
        for index in 0..frames {
            let input = if index == 0 { 1.0 } else { 0.0 };
            let out = reverb.process([input, input]);
            assert!(
                out[0].is_finite() && out[1].is_finite(),
                "rate={sample_rate}: non-finite spring output"
            );
            sum += f64::from(out[0]) * f64::from(out[0]) + f64::from(out[1]) * f64::from(out[1]);
            count += 1;
            if count == window {
                windows.push((sum / (2 * count) as f64).sqrt());
                sum = 0.0;
                count = 0;
            }
        }
        let peak_index = windows
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(index, _)| index)
            .unwrap();
        let peak = windows[peak_index];
        let dt = window as f64 / f64::from(sample_rate);
        let (mut n, mut sx, mut sy, mut sxx, mut sxy) = (0.0f64, 0.0, 0.0, 0.0, 0.0);
        for (index, &rms) in windows.iter().enumerate().skip(peak_index + 1) {
            if rms <= peak * 0.3 && rms >= peak * 0.002 {
                let x = index as f64 * dt;
                let y = rms.ln();
                n += 1.0;
                sx += x;
                sy += y;
                sxx += x * x;
                sxy += x * y;
            }
        }
        assert!(n > 5.0, "rate={sample_rate}: too few decay points");
        let slope = (n * sxy - sx * sy) / (n * sxx - sx * sx);
        assert!(slope < 0.0, "rate={sample_rate}: reverb is not decaying");
        -(100.0f64).ln() / slope
    }
}
