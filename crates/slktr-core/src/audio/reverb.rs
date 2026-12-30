//! A compact Freeverb-style stereo reverb (eight damped comb filters and four allpasses per
//! channel). The room size and damping controls are smoothed in the engine, not here.

#![allow(dead_code)]

use super::biquad::{Smoothed, coeff_at_rate};

const COMB_DELAYS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_DELAYS: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD: usize = 23;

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
        let next = input + self.filter * feedback;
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
        Self {
            combs_left,
            combs_right,
            allpass_left,
            allpass_right,
            size: Smoothed::at_rate(0.65, 0.001, sample_rate),
            damping: Smoothed::at_rate(0.4, 0.001, sample_rate),
            sample_rate,
        }
    }

    pub fn set_size(&mut self, amount: f32) {
        self.size.set(amount.clamp(0.0, 1.0));
    }

    pub fn set_damping(&mut self, amount: f32) {
        self.damping.set(amount.clamp(0.0, 1.0));
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        // Room size maps to comb feedback, keeping it below unity.
        let feedback = 0.70 + self.size.next() * 0.28;
        let damp = coeff_at_rate(0.05 + self.damping.next() * 0.85, self.sample_rate);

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

        [left, right]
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
