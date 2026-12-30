//! Tape-style stereo delay with feedback damping and wow/flutter modulation.

#![allow(dead_code)]

use super::biquad::{OnePole, Smoothed};
use std::f32::consts::{PI, TAU};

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

/// Feedback band-pass: the high-pass keeps repeats out of the club low end.
const FEEDBACK_HIGHPASS_HZ: f32 = 135.0;
/// Feedback low-pass corner at `tone` 0 and 1.
const TONE_MIN_HZ: f32 = 750.0;
const TONE_MAX_HZ: f32 = 5_500.0;
/// Removes the offset that asymmetric clipping creates.
const DC_BLOCK_HZ: f32 = 20.0;
/// Asymmetry of the clean and driven tape curves.
const CLEAN_BIAS: f32 = 0.06;
const DRIVEN_BIAS: f32 = 0.15;
/// The record stage is linear up to the knee and never exceeds the ceiling.
const RECORD_KNEE: f32 = 0.8;
const RECORD_CEILING: f32 = 1.15;
/// Length of the CLEAN mode crossfade between delay times.
const CROSSFADE_SECONDS: f32 = 0.030;
/// Wow and flutter oscillators: (rate in Hz, depth in seconds at full modulation).
const WOBBLE: [(f32, f32); 3] = [(0.42, 0.0018), (0.97, 0.0005), (5.3, 0.00006)];

pub struct TapeEcho {
    left: DelayLine,
    right: DelayLine,
    damp_left: OnePole,
    damp_right: OnePole,
    highpass_left: OnePole,
    highpass_right: OnePole,
    dc_left: OnePole,
    dc_right: OnePole,
    /// Gliding delay time for TAPE mode.
    time: Smoothed,
    /// Requested delay time in seconds.
    target_time: f32,
    /// CLEAN mode requested, and the engine currently in use. They differ only while a
    /// crossfade finishes.
    clean_requested: bool,
    clean_active: bool,
    /// CLEAN mode taps: the current delay, the incoming one and the fade between them.
    tap_time: f32,
    next_tap_time: f32,
    fade: f32,
    fade_step: f32,
    fading: bool,
    /// Feedback scale: 1 while enabled, 0 to drain a disabled echo.
    enabled_feedback: Smoothed,
    feedback: Smoothed,
    tone: Smoothed,
    cached_tone: f32,
    /// Restores the level the band-pass takes from the loop, so 100 % feedback sustains.
    makeup: f32,
    modulation: Smoothed,
    saturation: Smoothed,
    ping_pong: Smoothed,
    phases: [f32; 3],
    sample_rate: f32,
}

/// Soft clip with unity small-signal slope and unequal ceilings: `1 / (drive * (1 + bias))`
/// above zero and `1 / (drive * (1 - bias))` below.
#[inline]
fn soft_clip(sample: f32, drive: f32, bias: f32) -> f32 {
    let shaped = (sample * drive).tanh();
    shaped / (drive * (1.0 + shaped * bias))
}

#[inline]
fn tape_saturate(sample: f32, saturation: f32) -> f32 {
    // Unity small-signal slope keeps linear feedback decay predictable while
    // lowering the soft-clipping knee for warmer tape harmonics as saturation rises.
    let clean = soft_clip(sample, 1.0, CLEAN_BIAS);
    let driven = soft_clip(sample, 1.0 + saturation * 2.0, DRIVEN_BIAS);
    clean + (driven - clean) * (0.75 * saturation)
}

/// Safety ceiling for what goes onto the tape. Also flushes denormals and non-finite values.
#[inline]
fn record(sample: f32) -> f32 {
    let level = sample.abs();
    if !level.is_finite() || level < 1.0e-20 {
        0.0
    } else if level <= RECORD_KNEE {
        sample
    } else {
        let room = RECORD_CEILING - RECORD_KNEE;
        (RECORD_KNEE + room * ((level - RECORD_KNEE) / room).tanh()).copysign(sample)
    }
}

impl TapeEcho {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            left: DelayLine::new(2.5, sample_rate),
            right: DelayLine::new(2.5, sample_rate),
            damp_left: OnePole::new(sample_rate, TONE_MAX_HZ),
            damp_right: OnePole::new(sample_rate, TONE_MAX_HZ),
            highpass_left: OnePole::new(sample_rate, FEEDBACK_HIGHPASS_HZ),
            highpass_right: OnePole::new(sample_rate, FEEDBACK_HIGHPASS_HZ),
            dc_left: OnePole::new(sample_rate, DC_BLOCK_HZ),
            dc_right: OnePole::new(sample_rate, DC_BLOCK_HZ),
            time: Smoothed::at_rate(0.32, 0.0004, sample_rate),
            target_time: 0.32,
            clean_requested: false,
            clean_active: false,
            tap_time: 0.32,
            next_tap_time: 0.32,
            fade: 0.0,
            fade_step: 1.0 / (CROSSFADE_SECONDS * sample_rate),
            fading: false,
            enabled_feedback: Smoothed::at_rate(1.0, 0.002, sample_rate),
            feedback: Smoothed::at_rate(0.55, 0.002, sample_rate),
            tone: Smoothed::at_rate(0.6, 0.002, sample_rate),
            cached_tone: -1.0,
            makeup: 1.0,
            modulation: Smoothed::at_rate(0.15, 0.002, sample_rate),
            saturation: Smoothed::at_rate(0.25, 0.002, sample_rate),
            ping_pong: Smoothed::at_rate(0.0, 0.002, sample_rate),
            phases: [0.0; 3],
            sample_rate,
        }
    }

    pub fn set_time(&mut self, seconds: f32) {
        if seconds.is_finite() {
            self.target_time = seconds.clamp(0.02, 2.0);
            self.time.set(self.target_time);
        }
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

    /// `false` (TAPE) glides to a new delay time with a pitch warble. `true` (CLEAN) crossfades
    /// to it without changing pitch.
    pub fn set_clean_time_mode(&mut self, clean: bool) {
        self.clean_requested = clean;
    }

    /// A disabled echo stops feeding itself, so it cannot keep oscillating unheard.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled_feedback.set(if enabled { 1.0 } else { 0.0 });
    }

    /// The delay to read now: the old tap, the incoming tap and the mix between them.
    #[inline]
    fn taps(&mut self) -> (f32, f32, f32) {
        if self.clean_active != self.clean_requested && !self.fading {
            // Hand over at the delay now playing, so switching modes cannot click.
            if self.clean_requested {
                self.tap_time = self.time.current();
            } else {
                self.time.snap(self.tap_time);
                self.time.set(self.target_time);
            }
            self.clean_active = self.clean_requested;
        }

        if !self.clean_active {
            let time = self.time.next();
            return (time, time, 0.0);
        }

        // A change during a fade waits for it to finish, then starts the next one.
        if !self.fading && (self.target_time - self.tap_time).abs() > 1.0e-5 {
            self.next_tap_time = self.target_time;
            self.fade = 0.0;
            self.fading = true;
        }
        if !self.fading {
            return (self.tap_time, self.tap_time, 0.0);
        }

        let old = self.tap_time;
        self.fade = (self.fade + self.fade_step).min(1.0);
        let mix = 0.5 - 0.5 * (PI * self.fade).cos();
        if self.fade >= 1.0 {
            self.tap_time = self.next_tap_time;
            self.fading = false;
        }
        (old, self.next_tap_time, mix)
    }

    /// Delay offset in samples from wow and flutter.
    #[inline]
    fn wobble(&mut self, modulation: f32) -> f32 {
        if modulation <= 0.0 {
            return 0.0;
        }
        let mut offset = 0.0;
        for (phase, (rate, depth)) in self.phases.iter_mut().zip(WOBBLE) {
            *phase += rate / self.sample_rate;
            if *phase >= 1.0 {
                *phase -= 1.0;
            }
            offset += (TAU * *phase).sin() * depth;
        }
        offset * modulation * self.sample_rate
    }

    /// Processes one stereo frame, returning the delayed (wet) signal.
    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let input = input.map(|sample| if sample.is_finite() { sample } else { 0.0 });
        let (old_time, new_time, mix) = self.taps();
        let feedback = self.feedback.next() * self.enabled_feedback.next();
        let tone = self.tone.next();
        let modulation = self.modulation.next();
        let saturation = self.saturation.next();
        let ping_pong = self.ping_pong.next();

        let wobble = self.wobble(modulation);
        let right_scale = 1.0 + 0.006 * (1.0 - ping_pong);
        let base = old_time * self.sample_rate + wobble;
        let mut delayed_left = self.left.read(base);
        let mut delayed_right = self.right.read(base * right_scale);
        if mix > 0.0 {
            let base = new_time * self.sample_rate + wobble;
            delayed_left += (self.left.read(base) - delayed_left) * mix;
            delayed_right += (self.right.read(base * right_scale) - delayed_right) * mix;
        }

        if (tone - self.cached_tone).abs() > 1.0e-5 {
            self.cached_tone = tone;
            let cutoff = TONE_MIN_HZ * (TONE_MAX_HZ / TONE_MIN_HZ).powf(tone);
            self.damp_left.set_cutoff(self.sample_rate, cutoff);
            self.damp_right.set_cutoff(self.sample_rate, cutoff);
            self.makeup = 1.0 + FEEDBACK_HIGHPASS_HZ / cutoff;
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

        let gain = feedback * self.makeup;
        let sat_left = self
            .dc_left
            .highpass(tape_saturate(fb_left * gain, saturation));
        let sat_right = self
            .dc_right
            .highpass(tape_saturate(fb_right * gain, saturation));

        self.left.write(record(in_left + sat_left));
        self.right.write(record(in_right + sat_right));

        [delayed_left, delayed_right]
    }

    pub fn clear(&mut self) {
        self.left.clear();
        self.right.clear();
        self.damp_left.reset();
        self.damp_right.reset();
        self.highpass_left.reset();
        self.highpass_right.reset();
        self.dc_left.reset();
        self.dc_right.reset();
        // The lines are empty, so a pending CLEAN change can land at once.
        self.tap_time = self.target_time;
        self.fading = false;
        self.phases = [0.0; 3];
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
            assert!(
                peak <= RECORD_CEILING,
                "maximum feedback ran away to {peak}"
            );
            assert!(late_peak > 0.05, "the echo died away to {late_peak}");
        }
    }

    const SR: f32 = 48_000.0;

    fn sine(frame: usize, hz: f64, level: f32) -> f32 {
        // f64 phase stays exact over long runs.
        (std::f64::consts::TAU * hz * frame as f64 / f64::from(SR)).sin() as f32 * level
    }

    fn dry_echo(clean: bool, seconds: f32) -> TapeEcho {
        let mut echo = TapeEcho::new(SR);
        echo.set_clean_time_mode(clean);
        echo.set_time(seconds);
        echo.set_feedback(0.0);
        echo.set_modulation(0.0);
        echo.set_saturation(0.0);
        echo
    }

    #[test]
    fn time_changes_are_clean_or_tape_style() {
        for clean in [true, false] {
            let mut echo = dry_echo(clean, 0.04);
            let mut frame = 0usize;
            for _ in 0..48_000 {
                let x = sine(frame, 1_000.0, 0.5);
                let _ = echo.process([x, x]);
                frame += 1;
            }
            let mut previous = echo.process([sine(frame, 1_000.0, 0.5); 2])[0];
            frame += 1;
            let mut max_step = 0.0f32;
            for seconds in [0.6f32, 0.02, 0.8, 0.1607, 0.3214] {
                echo.set_time(seconds);
                let delay = (f64::from(seconds) * f64::from(SR)).round() as usize;
                let mut error = 0.0f32;
                for index in 0..24_000 {
                    let x = sine(frame, 1_000.0, 0.5);
                    let out = echo.process([x, x])[0];
                    assert!(out.is_finite() && out.abs() <= RECORD_CEILING);
                    max_step = max_step.max((out - previous).abs());
                    previous = out;
                    // 40 ms after the change.
                    if (1_920..2_400).contains(&index) {
                        // Fractional delays differ from the rounded one by under half a sample.
                        error = error.max((out - sine(frame - delay, 1_000.0, 0.5)).abs());
                    }
                    frame += 1;
                }
                if clean && seconds != 0.1607 && seconds != 0.3214 {
                    assert!(error < 0.01, "CLEAN still bending at {seconds} s: {error}");
                } else if !clean && seconds == 0.6 {
                    assert!(error > 0.05, "TAPE should still be gliding: {error}");
                }
            }
            if clean {
                assert!(max_step <= 0.2, "CLEAN time change clicked: {max_step}");
            }
        }
    }

    #[test]
    fn rapid_changes_and_mode_switches_do_not_click() {
        let mut echo = dry_echo(true, 0.3);
        let mut previous = 0.0f32;
        let mut max_step = 0.0f32;
        for frame in 0..96_000usize {
            if frame >= 48_000 && frame % 480 == 0 {
                let step = frame / 480;
                echo.set_time([0.04, 0.6, 0.02, 0.8][step % 4]);
                echo.set_clean_time_mode(step % 14 < 12);
            }
            let x = sine(frame, 100.0, 0.5);
            let out = echo.process([x, x])[0];
            assert!(out.is_finite());
            if frame >= 48_000 {
                max_step = max_step.max((out - previous).abs());
            }
            previous = out;
        }
        assert!(max_step <= 0.2, "click: {max_step}");
    }

    #[test]
    fn self_oscillation_converges_without_drift() {
        for feedback in [1.0f32, 1.05] {
            let mut echo = TapeEcho::new(SR);
            echo.set_time(0.05);
            echo.set_feedback(feedback);
            echo.set_tone(0.9);
            echo.set_modulation(0.0);
            echo.set_saturation(0.5);
            let (mut mid, mut late, mut sum) = (0.0f32, 0.0f32, 0.0f64);
            for frame in 0..48_000 * 14 {
                let x = if frame < 24_000 {
                    sine(frame, 860.0, 0.9)
                } else {
                    0.0
                };
                let out = echo.process([x, x])[0];
                assert!(out.is_finite() && out.abs() <= RECORD_CEILING);
                if (48_000 * 8..48_000 * 10).contains(&frame) {
                    mid = mid.max(out.abs());
                }
                if frame >= 48_000 * 12 {
                    late = late.max(out.abs());
                    sum += f64::from(out);
                }
            }
            assert!(
                late < mid * 1.2,
                "{feedback}: still growing {mid} -> {late}"
            );
            assert!((sum / 96_000.0).abs() < 0.002, "{feedback}: DC offset");
            if feedback > 1.0 {
                assert!(late > 0.05, "self oscillation died: {late}");
            }
        }
    }

    #[test]
    fn repeats_lose_sub_bass() {
        // Level of the fourth repeat relative to the first.
        let decay = |hz: f64| {
            let mut echo = dry_echo(true, 0.1);
            echo.set_feedback(0.8);
            for _ in 0..48_000 {
                let _ = echo.process([0.0, 0.0]);
            }
            let (mut first, mut fourth) = (0.0f32, 0.0f32);
            for frame in 0..24_000usize {
                let x = if frame < 3_840 {
                    let window = 0.5 - 0.5 * (TAU * frame as f32 / 3_840.0).cos();
                    sine(frame, hz, 0.5) * window
                } else {
                    0.0
                };
                let out = echo.process([x, x])[0].abs();
                match frame / 4_800 {
                    1 => first = first.max(out),
                    4 => fourth = fourth.max(out),
                    _ => {}
                }
            }
            fourth / first
        };
        let (sub, mid) = (decay(50.0), decay(1_000.0));
        assert!(sub < mid * 0.25, "50 Hz {sub} vs 1 kHz {mid}");
    }

    #[test]
    fn disabled_echo_drains_and_does_not_burst() {
        let mut echo = TapeEcho::new(SR);
        echo.set_time(0.05);
        echo.set_feedback(1.05);
        let run = |echo: &mut TapeEcho, frames: usize, burst: bool| {
            let mut peak = 0.0f32;
            for frame in 0..frames {
                let x = if burst && frame < 24_000 {
                    sine(frame, 860.0, 0.9)
                } else {
                    0.0
                };
                let out = echo.process([x, x])[0].abs();
                if frame >= frames - 24_000 {
                    peak = peak.max(out);
                }
            }
            peak
        };
        assert!(run(&mut echo, 96_000, true) > 0.05);
        echo.set_enabled(false);
        assert!(run(&mut echo, 144_000, false) < 1.0e-5);
        echo.set_enabled(true);
        assert!(run(&mut echo, 48_000, false) < 1.0e-4);
    }
}
