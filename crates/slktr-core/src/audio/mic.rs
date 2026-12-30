//! Dedicated MC Mic Channel DSP strip: input gain, high-pass filter, 2-band vocal EQ, voice FX
//! (pitch shifter and megaphone filter), click-free mute/PTT gate, Talkover ducking envelope,
//! and post-fader FX sends.
//!
//! The only heap buffer is the pitch delay line, allocated in [`MicChannel::new`]; `process` and
//! the target setters never allocate or lock.

use super::biquad::{Biquad, Smoothed, coeff_for_seconds};
use crate::params::{GAIN_MIN_DB, ParamId, ParamStore};
use std::f32::consts::{FRAC_1_SQRT_2, PI};

pub const MIC_HPF_MIN_HZ: f32 = 20.0;
pub const MIC_HPF_MAX_HZ: f32 = 300.0;
const MIC_EQ_LOW_HZ: f32 = 180.0;
const MIC_EQ_HIGH_HZ: f32 = 4_500.0;
/// Click-free mute / PTT gate ramp (~5 ms).
const MIC_GATE_RAMP_SECONDS: f32 = 0.005;
/// Click-free HPF engage crossfade (~4 ms).
const MIC_HPF_FADE_SECONDS: f32 = 0.004;
/// Talkover detector & gain-smoothing ballistics. The hold bridges the gaps between words, so
/// the music does not pump while the MC speaks.
const TALKOVER_DETECT_ATTACK_SECONDS: f32 = 0.005;
const TALKOVER_DETECT_RELEASE_SECONDS: f32 = 0.100;
const TALKOVER_HOLD_SECONDS: f32 = 0.300;
const TALKOVER_DUCK_ATTACK_SECONDS: f32 = 0.020;
const TALKOVER_DUCK_RELEASE_SECONDS: f32 = 0.350;

/// Pitch shifter grain: the span each of the two delay taps sweeps.
const PITCH_WINDOW_SECONDS: f32 = 0.040;
/// Shortest tap delay, so cubic interpolation never reads ahead of the write head.
const PITCH_MIN_DELAY_FRAMES: f32 = 2.0;
/// One-pole time constant of the pitch glide.
const PITCH_GLIDE_SECONDS: f32 = 0.015;
/// Pitch settings closer to zero than this bypass the shifter.
const PITCH_BYPASS_ST: f32 = 0.01;
const PITCH_MAX_ST: f32 = 12.0;
/// Linear wet/dry ramp of both voice effects.
const VOICE_FX_RAMP_SECONDS: f32 = 0.010;
/// Megaphone band-pass edges, drive into `tanh`, and level trim.
const VOICE_HPF_HZ: f32 = 400.0;
const VOICE_LPF_HZ: f32 = 3_200.0;
const VOICE_DRIVE: f32 = 2.0;
const VOICE_MAKEUP: f32 = 1.4;

/// Per-frame output from [`MicChannel::process`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MicOutput {
    /// Post-fader, post-HPF, post-EQ, post-mute/PTT direct Mic signal.
    pub dry: [f32; 2],
    /// Post-fader, post-mute send to Tape Echo.
    pub echo_send: [f32; 2],
    /// Post-fader, post-mute send to Spring/Room Reverb.
    pub reverb_send: [f32; 2],
    /// Linear gain (`<= 1.0`) to apply to Music Dry (Decks A/B + Sampler).
    pub talkover_gain: f32,
    /// Instantaneous post-gate peak magnitude for metering.
    pub peak: f32,
    /// Current talkover attenuation in dB (`>= 0.0`, `0.0` when idle).
    pub duck_db: f32,
}

/// Pure-Rust, allocation-free Mic Channel strip.
pub struct MicChannel {
    sample_rate: f32,
    gain: Smoothed,
    hpf: [Biquad; 2],
    hpf_hz: f32,
    hpf_active: bool,
    hpf_wet: f32,
    hpf_fade_step: f32,
    eq_low: [Biquad; 2],
    eq_high: [Biquad; 2],
    eq_low_db: f32,
    eq_high_db: f32,
    gate_target: f32,
    gate_gain: f32,
    gate_step: f32,
    echo_send: Smoothed,
    reverb_send: Smoothed,
    talkover_enabled: bool,
    talkover_depth_gain: Smoothed,
    talkover_threshold: f32,
    talkover_env: f32,
    talkover_hold_frames: usize,
    talkover_hold_remaining: usize,
    talkover_gain: f32,
    detect_attack: f32,
    detect_release: f32,
    duck_attack: f32,
    duck_release: f32,
    pitch: PitchShifter,
    voice: VoiceFilter,
}

impl MicChannel {
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = sample_rate.max(8_000.0);
        let hpf_default = clamp_mic_hpf_hz(ParamId::MIC_HPF_HZ.spec().default);
        let hpf_active = hpf_default >= MIC_HPF_MIN_HZ;
        let hpf = if hpf_active {
            [
                Biquad::highpass(sample_rate, hpf_default, FRAC_1_SQRT_2),
                Biquad::highpass(sample_rate, hpf_default, FRAC_1_SQRT_2),
            ]
        } else {
            [Biquad::identity(), Biquad::identity()]
        };
        let depth_default = db_to_gain(ParamId::MIC_TALKOVER_DEPTH_DB.spec().default);
        let threshold_default = db_to_gain(ParamId::MIC_TALKOVER_THRESHOLD_DB.spec().default);
        Self {
            sample_rate,
            gain: Smoothed::at_rate(1.0, 0.002, sample_rate),
            hpf,
            hpf_hz: hpf_default,
            hpf_active,
            hpf_wet: if hpf_active { 1.0 } else { 0.0 },
            hpf_fade_step: 1.0 / (MIC_HPF_FADE_SECONDS * sample_rate).max(1.0),
            eq_low: [Biquad::identity(), Biquad::identity()],
            eq_high: [Biquad::identity(), Biquad::identity()],
            eq_low_db: 0.0,
            eq_high_db: 0.0,
            gate_target: 0.0,
            gate_gain: 0.0,
            gate_step: 1.0 / (MIC_GATE_RAMP_SECONDS * sample_rate).max(1.0),
            echo_send: Smoothed::at_rate(0.0, 0.002, sample_rate),
            reverb_send: Smoothed::at_rate(0.0, 0.002, sample_rate),
            talkover_enabled: false,
            talkover_depth_gain: Smoothed::at_rate(depth_default, 0.002, sample_rate),
            talkover_threshold: threshold_default,
            talkover_env: 0.0,
            talkover_hold_frames: (TALKOVER_HOLD_SECONDS * sample_rate).round().max(1.0) as usize,
            talkover_hold_remaining: 0,
            talkover_gain: 1.0,
            detect_attack: coeff_for_seconds(TALKOVER_DETECT_ATTACK_SECONDS, sample_rate),
            detect_release: coeff_for_seconds(TALKOVER_DETECT_RELEASE_SECONDS, sample_rate),
            duck_attack: coeff_for_seconds(TALKOVER_DUCK_ATTACK_SECONDS, sample_rate),
            duck_release: coeff_for_seconds(TALKOVER_DUCK_RELEASE_SECONDS, sample_rate),
            pitch: PitchShifter::new(sample_rate),
            voice: VoiceFilter::new(sample_rate),
        }
    }

    /// Sets the voice effect targets: pitch in semitones (`-12..=12`, `0` = dry) and megaphone
    /// filter amount (`0..=1`). Both change click-free inside `process`.
    pub fn set_voice_fx(&mut self, pitch_st: f32, voice_filter: f32) {
        self.pitch.set_target(pitch_st);
        self.voice.set_target(voice_filter);
    }

    /// Refreshes all smoothed targets and filter coefficients once per render block.
    pub fn set_targets(&mut self, params: &ParamStore, ptt_held: bool) {
        let enabled = params.get_bool(ParamId::MIC_ENABLED);
        let muted = params.get_bool(ParamId::MIC_MUTE);
        // When MIC_ENABLED is false, Mic is always silent. When enabled, it passes audio
        // whenever unmuted or while Push-to-Talk is held.
        let gate_open = enabled && (!muted || ptt_held);
        self.gate_target = if gate_open { 1.0 } else { 0.0 };

        let gain_db = params.get(ParamId::MIC_GAIN_DB);
        self.gain.set(fader_db_to_gain(gain_db));

        let hpf_hz = clamp_mic_hpf_hz(params.get(ParamId::MIC_HPF_HZ));
        if hpf_hz <= 0.0 {
            if self.hpf_active {
                self.hpf[0].reset();
                self.hpf[1].reset();
                self.hpf_active = false;
                self.hpf_hz = 0.0;
                self.hpf_wet = 0.0;
            }
        } else if !self.hpf_active {
            self.hpf[0] = Biquad::highpass(self.sample_rate, hpf_hz, FRAC_1_SQRT_2);
            self.hpf[1] = Biquad::highpass(self.sample_rate, hpf_hz, FRAC_1_SQRT_2);
            self.hpf_active = true;
            self.hpf_hz = hpf_hz;
            self.hpf_wet = 0.0;
        } else if (hpf_hz - self.hpf_hz).abs() > 0.01 {
            self.hpf[0].set_highpass(self.sample_rate, hpf_hz, FRAC_1_SQRT_2);
            self.hpf[1].set_highpass(self.sample_rate, hpf_hz, FRAC_1_SQRT_2);
            self.hpf_hz = hpf_hz;
        }

        let eq_low_db = params.get(ParamId::MIC_EQ_LOW_DB);
        if (eq_low_db - self.eq_low_db).abs() > 0.01 {
            self.eq_low_db = eq_low_db;
            if eq_low_db.abs() <= 0.01 {
                self.eq_low[0].set_low_shelf(self.sample_rate, MIC_EQ_LOW_HZ, 0.0);
                self.eq_low[1].set_low_shelf(self.sample_rate, MIC_EQ_LOW_HZ, 0.0);
            } else {
                self.eq_low[0].set_low_shelf(self.sample_rate, MIC_EQ_LOW_HZ, eq_low_db);
                self.eq_low[1].set_low_shelf(self.sample_rate, MIC_EQ_LOW_HZ, eq_low_db);
            }
        }

        let eq_high_db = params.get(ParamId::MIC_EQ_HIGH_DB);
        if (eq_high_db - self.eq_high_db).abs() > 0.01 {
            self.eq_high_db = eq_high_db;
            if eq_high_db.abs() <= 0.01 {
                self.eq_high[0].set_high_shelf(self.sample_rate, MIC_EQ_HIGH_HZ, 0.0);
                self.eq_high[1].set_high_shelf(self.sample_rate, MIC_EQ_HIGH_HZ, 0.0);
            } else {
                self.eq_high[0].set_high_shelf(self.sample_rate, MIC_EQ_HIGH_HZ, eq_high_db);
                self.eq_high[1].set_high_shelf(self.sample_rate, MIC_EQ_HIGH_HZ, eq_high_db);
            }
        }

        self.echo_send.set(params.get(ParamId::MIC_ECHO_SEND));
        self.reverb_send.set(params.get(ParamId::MIC_REVERB_SEND));

        self.talkover_enabled = params.get_bool(ParamId::MIC_TALKOVER_ENABLED);
        let depth_db = params.get(ParamId::MIC_TALKOVER_DEPTH_DB).clamp(-24.0, 0.0);
        self.talkover_depth_gain.set(db_to_gain(depth_db));
        let threshold_db = params
            .get(ParamId::MIC_TALKOVER_THRESHOLD_DB)
            .clamp(-48.0, -6.0);
        self.talkover_threshold = db_to_gain(threshold_db);

        self.set_voice_fx(
            params.get(ParamId::MIC_PITCH_ST),
            params.get(ParamId::MIC_VOICE_FILTER),
        );
    }

    /// Resets filter memories and envelopes to silence without allocating.
    pub fn reset(&mut self) {
        self.hpf[0].reset();
        self.hpf[1].reset();
        self.eq_low[0].reset();
        self.eq_low[1].reset();
        self.eq_high[0].reset();
        self.eq_high[1].reset();
        self.gate_gain = 0.0;
        self.talkover_env = 0.0;
        self.talkover_hold_remaining = 0;
        self.talkover_gain = 1.0;
        self.pitch.reset();
        self.voice.reset();
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> MicOutput {
        let in_l = sanitize(input[0]);
        let in_r = sanitize(input[1]);

        let gain = self.gain.next();
        let gained = [in_l * gain, in_r * gain];

        // 12 dB/oct Butterworth HPF with click-free engage fade.
        let hp = if self.hpf_active {
            let wet_l = sanitize(self.hpf[0].process(gained[0]));
            let wet_r = sanitize(self.hpf[1].process(gained[1]));
            if self.hpf_wet >= 1.0 {
                [wet_l, wet_r]
            } else {
                self.hpf_wet = (self.hpf_wet + self.hpf_fade_step).min(1.0);
                [
                    gained[0] + (wet_l - gained[0]) * self.hpf_wet,
                    gained[1] + (wet_r - gained[1]) * self.hpf_wet,
                ]
            }
        } else {
            gained
        };

        // 2-band vocal shelf EQ.
        let eq_l = sanitize(self.eq_high[0].process(self.eq_low[0].process(hp[0])));
        let eq_r = sanitize(self.eq_high[1].process(self.eq_low[1].process(hp[1])));

        // Voice FX run before the gate and the sends, so Echo and Reverb get the same voice.
        let voiced = self.voice.process(self.pitch.process([eq_l, eq_r]));

        // Linear ~5 ms click-free mute / enable / PTT gate ramp.
        if self.gate_gain < self.gate_target {
            self.gate_gain = (self.gate_gain + self.gate_step).min(self.gate_target);
        } else if self.gate_gain > self.gate_target {
            self.gate_gain = (self.gate_gain - self.gate_step).max(self.gate_target);
        }

        let dry = [
            sanitize(voiced[0] * self.gate_gain),
            sanitize(voiced[1] * self.gate_gain),
        ];
        let peak = dry[0].abs().max(dry[1].abs());

        // Talkover envelope follower reads post-HPF, post-EQ, post-gate Mic level, without the
        // voice FX, so their level changes and pitch artefacts never move the ducking.
        let detect = sanitize(eq_l.abs().max(eq_r.abs()) * self.gate_gain);
        let env_coeff = if detect > self.talkover_env {
            self.detect_attack
        } else {
            self.detect_release
        };
        let env = self.talkover_env + env_coeff * (detect - self.talkover_env);
        self.talkover_env = if env < 1.0e-20 { 0.0 } else { env };

        let depth_gain = self.talkover_depth_gain.next();
        let target_duck = if self.talkover_enabled {
            if self.talkover_env >= self.talkover_threshold {
                self.talkover_hold_remaining = self.talkover_hold_frames;
                depth_gain
            } else if self.talkover_hold_remaining > 0 {
                self.talkover_hold_remaining -= 1;
                depth_gain
            } else {
                1.0
            }
        } else {
            self.talkover_hold_remaining = 0;
            1.0
        };

        let duck_coeff = if target_duck < self.talkover_gain {
            self.duck_attack
        } else {
            self.duck_release
        };
        let next_gain = self.talkover_gain + duck_coeff * (target_duck - self.talkover_gain);
        // Snap when the remaining step underflows f32 ULP near 1.0 (notably at 44.1-96 kHz),
        // so talkover always recovers to exact unity instead of stalling ~0.0003-0.0007 short.
        self.talkover_gain = if next_gain == self.talkover_gain
            || ((1.0 - next_gain).abs() < 1.0e-6 && target_duck >= 1.0)
        {
            target_duck
        } else {
            next_gain
        };
        let duck_db = if self.talkover_gain < 0.999_9 {
            -20.0 * self.talkover_gain.max(1.0e-6).log10()
        } else {
            0.0
        };

        // Post-fader, post-mute FX sends.
        let echo_gain = self.echo_send.next();
        let reverb_gain = self.reverb_send.next();
        let echo_send = [sanitize(dry[0] * echo_gain), sanitize(dry[1] * echo_gain)];
        let reverb_send = [
            sanitize(dry[0] * reverb_gain),
            sanitize(dry[1] * reverb_gain),
        ];

        MicOutput {
            dry,
            echo_send,
            reverb_send,
            talkover_gain: self.talkover_gain,
            peak,
            duck_db,
        }
    }
}

/// Moves `value` towards `target` by at most `step`.
#[inline]
fn ramp(value: f32, target: f32, step: f32) -> f32 {
    if value < target {
        (value + step).min(target)
    } else {
        (value - step).max(target)
    }
}

/// Dual-tap delay-line pitch shifter. Two taps sweep one grain window, half a window apart, and
/// crossfade with `sin^2` gains (which always sum to one), so each tap jumps only while silent.
struct PitchShifter {
    /// Stereo delay line; its length is a power of two.
    line: Vec<[f32; 2]>,
    write: usize,
    window: f32,
    phase: f32,
    target_st: f32,
    current_st: f32,
    ratio: f32,
    glide: f32,
    mix: f32,
    mix_step: f32,
}

impl PitchShifter {
    fn new(sample_rate: f32) -> Self {
        let window = (PITCH_WINDOW_SECONDS * sample_rate).round();
        let len = (window as usize + 8).next_power_of_two();
        Self {
            line: vec![[0.0; 2]; len],
            write: 0,
            window,
            phase: 0.0,
            target_st: 0.0,
            current_st: 0.0,
            ratio: 1.0,
            glide: coeff_for_seconds(PITCH_GLIDE_SECONDS, sample_rate),
            mix: 0.0,
            mix_step: 1.0 / (VOICE_FX_RAMP_SECONDS * sample_rate).max(1.0),
        }
    }

    fn set_target(&mut self, semitones: f32) {
        self.target_st = if semitones.is_finite() && semitones.abs() >= PITCH_BYPASS_ST {
            semitones.clamp(-PITCH_MAX_ST, PITCH_MAX_ST)
        } else {
            0.0
        };
    }

    fn reset(&mut self) {
        self.line.fill([0.0; 2]);
        self.bypass();
        self.mix = 0.0;
    }

    fn bypass(&mut self) {
        self.current_st = 0.0;
        self.ratio = 1.0;
        self.phase = 0.0;
    }

    #[inline]
    fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let mask = self.line.len() - 1;
        self.write = (self.write + 1) & mask;
        self.line[self.write] = input;

        let engaged = self.target_st != 0.0;
        self.mix = ramp(self.mix, if engaged { 1.0 } else { 0.0 }, self.mix_step);
        if self.mix <= 0.0 {
            self.bypass();
            return input;
        }

        if self.current_st != self.target_st {
            let next = self.current_st + self.glide * (self.target_st - self.current_st);
            self.current_st = if (self.target_st - next).abs() < 1.0e-3 {
                self.target_st
            } else {
                next
            };
            self.ratio = (self.current_st / 12.0).exp2();
        }
        // A delay that shrinks by `ratio - 1` frames per frame reads at `ratio` speed.
        self.phase += (1.0 - self.ratio) / self.window;
        self.phase -= self.phase.floor();
        let other = (self.phase + 0.5).fract();
        let gain = (PI * self.phase).sin().powi(2);

        let a = self.tap(PITCH_MIN_DELAY_FRAMES + self.phase * self.window);
        let b = self.tap(PITCH_MIN_DELAY_FRAMES + other * self.window);
        std::array::from_fn(|ch| {
            let wet = a[ch] * gain + b[ch] * (1.0 - gain);
            sanitize(input[ch] + (wet - input[ch]) * self.mix)
        })
    }

    /// Cubic (Catmull-Rom) read `delay` frames behind the write head.
    #[inline]
    fn tap(&self, delay: f32) -> [f32; 2] {
        let mask = self.line.len() - 1;
        let whole = delay as usize;
        let t = delay - whole as f32;
        let newest = self.write.wrapping_sub(whole - 1);
        let p: [[f32; 2]; 4] = std::array::from_fn(|i| self.line[newest.wrapping_sub(i) & mask]);
        std::array::from_fn(|ch| {
            let [p0, p1, p2, p3] = [p[0][ch], p[1][ch], p[2][ch], p[3][ch]];
            let c1 = 0.5 * (p2 - p0);
            let c2 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
            let c3 = 0.5 * (p3 - p0) + 1.5 * (p1 - p2);
            ((c3 * t + c2) * t + c1) * t + p1
        })
    }
}

/// Megaphone / radio voice: Butterworth high-pass, `tanh` drive, Butterworth low-pass. The
/// low-pass comes last so it also softens the drive harmonics.
struct VoiceFilter {
    hpf: [Biquad; 2],
    lpf: [Biquad; 2],
    target: f32,
    mix: f32,
    mix_step: f32,
}

impl VoiceFilter {
    fn new(sample_rate: f32) -> Self {
        Self {
            hpf: [Biquad::highpass(sample_rate, VOICE_HPF_HZ, FRAC_1_SQRT_2); 2],
            lpf: [Biquad::lowpass(sample_rate, VOICE_LPF_HZ, FRAC_1_SQRT_2); 2],
            target: 0.0,
            mix: 0.0,
            mix_step: 1.0 / (VOICE_FX_RAMP_SECONDS * sample_rate).max(1.0),
        }
    }

    fn set_target(&mut self, amount: f32) {
        self.target = if amount.is_finite() {
            amount.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    fn reset(&mut self) {
        self.clear_filters();
        self.mix = 0.0;
    }

    fn clear_filters(&mut self) {
        for filter in self.hpf.iter_mut().chain(&mut self.lpf) {
            filter.reset();
        }
    }

    #[inline]
    fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let was_idle = self.mix <= 0.0;
        self.mix = ramp(self.mix, self.target, self.mix_step);
        if self.mix <= 0.0 {
            if !was_idle {
                self.clear_filters();
            }
            return input;
        }
        std::array::from_fn(|ch| {
            let band = self.hpf[ch].process(input[ch]);
            let driven = (band * VOICE_DRIVE).tanh() * (VOICE_MAKEUP / VOICE_DRIVE);
            let wet = sanitize(self.lpf[ch].process(driven));
            sanitize(input[ch] + (wet - input[ch]) * self.mix)
        })
    }
}

/// Clamps Mic HPF frequency: non-finite or `< 20 Hz` means `0.0` (OFF); otherwise `20..=300 Hz`.
#[inline]
pub fn clamp_mic_hpf_hz(hz: f32) -> f32 {
    if !hz.is_finite() || hz < MIC_HPF_MIN_HZ {
        0.0
    } else {
        hz.min(MIC_HPF_MAX_HZ)
    }
}

#[inline]
fn sanitize(sample: f32) -> f32 {
    if sample.is_finite() && sample.abs() >= 1.0e-20 {
        sample
    } else {
        0.0
    }
}

#[inline]
fn db_to_gain(db: f32) -> f32 {
    10.0f32.powf(db / 20.0)
}

#[inline]
fn fader_db_to_gain(db: f32) -> f32 {
    if db <= GAIN_MIN_DB + 0.05 {
        0.0
    } else {
        db_to_gain(db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const RATE: f32 = 48_000.0;

    fn sine_rms(mic: &mut MicChannel, freq_hz: f32, amp: f32, frames: usize) -> f32 {
        let mut sum_sq = 0.0f64;
        let skip = frames / 2;
        for i in 0..frames {
            let s = (TAU * freq_hz * i as f32 / RATE).sin() * amp;
            let out = mic.process([s, s]);
            if i >= skip {
                sum_sq += f64::from(out.dry[0]) * f64::from(out.dry[0]);
            }
        }
        (sum_sq / (frames - skip) as f64).sqrt() as f32
    }

    #[test]
    fn mic_gating_eq_and_talkover() {
        {
            // Mic is silent when disabled or muted and ptt overrides mute.
            let params = ParamStore::new();
            let mut mic = MicChannel::new(RATE);
            params.set(ParamId::MIC_HPF_HZ, 0.0);
            params.set(ParamId::MIC_ECHO_SEND, 0.5);
            params.set(ParamId::MIC_REVERB_SEND, 0.5);

            // Disabled (even with PTT held): dry and FX sends stay silent.
            params.set_bool(ParamId::MIC_ENABLED, false);
            mic.set_targets(&params, true);
            for _ in 0..1024 {
                let out = mic.process([0.5, 0.5]);
                assert_eq!(out.dry, [0.0, 0.0]);
                assert_eq!(out.echo_send, [0.0, 0.0]);
                assert_eq!(out.reverb_send, [0.0, 0.0]);
            }

            // Enabled and unmuted: passes audio and FX sends.
            params.set_bool(ParamId::MIC_ENABLED, true);
            params.set_bool(ParamId::MIC_MUTE, false);
            mic.set_targets(&params, false);
            let mut last = MicOutput::default();
            for _ in 0..1024 {
                last = mic.process([0.4, 0.4]);
            }
            assert!((last.dry[0] - 0.4).abs() < 0.01, "dry={}", last.dry[0]);
            assert!(
                (last.echo_send[0] - 0.2).abs() < 0.02,
                "echo={}",
                last.echo_send[0]
            );
            assert!(
                (last.reverb_send[0] - 0.2).abs() < 0.02,
                "verb={}",
                last.reverb_send[0]
            );

            // Muted without PTT: ramps click-free to zero and gates FX sends.
            params.set_bool(ParamId::MIC_MUTE, true);
            mic.set_targets(&params, false);
            let mut max_step = 0.0f32;
            let mut prev = last.dry[0];
            for _ in 0..1024 {
                last = mic.process([0.4, 0.4]);
                max_step = max_step.max((last.dry[0] - prev).abs());
                prev = last.dry[0];
            }
            assert!(
                max_step < 0.01,
                "mute ramp must be click-free, max_step={max_step}"
            );
            assert_eq!(last.dry, [0.0, 0.0]);
            assert_eq!(last.echo_send, [0.0, 0.0]);
            assert_eq!(last.reverb_send, [0.0, 0.0]);

            // Muted WITH PTT held: opens click-free and passes audio + sends.
            mic.set_targets(&params, true);
            for _ in 0..1024 {
                last = mic.process([0.4, 0.4]);
            }
            assert!((last.dry[0] - 0.4).abs() < 0.01, "ptt dry={}", last.dry[0]);
            assert!((last.echo_send[0] - 0.2).abs() < 0.02);
        }
        {
            // Mic hpf and two band eq shape frequency response.
            let params = ParamStore::new();
            params.set_bool(ParamId::MIC_ENABLED, true);
            params.set(ParamId::MIC_HPF_HZ, 0.0);

            // Flat baseline at 40 Hz and 8 kHz.
            let mut flat = MicChannel::new(RATE);
            flat.set_targets(&params, false);
            let base_40 = sine_rms(&mut flat, 40.0, 0.5, 16_000);
            let base_8k = sine_rms(&mut flat, 8_000.0, 0.5, 16_000);

            // HPF at 250 Hz strongly attenuates 40 Hz while preserving 8 kHz.
            params.set(ParamId::MIC_HPF_HZ, 250.0);
            let mut hpf = MicChannel::new(RATE);
            hpf.set_targets(&params, false);
            let cut_40 = sine_rms(&mut hpf, 40.0, 0.5, 16_000);
            let pass_8k = sine_rms(&mut hpf, 8_000.0, 0.5, 16_000);
            assert!(
                cut_40 < base_40 * 0.1,
                "250 Hz HPF should cut 40 Hz: base={base_40}, cut={cut_40}"
            );
            assert!(
                (pass_8k - base_8k).abs() < 0.02,
                "250 Hz HPF should pass 8 kHz: base={base_8k}, pass={pass_8k}"
            );

            // 2-band EQ: low shelf cut (-12 dB) cuts 60 Hz, high shelf boost (+6 dB) boosts 8 kHz.
            params.set(ParamId::MIC_HPF_HZ, 0.0);
            params.set(ParamId::MIC_EQ_LOW_DB, -12.0);
            params.set(ParamId::MIC_EQ_HIGH_DB, 6.0);
            let mut eq = MicChannel::new(RATE);
            eq.set_targets(&params, false);
            let eq_60 = sine_rms(&mut eq, 60.0, 0.25, 16_000);
            let eq_8k = sine_rms(&mut eq, 8_000.0, 0.25, 16_000);
            let ref_rms = 0.25 / std::f32::consts::SQRT_2;
            assert!(
                eq_60 < ref_rms * 0.35,
                "low shelf -12 dB should cut 60 Hz: ref={ref_rms}, got={eq_60}"
            );
            assert!(
                eq_8k > ref_rms * 1.7,
                "high shelf +6 dB should boost 8 kHz: ref={ref_rms}, got={eq_8k}"
            );
        }
        {
            // Talkover ducks above threshold and recovers smoothly.
            let params = ParamStore::new();
            params.set_bool(ParamId::MIC_ENABLED, true);
            params.set(ParamId::MIC_HPF_HZ, 0.0);
            params.set_bool(ParamId::MIC_TALKOVER_ENABLED, true);
            params.set(ParamId::MIC_TALKOVER_DEPTH_DB, -12.0);
            params.set(ParamId::MIC_TALKOVER_THRESHOLD_DB, -24.0);

            let mut mic = MicChannel::new(RATE);
            mic.set_targets(&params, false);

            // Quiet signal below -24 dB (~0.063) must not duck.
            let mut out = MicOutput::default();
            for _ in 0..8_000 {
                out = mic.process([0.01, 0.01]);
            }
            assert!(
                (out.talkover_gain - 1.0).abs() < 1.0e-3,
                "quiet mic should not duck, gain={}",
                out.talkover_gain
            );
            assert!(out.duck_db < 0.05);

            // Loud speech above threshold ducks toward -12 dB (~0.251).
            for _ in 0..12_000 {
                out = mic.process([0.4, 0.4]);
            }
            let expected_gain = 10.0f32.powf(-12.0 / 20.0);
            assert!(
                (out.talkover_gain - expected_gain).abs() < 0.02,
                "expected talkover gain ~{expected_gain:.3}, got {:.3}",
                out.talkover_gain
            );
            assert!(
                (out.duck_db - 12.0).abs() < 0.5,
                "expected ~12 dB ducking, got {:.2}",
                out.duck_db
            );

            // Silence after speech recovers smoothly back to 1.0.
            for _ in 0..144_000 {
                out = mic.process([0.0, 0.0]);
            }
            assert!(
                (out.talkover_gain - 1.0).abs() < 1.0e-3,
                "talkover should recover to unity, got {}",
                out.talkover_gain
            );
            assert!(out.duck_db < 0.05);
        }
    }

    fn assert_clean_sample(sample: f32, context: &str) {
        assert!(sample.is_finite(), "{context}: non-finite sample {sample}");
        assert!(
            !sample.is_subnormal(),
            "{context}: subnormal/denormal sample {sample:e}"
        );
    }

    fn assert_clean_mic_output(out: MicOutput, context: &str) {
        assert_clean_sample(out.dry[0], context);
        assert_clean_sample(out.dry[1], context);
        assert_clean_sample(out.echo_send[0], context);
        assert_clean_sample(out.echo_send[1], context);
        assert_clean_sample(out.reverb_send[0], context);
        assert_clean_sample(out.reverb_send[1], context);
        assert_clean_sample(out.talkover_gain, context);
        assert_clean_sample(out.peak, context);
        assert_clean_sample(out.duck_db, context);
        assert!(
            (0.0..=1.000_1).contains(&out.talkover_gain),
            "{context}: talkover_gain out of range {}",
            out.talkover_gain
        );
        assert!(
            out.duck_db >= 0.0 && out.duck_db <= 24.5,
            "{context}: duck_db out of range {}",
            out.duck_db
        );
    }

    #[test]
    fn mic_stays_clean_and_keeps_timing_across_rates() {
        {
            // Rapid hpf toggles and denormal inputs stay clean across sample rates.
            const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];
            const HPF_SEQUENCE: [f32; 7] = [0.0, 20.0, 300.0, 0.0, 80.0, 250.0, 0.0];

            for rate in RATES {
                let params = ParamStore::new();
                params.set_bool(ParamId::MIC_ENABLED, true);
                params.set_bool(ParamId::MIC_MUTE, false);
                params.set(ParamId::MIC_GAIN_DB, 6.0);
                params.set(ParamId::MIC_EQ_LOW_DB, -6.0);
                params.set(ParamId::MIC_EQ_HIGH_DB, 6.0);
                params.set(ParamId::MIC_ECHO_SEND, 0.75);
                params.set(ParamId::MIC_REVERB_SEND, 0.5);
                params.set_bool(ParamId::MIC_TALKOVER_ENABLED, true);

                let mut mic = MicChannel::new(rate);
                let mut max_peak = 0.0f32;

                // Toggle HPF rapidly every 64 frames across signal, denormals, NaN/Inf, and silence.
                for block in 0..140 {
                    let hz = HPF_SEQUENCE[block % HPF_SEQUENCE.len()];
                    params.set(ParamId::MIC_HPF_HZ, hz);
                    mic.set_targets(&params, block % 3 == 0);

                    for frame in 0..64 {
                        let idx = block * 64 + frame;
                        let input = match block {
                            0..=69 => {
                                let s = (TAU * 150.0 * idx as f32 / rate).sin() * 0.6;
                                [s, -s]
                            }
                            70..=89 => [1.0e-40_f32, -1.0e-42_f32],
                            90..=99 => [f32::NAN, f32::INFINITY],
                            _ => [0.0, 0.0],
                        };
                        let out = mic.process(input);
                        assert_clean_mic_output(out, "rapid_hpf_toggles");
                        max_peak = max_peak.max(out.peak);
                    }
                }

                assert!(
                    max_peak > 0.1 && max_peak < 16.0,
                    "rate={rate}: unexpected peak {max_peak}"
                );
            }
        }
        {
            // Gate ducker and channel filter times match across rates.
            let mut gate_ms = [0.0f64; 2];
            let mut release_ms = [0.0f64; 2];
            let mut filter_gain = [0.0f32; 2];
            for (slot, rate) in [44_100.0f32, 48_000.0].into_iter().enumerate() {
                let params = ParamStore::new();
                params.set_bool(ParamId::MIC_ENABLED, true);
                params.set_bool(ParamId::MIC_MUTE, true);
                params.set(ParamId::MIC_HPF_HZ, 0.0);
                params.set(ParamId::MIC_GAIN_DB, 0.0);
                params.set_bool(ParamId::MIC_TALKOVER_ENABLED, true);
                params.set(ParamId::MIC_TALKOVER_DEPTH_DB, -12.0);
                params.set(ParamId::MIC_TALKOVER_THRESHOLD_DB, -24.0);
                let mut mic = MicChannel::new(rate);
                mic.set_targets(&params, false);
                for _ in 0..((rate * 0.02) as usize) {
                    let _ = mic.process([0.0, 0.0]);
                }
                params.set_bool(ParamId::MIC_MUTE, false);
                mic.set_targets(&params, false);
                let mut gate_frames = None;
                for frame in 0..(rate as usize) {
                    let out = mic.process([0.4, 0.4]);
                    if out.dry[0] >= 0.3999 {
                        gate_frames = Some(frame + 1);
                        break;
                    }
                }
                gate_ms[slot] =
                    gate_frames.expect("mic gate never opened") as f64 * 1_000.0 / f64::from(rate);

                for _ in 0..((rate * 0.5) as usize) {
                    let _ = mic.process([0.4, 0.4]);
                }
                let mut released = None;
                for frame in 0..((rate * 3.0) as usize) {
                    let out = mic.process([0.0, 0.0]);
                    if out.talkover_gain >= 0.5 {
                        released = Some(frame + 1);
                        break;
                    }
                }
                release_ms[slot] =
                    released.expect("talkover never recovered") as f64 * 1_000.0 / f64::from(rate);

                let hp = ParamStore::new();
                hp.set_bool(ParamId::MIC_ENABLED, true);
                hp.set_bool(ParamId::MIC_MUTE, false);
                hp.set(ParamId::MIC_HPF_HZ, 250.0);
                hp.set(ParamId::MIC_GAIN_DB, 0.0);
                hp.set(ParamId::MIC_EQ_LOW_DB, 0.0);
                hp.set(ParamId::MIC_EQ_HIGH_DB, 0.0);
                let mut channel = MicChannel::new(rate);
                channel.set_targets(&hp, false);
                let frames = (rate * 0.5) as usize;
                let mut energy = 0.0f64;
                for index in 0..frames {
                    let x = (TAU * 250.0 * index as f32 / rate).sin() * 0.5;
                    let out = channel.process([x, x]);
                    if index >= frames / 2 {
                        energy += f64::from(out.dry[0]) * f64::from(out.dry[0]);
                    }
                }
                let rms = (energy / (frames / 2) as f64).sqrt();
                filter_gain[slot] = (rms / f64::from(0.5 / std::f32::consts::SQRT_2)) as f32;
            }
            let gate_diff = (gate_ms[0] - gate_ms[1]).abs() / gate_ms[1];
            assert!(
                gate_diff < 0.03,
                "gate ramp differed by {:.2}%: {gate_ms:?} ms",
                gate_diff * 100.0
            );
            let release_diff = (release_ms[0] - release_ms[1]).abs() / release_ms[1];
            assert!(
                release_diff < 0.03,
                "ducker release differed by {:.2}%: {release_ms:?} ms",
                release_diff * 100.0
            );
            let target = std::f32::consts::FRAC_1_SQRT_2;
            assert!(
                (filter_gain[0] - target).abs() < 0.03 && (filter_gain[1] - target).abs() < 0.03,
                "250 Hz channel HPF should be -3 dB at cutoff: {filter_gain:?}"
            );
            let filter_diff = (filter_gain[0] - filter_gain[1]).abs() / filter_gain[1];
            assert!(
                filter_diff < 0.02,
                "channel filter -3 dB point differed by {:.2}%: {filter_gain:?}",
                filter_diff * 100.0
            );
        }
        {
            // Talkover attack hold release stable under impulse spikes and silence across sample rates.
            const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];

            for rate in RATES {
                let params = ParamStore::new();
                params.set_bool(ParamId::MIC_ENABLED, true);
                params.set_bool(ParamId::MIC_MUTE, false);
                params.set(ParamId::MIC_HPF_HZ, 0.0);
                params.set(ParamId::MIC_GAIN_DB, 0.0);
                params.set_bool(ParamId::MIC_TALKOVER_ENABLED, true);
                params.set(ParamId::MIC_TALKOVER_DEPTH_DB, -18.0);
                params.set(ParamId::MIC_TALKOVER_THRESHOLD_DB, -24.0);

                let mut mic = MicChannel::new(rate);
                mic.set_targets(&params, false);

                // Let gate ramp open cleanly on silence first.
                let gate_frames = (0.02 * rate) as usize;
                for _ in 0..gate_frames {
                    let out = mic.process([0.0, 0.0]);
                    assert_clean_mic_output(out, "talkover_warmup");
                    assert!((out.talkover_gain - 1.0).abs() < 1.0e-5);
                }

                // Sudden impulse burst (25 ms of high-amplitude spikes) must engage ducking smoothly.
                let burst_frames = (0.025 * rate) as usize;
                let mut min_gain_during_burst = 1.0f32;
                let mut prev_gain = 1.0f32;
                let mut max_step = 0.0f32;
                for i in 0..burst_frames {
                    let spike = if i % 4 == 0 { 1.0 } else { 0.85 };
                    let out = mic.process([spike, spike]);
                    assert_clean_mic_output(out, "talkover_impulse_burst");
                    min_gain_during_burst = min_gain_during_burst.min(out.talkover_gain);
                    max_step = max_step.max((out.talkover_gain - prev_gain).abs());
                    prev_gain = out.talkover_gain;
                }
                assert!(
                    min_gain_during_burst < 0.45,
                    "rate={rate}: impulse burst should duck significantly, min_gain={min_gain_during_burst}"
                );
                assert!(
                    max_step < 0.01,
                    "rate={rate}: talkover attack must be smooth, max_step={max_step}"
                );

                // During the 300 ms hold window immediately following the burst, gain stays ducked.
                let hold_check_frames = (0.08 * rate) as usize;
                let mut out = MicOutput::default();
                for _ in 0..hold_check_frames {
                    out = mic.process([0.0, 0.0]);
                    assert_clean_mic_output(out, "talkover_hold_window");
                }
                assert!(
                    out.talkover_gain < 0.45,
                    "rate={rate}: talkover should stay ducked during hold window, gain={}",
                    out.talkover_gain
                );

                // After sufficient silence (~4.5 s), talkover must recover to exact unity without denormals.
                let release_frames = (4.5 * rate) as usize;
                for _ in 0..release_frames {
                    out = mic.process([0.0, 0.0]);
                    assert_clean_mic_output(out, "talkover_release");
                }
                assert_eq!(
                    out.talkover_gain, 1.0,
                    "rate={rate}: talkover should snap cleanly back to 1.0"
                );
                assert_eq!(out.duck_db, 0.0);
            }
        }
    }

    /// An open Mic with the HPF off, so only the voice FX colour the signal.
    fn open_mic(rate: f32, pitch_st: f32, voice_filter: f32) -> MicChannel {
        let params = ParamStore::new();
        params.set_bool(ParamId::MIC_ENABLED, true);
        params.set(ParamId::MIC_HPF_HZ, 0.0);
        let mut mic = MicChannel::new(rate);
        mic.set_targets(&params, false);
        mic.set_voice_fx(pitch_st, voice_filter);
        mic
    }

    fn sine(freq_hz: f32, amp: f32, frame: usize, rate: f32) -> f32 {
        (f64::from(TAU) * f64::from(freq_hz) * frame as f64 / f64::from(rate)).sin() as f32 * amp
    }

    /// Frequency from interpolated rising zero crossings, after the effect has settled.
    fn output_hz(mic: &mut MicChannel, freq_hz: f32, rate: f32) -> f64 {
        let (mut prev, mut first, mut last, mut cycles) = (0.0f32, None, 0.0f64, 0u32);
        for i in 0..(rate as usize * 2) {
            let out = mic.process([sine(freq_hz, 0.5, i, rate); 2]).dry[0];
            if i > rate as usize / 2 && prev < 0.0 && out >= 0.0 {
                let at = i as f64 - f64::from(out) / f64::from(out - prev);
                match first {
                    None => first = Some(at),
                    Some(_) => cycles += 1,
                }
                last = at;
            }
            prev = out;
        }
        f64::from(cycles) * f64::from(rate) / (last - first.expect("no zero crossing"))
    }

    #[test]
    fn mic_voice_fx_shift_filter_and_bypass() {
        {
            // Pitch shift moves the frequency by the semitone ratio at every rate.
            for rate in [44_100.0f32, 48_000.0, 96_000.0] {
                for semitones in [-4.0f32, 5.0] {
                    let mut mic = open_mic(rate, semitones, 0.0);
                    let got = output_hz(&mut mic, 1_000.0, rate);
                    let want = 1_000.0 * f64::from(semitones / 12.0).exp2();
                    assert!(
                        (got - want).abs() / want < 0.005,
                        "rate={rate} st={semitones}: want {want:.1} Hz, got {got:.1} Hz"
                    );
                }
            }
        }
        {
            // Zero pitch and filter are an exact dry bypass, also after use.
            let mut mic = open_mic(RATE, 0.0, 0.0);
            for i in 0..4_800 {
                let x = sine(523.0, 0.4, i, RATE);
                let out = mic.process([x, -x]);
                if i >= 480 {
                    assert_eq!(out.dry, [x, -x]);
                }
            }
            mic.set_voice_fx(7.0, 1.0);
            for i in 0..4_800 {
                mic.process([sine(523.0, 0.4, i, RATE); 2]);
            }
            mic.set_voice_fx(0.005, 0.0);
            for i in 0..4_800 {
                let x = sine(523.0, 0.4, i, RATE);
                let out = mic.process([x, -x]);
                if i >= 960 {
                    assert_eq!(out.dry, [x, -x]);
                }
            }
        }
        {
            // The megaphone filter keeps 1 kHz and cuts 100 Hz and 8 kHz.
            let level = |hz| sine_rms(&mut open_mic(RATE, 0.0, 1.0), hz, 0.1, 16_000);
            let (low, mid, high) = (level(100.0), level(1_000.0), level(8_000.0));
            assert!(mid > 0.05, "1 kHz should pass, got {mid}");
            assert!(low < mid * 0.2, "100 Hz: {low} against {mid}");
            assert!(high < mid * 0.2, "8 kHz: {high} against {mid}");
        }
    }

    #[test]
    fn mic_voice_fx_toggle_click_free_and_stay_stable() {
        for rate in [44_100.0f32, 48_000.0, 96_000.0] {
            // Toggling every 100 ms never steps more than the signal itself does.
            let mut mic = open_mic(rate, 0.0, 0.0);
            let block = (rate * 0.1) as usize;
            let (mut prev, mut max_step) = (0.0f32, 0.0f32);
            let settings = [
                (0.0, 0.0),
                (5.0, 0.0),
                (0.0, 0.0),
                (0.0, 1.0),
                (-4.0, 1.0),
                (0.0, 0.0),
            ];
            for (step, (pitch, voice)) in settings.into_iter().cycle().take(18).enumerate() {
                mic.set_voice_fx(pitch, voice);
                for i in step * block..(step + 1) * block {
                    let out = mic.process([sine(520.0, 0.3, i, rate); 2]);
                    assert_clean_mic_output(out, "voice_fx_toggle");
                    assert_eq!(out.dry[0], out.dry[1]);
                    if step > 0 {
                        max_step = max_step.max((out.dry[0] - prev).abs());
                    }
                    prev = out.dry[0];
                }
            }
            assert!(max_step < 0.06, "rate={rate}: max_step={max_step}");

            // Extreme and bad settings and input stay finite and bounded, with no DC.
            let mut mic = open_mic(rate, 0.0, 0.0);
            for (pitch, voice) in [
                (12.0, 1.0),
                (-12.0, 1.0),
                (f32::NAN, f32::INFINITY),
                (99.0, 2.0),
            ] {
                mic.set_voice_fx(pitch, voice);
                for i in 0..block {
                    let bad = if i % 997 == 0 {
                        f32::NAN
                    } else {
                        sine(330.0, 0.9, i, rate)
                    };
                    let out = mic.process([bad, 1.0e-40]);
                    assert_clean_mic_output(out, "voice_fx_extremes");
                    assert!(out.peak < 2.0, "rate={rate}: peak={}", out.peak);
                }
            }
            for (pitch, voice) in [(-4.0, 0.0), (0.0, 1.0), (5.0, 1.0)] {
                let mut mic = open_mic(rate, pitch, voice);
                let mut sum = 0.0f64;
                for i in 0..(rate as usize * 2) {
                    let out = mic.process([sine(1_000.0, 0.5, i, rate); 2]);
                    if i >= rate as usize {
                        sum += f64::from(out.dry[0]);
                    }
                }
                let dc = sum / f64::from(rate as u32);
                assert!(dc.abs() < 1.0e-3, "rate={rate} st={pitch}: dc={dc}");
            }

            // Muting silences the shifted voice at once, with no delay line tail.
            let mut mic = open_mic(rate, -4.0, 0.0);
            for i in 0..block {
                mic.process([sine(520.0, 0.3, i, rate); 2]);
            }
            mic.gate_target = 0.0;
            for _ in 0..(rate * 0.006) as usize {
                mic.process([0.0, 0.0]);
            }
            assert_eq!(mic.process([0.0, 0.0]).dry, [0.0, 0.0]);
        }
    }
}
