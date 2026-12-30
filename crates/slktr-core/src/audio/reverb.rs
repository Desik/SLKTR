//! A compact Freeverb-style stereo reverb (eight damped comb filters and four allpasses per
//! channel). Size, damping and tone are smoothed here. Each comb loop has a soft ceiling so long
//! washouts stay bounded, and each output has a tone low-pass and a DC blocker.

#![allow(dead_code)]

use super::biquad::{OnePole, Smoothed, coeff_at_rate};

const COMB_DELAYS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_DELAYS: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD: usize = 23;
/// Comb feedback at size 0, and the amount size 1 adds to it (kept below unity).
const FEEDBACK_MIN: f32 = 0.70;
const FEEDBACK_SPAN: f32 = 0.275;
/// Comb damping pole (at 44.1/48 kHz) at damping 0, and the amount damping 1 adds to it. The
/// floor keeps the brightest long tail from ringing metallically.
const DAMP_MIN: f32 = 0.12;
const DAMP_SPAN: f32 = 0.76;
/// Output tone low-pass: `TONE_MIN_HZ * TONE_RATIO^tone`, about 4.2 kHz at the default.
const TONE_MIN_HZ: f32 = 1_000.0;
const TONE_RATIO: f32 = 18.0;
const DC_BLOCK_HZ: f32 = 25.0;
/// Comb loop samples are untouched below the knee and never exceed the ceiling.
const COMB_KNEE: f32 = 0.5;
const COMB_CEILING: f32 = 1.0;

/// Linear below [`COMB_KNEE`], then bends smoothly (matching slope) towards [`COMB_CEILING`].
#[inline]
fn soft_ceiling(sample: f32) -> f32 {
    let magnitude = sample.abs();
    if magnitude <= COMB_KNEE {
        return sample;
    }
    let range = COMB_CEILING - COMB_KNEE;
    let over = (magnitude - COMB_KNEE) / range;
    (COMB_KNEE + range * over / (1.0 + over)).copysign(sample)
}

struct Comb {
    buffer: Box<[f32]>,
    index: usize,
    filter: f32,
    damp: f32,
}

impl Comb {
    fn new(length: usize, sample_rate: f32) -> Self {
        let length = ((length as f32) * sample_rate / 44_100.0).round() as usize;
        Self {
            buffer: vec![0.0; length.max(1)].into_boxed_slice(),
            index: 0,
            filter: 0.0,
            damp: 0.35,
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32) -> f32 {
        let output = self.buffer[self.index];
        let filter = output * (1.0 - self.damp) + self.filter * self.damp;
        self.filter = if filter.abs() < 1.0e-20 { 0.0 } else { filter };
        let next = soft_ceiling(input + self.filter * feedback);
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
        self.filter = 0.0;
    }
}

struct Allpass {
    buffer: Box<[f32]>,
    index: usize,
}

impl Allpass {
    fn new(length: usize, sample_rate: f32) -> Self {
        let length = ((length as f32) * sample_rate / 44_100.0).round() as usize;
        Self {
            buffer: vec![0.0; length.max(1)].into_boxed_slice(),
            index: 0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buffered = self.buffer[self.index];
        let output = -input + buffered;
        let next = input + buffered * 0.5;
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

pub struct Reverb {
    combs_left: Vec<Comb>,
    combs_right: Vec<Comb>,
    allpass_left: Vec<Allpass>,
    allpass_right: Vec<Allpass>,
    size: Smoothed,
    damping: Smoothed,
    tone: Smoothed,
    cached_tone: f32,
    /// The last damping pole and its value at this rate, so a settled knob skips `powf`.
    cached_pole: f32,
    cached_damp: f32,
    tone_left: OnePole,
    tone_right: OnePole,
    dc_left: OnePole,
    dc_right: OnePole,
    sample_rate: f32,
}

impl Reverb {
    pub fn new(sample_rate: f32) -> Self {
        let combs_left = COMB_DELAYS
            .iter()
            .map(|&length| Comb::new(length, sample_rate))
            .collect();
        let combs_right = COMB_DELAYS
            .iter()
            .map(|&length| Comb::new(length + STEREO_SPREAD, sample_rate))
            .collect();
        let allpass_left = ALLPASS_DELAYS
            .iter()
            .map(|&length| Allpass::new(length, sample_rate))
            .collect();
        let allpass_right = ALLPASS_DELAYS
            .iter()
            .map(|&length| Allpass::new(length + STEREO_SPREAD, sample_rate))
            .collect();
        let mut reverb = Self {
            combs_left,
            combs_right,
            allpass_left,
            allpass_right,
            size: Smoothed::at_rate(0.65, 0.001, sample_rate),
            damping: Smoothed::at_rate(0.4, 0.001, sample_rate),
            tone: Smoothed::at_rate(0.5, 0.001, sample_rate),
            cached_tone: -1.0,
            cached_pole: -1.0,
            cached_damp: 0.0,
            tone_left: OnePole::new(sample_rate, TONE_MIN_HZ),
            tone_right: OnePole::new(sample_rate, TONE_MIN_HZ),
            dc_left: OnePole::new(sample_rate, DC_BLOCK_HZ),
            dc_right: OnePole::new(sample_rate, DC_BLOCK_HZ),
            sample_rate,
        };
        reverb.update_tone_cutoff(0.5);
        reverb
    }

    #[inline]
    fn update_tone_cutoff(&mut self, tone: f32) {
        self.cached_tone = tone;
        let cutoff = TONE_MIN_HZ * TONE_RATIO.powf(tone);
        self.tone_left.set_cutoff(self.sample_rate, cutoff);
        self.tone_right.set_cutoff(self.sample_rate, cutoff);
    }

    pub fn set_size(&mut self, amount: f32) {
        self.size.set(amount.clamp(0.0, 1.0));
    }

    pub fn set_damping(&mut self, amount: f32) {
        self.damping.set(amount.clamp(0.0, 1.0));
    }

    /// Output brightness, from dark (0) to open (1).
    pub fn set_tone(&mut self, amount: f32) {
        self.tone.set(amount.clamp(0.0, 1.0));
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        // Room size maps to comb feedback, keeping it below unity.
        let feedback = FEEDBACK_MIN + self.size.next() * FEEDBACK_SPAN;
        // `damp` is a filter pole, so convert its complement to keep the same time constant.
        let pole = DAMP_MIN + self.damping.next() * DAMP_SPAN;
        if pole != self.cached_pole {
            self.cached_pole = pole;
            self.cached_damp = 1.0 - coeff_at_rate(1.0 - pole, self.sample_rate);
        }
        let damp = self.cached_damp;
        let tone = self.tone.next();
        if (tone - self.cached_tone).abs() > 2.0e-3 {
            self.update_tone_cutoff(tone);
        }

        let mut left = 0.0;
        let mut right = 0.0;
        let input_gain = 0.015;

        for comb in &mut self.combs_left {
            comb.damp = damp;
            left += comb.process(input[0] * input_gain, feedback);
        }
        for comb in &mut self.combs_right {
            comb.damp = damp;
            right += comb.process(input[1] * input_gain, feedback);
        }

        for allpass in &mut self.allpass_left {
            left = allpass.process(left);
        }
        for allpass in &mut self.allpass_right {
            right = allpass.process(right);
        }

        let left = self.tone_left.process(left);
        let right = self.tone_right.process(right);
        [self.dc_left.highpass(left), self.dc_right.highpass(right)]
    }

    pub fn clear(&mut self) {
        for comb in &mut self.combs_left {
            comb.clear();
        }
        for comb in &mut self.combs_right {
            comb.clear();
        }
        for allpass in &mut self.allpass_left {
            allpass.clear();
        }
        for allpass in &mut self.allpass_right {
            allpass.clear();
        }
        self.tone_left.reset();
        self.tone_right.reset();
        self.dc_left.reset();
        self.dc_right.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_tail_decays_the_same_at_both_rates() {
        {
            // Impulse produces a stereo tail.
            let mut reverb = Reverb::new(48_000.0);
            let mut energy = 0.0;
            for i in 0..48_000 {
                let input = if i == 0 { 1.0 } else { 0.0 };
                let out = reverb.process([input, input]);
                if i > 1_000 {
                    energy += out[0].abs() + out[1].abs();
                }
            }
            assert!(energy > 0.001, "reverb should ring out");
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
    }

    #[test]
    fn tone_shapes_brightness() {
        let level = |tone: f32| {
            let mut reverb = Reverb::new(48_000.0);
            reverb.set_tone(tone);
            let mut energy = 0.0f64;
            for index in 0..48_000 {
                let x = (std::f32::consts::TAU * 6_000.0 * index as f32 / 48_000.0).sin() * 0.5;
                let out = reverb.process([x, x]);
                if index > 24_000 {
                    energy += f64::from(out[0] * out[0] + out[1] * out[1]);
                }
            }
            energy.sqrt()
        };
        let (dark, bright) = (level(0.0), level(1.0));
        assert!(bright > dark * 3.0, "dark={dark}, bright={bright}");
    }

    #[test]
    fn maximum_washout_stays_bounded_without_dc() {
        for rate in [44_100.0f32, 48_000.0, 96_000.0] {
            let mut reverb = Reverb::new(rate);
            reverb.set_size(1.0);
            reverb.set_damping(0.0);
            reverb.set_tone(1.0);
            let frames = (rate * 6.0) as usize;
            let tail_start = (rate * 4.0) as usize;
            let mut peak = 0.0f32;
            let mut sum = [0.0f64; 2];
            for index in 0..frames {
                // Hot input with a constant offset, the worst case for build-up and drift.
                let x = (std::f32::consts::TAU * 110.0 * index as f32 / rate).sin() * 2.0 + 0.5;
                let out = reverb.process([x, x]);
                assert!(out[0].is_finite() && out[1].is_finite());
                peak = peak.max(out[0].abs().max(out[1].abs()));
                if index >= tail_start {
                    sum[0] += f64::from(out[0]);
                    sum[1] += f64::from(out[1]);
                }
            }
            // The last two seconds hold exactly 220 cycles, so the sine averages out.
            let count = (frames - tail_start) as f64;
            let dc = (sum[0] / count).abs().max((sum[1] / count).abs());
            assert!(peak < 8.0, "rate={rate}: washout ran away to {peak}");
            assert!(dc < 1.0e-3, "rate={rate}: DC offset {dc}");
        }
    }

    fn decay_seconds_to_minus_40_db(sample_rate: f32) -> f64 {
        let mut reverb = Reverb::new(sample_rate);
        let window = ((sample_rate * 0.02) as usize).max(1);
        let frames = (sample_rate * 3.0) as usize;
        let mut windows = Vec::new();
        let mut sum = 0.0f64;
        let mut count = 0usize;
        for index in 0..frames {
            let input = if index == 0 { 1.0 } else { 0.0 };
            let out = reverb.process([input, input]);
            assert!(
                out[0].is_finite() && out[1].is_finite(),
                "rate={sample_rate}: non-finite room reverb output"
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
        assert!(
            slope < 0.0,
            "rate={sample_rate}: room reverb is not decaying"
        );
        -(100.0f64).ln() / slope
    }
}
