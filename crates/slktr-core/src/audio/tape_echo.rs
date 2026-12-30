//! Tape-style stereo delay with feedback damping and wow/flutter modulation.

#![allow(dead_code)]

use super::biquad::{OnePole, Smoothed};
use std::f32::consts::TAU;

/// Delay length for a tempo-synced division: quarter, dotted eighth, eighth.
pub fn division_seconds(bpm: f32, division: usize) -> f32 {
    let beat = 60.0 / bpm.clamp(40.0, 240.0);
    match division {
        0 => beat,
        1 => beat * 0.75,
        _ => beat * 0.5,
    }
}

/// Fixed-capacity delay line with fractional reads.
pub struct DelayLine {
    buffer: Box<[f32]>,
    write: usize,
}

impl DelayLine {
    pub fn new(max_seconds: f32, sample_rate: f32) -> Self {
        let requested = (max_seconds * sample_rate).ceil() as usize + 4;
        let size = requested.next_power_of_two();
        Self {
            buffer: vec![0.0; size].into_boxed_slice(),
            write: 0,
        }
    }

    #[inline]
    pub fn write(&mut self, sample: f32) {
        self.buffer[self.write] = sample;
        self.write = (self.write + 1) & (self.buffer.len() - 1);
    }

    /// Reads `delay` samples behind the write head using linear interpolation.
    #[inline]
    pub fn read(&self, delay: f32) -> f32 {
        let max = (self.buffer.len() - 2) as f32;
        let delay = delay.clamp(1.0, max);
        let position = self.write as f32 - delay;
        let position = if position < 0.0 {
            position + self.buffer.len() as f32
        } else {
            position
        };
        let index = position.floor() as usize & (self.buffer.len() - 1);
        let next = (index + 1) & (self.buffer.len() - 1);
        let frac = position.fract();
        self.buffer[index] * (1.0 - frac) + self.buffer[next] * frac
    }

    pub fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.write = 0;
    }
}

pub struct TapeEcho {
    left: DelayLine,
    right: DelayLine,
    damp_left: OnePole,
    damp_right: OnePole,
    highpass_left: OnePole,
    highpass_right: OnePole,
    time: Smoothed,
    feedback: Smoothed,
    tone: Smoothed,
    cached_tone: f32,
    modulation: Smoothed,
    saturation: Smoothed,
    ping_pong: Smoothed,
    phase: f32,
    sample_rate: f32,
}

#[inline]
fn tape_saturate(sample: f32, saturation: f32) -> f32 {
    // Unity small-signal slope keeps linear feedback decay predictable while
    // lowering the soft-clipping knee for warmer tape harmonics as saturation rises.
    let drive = 1.0 + saturation * 2.0;
    let clean = sample.tanh();
    let saturated = (sample * drive).tanh() / drive;
    clean + (saturated - clean) * (0.75 * saturation)
}

impl TapeEcho {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            left: DelayLine::new(2.5, sample_rate),
            right: DelayLine::new(2.5, sample_rate),
            damp_left: OnePole::new(sample_rate, 6_000.0),
            damp_right: OnePole::new(sample_rate, 6_000.0),
            highpass_left: OnePole::new(sample_rate, 80.0),
            highpass_right: OnePole::new(sample_rate, 80.0),
            time: Smoothed::at_rate(0.32, 0.0004, sample_rate),
            feedback: Smoothed::at_rate(0.55, 0.002, sample_rate),
            tone: Smoothed::at_rate(0.6, 0.002, sample_rate),
            cached_tone: -1.0,
            modulation: Smoothed::at_rate(0.15, 0.002, sample_rate),
            saturation: Smoothed::at_rate(0.25, 0.002, sample_rate),
            ping_pong: Smoothed::at_rate(0.0, 0.002, sample_rate),
            phase: 0.0,
            sample_rate,
        }
    }

    pub fn set_time(&mut self, seconds: f32) {
        self.time.set(seconds.clamp(0.02, 2.0));
    }

    pub fn set_feedback(&mut self, amount: f32) {
        self.feedback.set(amount.clamp(0.0, 1.05));
    }

    pub fn set_tone(&mut self, amount: f32) {
        self.tone.set(amount.clamp(0.0, 1.0));
    }

    pub fn set_modulation(&mut self, amount: f32) {
        self.modulation.set(amount.clamp(0.0, 1.0));
    }

    pub fn set_saturation(&mut self, amount: f32) {
        self.saturation.set(amount.clamp(0.0, 1.0));
    }

    pub fn set_ping_pong(&mut self, enabled: bool) {
        self.ping_pong.set(if enabled { 1.0 } else { 0.0 });
    }

    /// Processes one stereo frame, returning the delayed (wet) signal.
    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let time = self.time.next();
        let feedback = self.feedback.next();
        let tone = self.tone.next();
        let modulation = self.modulation.next();
        let saturation = self.saturation.next();
        let ping_pong = self.ping_pong.next();

        let (wow, flutter) = if modulation > 0.0 {
            self.phase += 0.31 / self.sample_rate;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            }
            (
                (TAU * self.phase).sin() * modulation * 0.0025 * self.sample_rate,
                (TAU * self.phase * 3.7).sin() * modulation * 0.0007 * self.sample_rate,
            )
        } else {
            (0.0, 0.0)
        };

        let base = time * self.sample_rate + wow + flutter;
        let right_delay = base * (1.0 + 0.006 * (1.0 - ping_pong));
        let delayed_left = self.left.read(base);
        let delayed_right = self.right.read(right_delay);

        if (tone - self.cached_tone).abs() > 1.0e-5 {
            self.cached_tone = tone;
            let cutoff = 900.0 + tone * 11_000.0;
            self.damp_left.set_cutoff(self.sample_rate, cutoff);
            self.damp_right.set_cutoff(self.sample_rate, cutoff);
        }

        let fed_left = self
            .highpass_left
            .highpass(self.damp_left.process(delayed_left));
        let fed_right = self
            .highpass_right
            .highpass(self.damp_right.process(delayed_right));

        let fb_left = fed_left + (fed_right - fed_left) * ping_pong;
        let fb_right = fed_right + (fed_left - fed_right) * ping_pong;

        let mono_in = (input[0] + input[1]) * 0.5;
        let in_left = input[0] + (mono_in - input[0]) * ping_pong;
        let in_right = input[1] * (1.0 - ping_pong);

        let sat_left = tape_saturate(fb_left * feedback, saturation);
        let sat_right = tape_saturate(fb_right * feedback, saturation);

        let next_left = 2.0 * ((in_left + sat_left) * 0.5).tanh();
        let next_right = 2.0 * ((in_right + sat_right) * 0.5).tanh();
        self.left.write(if next_left.abs() < 1.0e-20 {
            0.0
        } else {
            next_left
        });
        self.right.write(if next_right.abs() < 1.0e-20 {
            0.0
        } else {
            next_right
        });

        [delayed_left, delayed_right]
    }

    pub fn clear(&mut self) {
        self.left.clear();
        self.right.clear();
        self.damp_left.reset();
        self.damp_right.reset();
        self.highpass_left.reset();
        self.highpass_right.reset();
        self.phase = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_times_repeats_and_stays_bounded() {
        {
            // Delay line reads stay exact across the wrap.
            let mut line = DelayLine::new(0.01, 48_000.0);
            // Nearly twice the 512-sample buffer, so the write head has wrapped.
            for i in 0..1_000 {
                line.write(i as f32);
            }
            for delay in [1.0, 10.0, 10.5, 500.0, 500.5] {
                assert_eq!(line.read(delay), 1_000.0 - delay, "delay {delay}");
            }
        }
        {
            // First repeat lands at the set time at both rates.
            for rate in [44_100.0f32, 48_000.0] {
                let mut echo = TapeEcho::new(rate);
                echo.set_time(0.321);
                echo.set_feedback(0.0);
                echo.set_tone(0.5);
                echo.set_modulation(0.0);
                echo.set_saturation(0.0);
                echo.set_ping_pong(false);
                let settle = (rate as usize) * 2;
                for _ in 0..settle {
                    let _ = echo.process([0.0, 0.0]);
                }
                let impulse = 100usize;
                let total = impulse + (rate * 0.4) as usize;
                let mut peak = 0.0f32;
                let mut peak_at = 0usize;
                for index in 0..total {
                    let x = if index == impulse { 0.5 } else { 0.0 };
                    let out = echo.process([x, x]);
                    if index > impulse && out[0].abs() > peak {
                        peak = out[0].abs();
                        peak_at = index;
                    }
                }
                assert!(peak > 0.1, "rate={rate}: no first repeat found ({peak})");
                let seconds = (peak_at - impulse) as f64 / f64::from(rate);
                assert!(
                    (seconds - 0.321).abs() < 0.001,
                    "rate={rate}: first repeat at {seconds:.6} s instead of 0.321 s"
                );
            }
        }
        {
            // Maximum feedback self oscillates without blowing up.
            let mut echo = TapeEcho::new(48_000.0);
            echo.set_time(0.013);
            echo.set_feedback(1.05);
            echo.set_tone(1.0);
            echo.set_modulation(1.0);
            let mut peak = 0.0f32;
            let mut late_peak = 0.0f32;
            for index in 0..48_000 * 6 {
                let input = if index < 2_400 {
                    (TAU * 220.0 * index as f32 / 48_000.0).sin() * 0.4
                } else {
                    0.0
                };
                let output = echo.process([input, input]);
                assert!(output[0].is_finite() && output[1].is_finite());
                let level = output[0].abs().max(output[1].abs());
                peak = peak.max(level);
                if index >= 48_000 * 5 {
                    late_peak = late_peak.max(level);
                }
            }
            assert!(peak < 2.0, "maximum feedback ran away to {peak}");
            assert!(late_peak > 0.05, "the echo died away to {late_peak}");
        }
    }
}
