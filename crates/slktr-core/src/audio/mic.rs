//! Dedicated MC Mic Channel DSP strip: input gain, high-pass filter, 2-band vocal EQ,
//! click-free mute/PTT gate, Talkover ducking envelope, and post-fader FX sends.
//!
//! All state is fixed-size and allocated inline; `process` never touches the heap or locks.

use super::biquad::{Biquad, Smoothed};
use crate::params::{GAIN_MIN_DB, ParamId, ParamStore};
use std::f32::consts::FRAC_1_SQRT_2;

pub const MIC_HPF_MIN_HZ: f32 = 20.0;
pub const MIC_HPF_MAX_HZ: f32 = 300.0;
const MIC_EQ_LOW_HZ: f32 = 180.0;
const MIC_EQ_HIGH_HZ: f32 = 4_500.0;
/// Click-free mute / PTT gate ramp (~5 ms).
const MIC_GATE_RAMP_SECONDS: f32 = 0.005;
/// Click-free HPF engage crossfade (~4 ms).
const MIC_HPF_FADE_SECONDS: f32 = 0.004;
/// Talkover detector & gain-smoothing ballistics.
const TALKOVER_DETECT_ATTACK_SECONDS: f32 = 0.010;
const TALKOVER_DETECT_RELEASE_SECONDS: f32 = 0.250;
const TALKOVER_HOLD_SECONDS: f32 = 0.120;
const TALKOVER_DUCK_ATTACK_SECONDS: f32 = 0.015;
const TALKOVER_DUCK_RELEASE_SECONDS: f32 = 0.250;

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
            detect_attack: time_coeff(TALKOVER_DETECT_ATTACK_SECONDS, sample_rate),
            detect_release: time_coeff(TALKOVER_DETECT_RELEASE_SECONDS, sample_rate),
            duck_attack: time_coeff(TALKOVER_DUCK_ATTACK_SECONDS, sample_rate),
            duck_release: time_coeff(TALKOVER_DUCK_RELEASE_SECONDS, sample_rate),
        }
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

        // Linear ~5 ms click-free mute / enable / PTT gate ramp.
        if self.gate_gain < self.gate_target {
            self.gate_gain = (self.gate_gain + self.gate_step).min(self.gate_target);
        } else if self.gate_gain > self.gate_target {
            self.gate_gain = (self.gate_gain - self.gate_step).max(self.gate_target);
        }

        let dry = [
            sanitize(eq_l * self.gate_gain),
            sanitize(eq_r * self.gate_gain),
        ];
        let peak = dry[0].abs().max(dry[1].abs());

        // Talkover envelope follower reads post-HPF, post-EQ, post-gate Mic level.
        let env_coeff = if peak > self.talkover_env {
            self.detect_attack
        } else {
            self.detect_release
        };
        let env = self.talkover_env + env_coeff * (peak - self.talkover_env);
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
fn time_coeff(seconds: f32, sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (seconds * sample_rate).max(1.0)).exp()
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

                // During the 120 ms hold window immediately following the burst, gain stays ducked.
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
}
