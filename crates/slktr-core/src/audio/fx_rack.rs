//! Sound System FX Rack: stereo Send/Return bus owning Dub Tape Delay / Echo,
//! Spring / Room Reverb, reverb pre-delay, one-way Echo-to-Reverb cross-feed,
//! a fixed reverb-return high-pass, the user wet-return high-pass, master FX return level, and
//! click-free return kill.
//!
//! All delay buffers are pre-allocated in [`SoundSystemFxRack::new`]; [`SoundSystemFxRack::process`]
//! and [`SoundSystemFxRack::clear`] never allocate or block.

use super::biquad::{Biquad, Smoothed};
use super::reverb::Reverb;
use super::spring_reverb::SpringReverb;
use super::tape_echo::{DelayLine, TapeEcho};
use crate::params::{ParamId, ParamStore};
use std::f32::consts::FRAC_1_SQRT_2;

/// Fast de-click ramp (~4 ms at 48 kHz) for module gates, return levels, and return kill.
const GATE_SMOOTH_COEFF: f32 = 0.02;
/// Maximum reverb pre-delay buffer allocation in seconds (spec max is 120 ms).
const MAX_PRE_DELAY_SECONDS: f32 = 0.15;
/// Fixed reverb-only return high-pass that keeps the tail out of the sub and kick range. It is
/// independent of the echo's own filtering and of the user's `FX_RETURN_HPF_HZ`.
const REVERB_HPF_HZ: f32 = 170.0;

#[inline]
fn sanitize(sample: f32) -> f32 {
    if sample.is_finite() && sample.abs() >= 1.0e-20 {
        sample
    } else {
        0.0
    }
}

/// One stereo source feeding the FX rack send bus with independent echo and reverb send levels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FxSendSource {
    pub signal: [f32; 2],
    pub echo_send: f32,
    pub reverb_send: f32,
}

/// Per-frame output from [`SoundSystemFxRack::process`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FxRackOutput {
    /// Final stereo wet return to sum into the Master bus.
    pub wet: [f32; 2],
    /// Instantaneous post-return echo tap peak for metering.
    pub echo_peak: f32,
    /// Instantaneous post-return reverb tap peak for metering.
    pub reverb_peak: f32,
}

/// Pure-Rust, allocation-free stereo Send/Return FX bus.
pub struct SoundSystemFxRack {
    sample_rate: f32,
    echo: TapeEcho,
    spring: SpringReverb,
    room: Reverb,
    pre_delay_left: DelayLine,
    pre_delay_right: DelayLine,
    pre_delay_samples: Smoothed,
    echo_gate: Smoothed,
    echo_return: Smoothed,
    reverb_gate: Smoothed,
    reverb_return: Smoothed,
    reverb_type: Smoothed,
    /// Whether each tank has been fed since it was last cleared.
    spring_active: bool,
    room_active: bool,
    reverb_hpf_left: Biquad,
    reverb_hpf_right: Biquad,
    echo_to_reverb: Smoothed,
    fx_return_level: Smoothed,
    fx_return_kill_gate: Smoothed,
    return_hpf_left: Biquad,
    return_hpf_right: Biquad,
    return_hpf_hz: Smoothed,
    cached_return_hpf_hz: f32,
}

impl SoundSystemFxRack {
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = sample_rate.max(8_000.0);
        let default_hpf_hz = ParamId::FX_RETURN_HPF_HZ.spec().default;
        let default_pre_delay_samples =
            ParamId::REVERB_PRE_DELAY_MS.spec().default * sample_rate / 1_000.0;
        let mut echo = TapeEcho::new(sample_rate);
        echo.set_time(ParamId::ECHO_TIME_MS.spec().default / 1_000.0);
        echo.set_feedback(ParamId::ECHO_FEEDBACK.spec().default);
        echo.set_tone(ParamId::ECHO_TONE.spec().default);
        echo.set_modulation(ParamId::ECHO_MODULATION.spec().default);
        echo.set_saturation(ParamId::ECHO_SATURATION.spec().default);
        echo.set_ping_pong(ParamId::ECHO_PING_PONG.spec().default >= 0.5);
        echo.set_clean_time_mode(ParamId::ECHO_TIME_MODE.spec().default >= 0.5);
        echo.set_enabled(ParamId::ECHO_ENABLED.spec().default >= 0.5);

        let mut spring = SpringReverb::new(sample_rate);
        spring.set_decay(ParamId::REVERB_DECAY.spec().default);
        spring.set_damping(ParamId::REVERB_DAMPING.spec().default);
        spring.set_tone(ParamId::REVERB_TONE.spec().default);

        let mut room = Reverb::new(sample_rate);
        room.set_size(ParamId::REVERB_DECAY.spec().default);
        room.set_damping(ParamId::REVERB_DAMPING.spec().default);
        room.set_tone(ParamId::REVERB_TONE.spec().default);

        Self {
            sample_rate,
            echo,
            spring,
            room,
            pre_delay_left: DelayLine::new(MAX_PRE_DELAY_SECONDS, sample_rate),
            pre_delay_right: DelayLine::new(MAX_PRE_DELAY_SECONDS, sample_rate),
            pre_delay_samples: Smoothed::at_rate(default_pre_delay_samples, 0.002, sample_rate),
            echo_gate: Smoothed::at_rate(1.0, GATE_SMOOTH_COEFF, sample_rate),
            echo_return: Smoothed::at_rate(
                ParamId::ECHO_RETURN.spec().default,
                GATE_SMOOTH_COEFF,
                sample_rate,
            ),
            reverb_gate: Smoothed::at_rate(1.0, GATE_SMOOTH_COEFF, sample_rate),
            reverb_return: Smoothed::at_rate(
                ParamId::REVERB_RETURN.spec().default,
                GATE_SMOOTH_COEFF,
                sample_rate,
            ),
            reverb_type: Smoothed::at_rate(0.0, 0.001, sample_rate),
            spring_active: false,
            room_active: false,
            reverb_hpf_left: Biquad::highpass(sample_rate, REVERB_HPF_HZ, FRAC_1_SQRT_2),
            reverb_hpf_right: Biquad::highpass(sample_rate, REVERB_HPF_HZ, FRAC_1_SQRT_2),
            echo_to_reverb: Smoothed::at_rate(
                ParamId::ECHO_TO_REVERB_SEND.spec().default,
                0.002,
                sample_rate,
            ),
            fx_return_level: Smoothed::at_rate(
                ParamId::FX_RETURN_LEVEL.spec().default,
                0.002,
                sample_rate,
            ),
            fx_return_kill_gate: Smoothed::at_rate(1.0, GATE_SMOOTH_COEFF, sample_rate),
            return_hpf_left: Biquad::highpass(sample_rate, default_hpf_hz, FRAC_1_SQRT_2),
            return_hpf_right: Biquad::highpass(sample_rate, default_hpf_hz, FRAC_1_SQRT_2),
            return_hpf_hz: Smoothed::at_rate(default_hpf_hz, 0.002, sample_rate),
            cached_return_hpf_hz: default_hpf_hz,
        }
    }

    /// Sums multiple stereo send sources (Deck A, Deck B, Mic, Siren, Sampler, Aux Punch)
    /// into `(echo_in, reverb_in)`.
    #[inline]
    pub fn sum_sends(sources: &[FxSendSource]) -> ([f32; 2], [f32; 2]) {
        let mut echo_in = [0.0f32; 2];
        let mut reverb_in = [0.0f32; 2];
        for source in sources {
            echo_in[0] += source.signal[0] * source.echo_send;
            echo_in[1] += source.signal[1] * source.echo_send;
            reverb_in[0] += source.signal[0] * source.reverb_send;
            reverb_in[1] += source.signal[1] * source.reverb_send;
        }
        (echo_in, reverb_in)
    }

    /// Selects how the echo follows delay-time changes: tape glide (`false`) or clean (`true`).
    pub fn set_echo_time_mode(&mut self, clean: bool) {
        self.echo.set_clean_time_mode(clean);
    }

    /// Refreshes all smoothed targets once per render block from `ParamStore`.
    pub fn set_targets(&mut self, params: &ParamStore, echo_time_s: f32) {
        self.echo_gate
            .set(if params.get_bool(ParamId::ECHO_ENABLED) {
                1.0
            } else {
                0.0
            });
        self.reverb_gate
            .set(if params.get_bool(ParamId::REVERB_ENABLED) {
                1.0
            } else {
                0.0
            });

        self.set_echo_time_mode(params.get_choice(ParamId::ECHO_TIME_MODE) != 0);
        self.echo
            .set_enabled(params.get_bool(ParamId::ECHO_ENABLED));
        self.echo.set_time(echo_time_s);
        self.echo.set_feedback(params.get(ParamId::ECHO_FEEDBACK));
        self.echo.set_tone(params.get(ParamId::ECHO_TONE));
        self.echo
            .set_modulation(params.get(ParamId::ECHO_MODULATION));
        self.echo
            .set_saturation(params.get(ParamId::ECHO_SATURATION));
        self.echo
            .set_ping_pong(params.get_bool(ParamId::ECHO_PING_PONG));

        let reverb_decay = params.get(ParamId::REVERB_DECAY);
        let reverb_damping = params.get(ParamId::REVERB_DAMPING);
        let reverb_tone = params.get(ParamId::REVERB_TONE);
        self.room.set_size(reverb_decay);
        self.room.set_damping(reverb_damping);
        self.room.set_tone(reverb_tone);
        self.spring.set_decay(reverb_decay);
        self.spring.set_damping(reverb_damping);
        self.spring.set_tone(reverb_tone);

        let pre_delay_ms = params.get(ParamId::REVERB_PRE_DELAY_MS).clamp(0.0, 120.0);
        self.pre_delay_samples
            .set(pre_delay_ms * self.sample_rate / 1_000.0);

        self.echo_return.set(params.get(ParamId::ECHO_RETURN));
        self.reverb_return.set(params.get(ParamId::REVERB_RETURN));
        self.reverb_type
            .set(if params.get_choice(ParamId::REVERB_TYPE) == 0 {
                0.0
            } else {
                1.0
            });
        self.echo_to_reverb
            .set(params.get(ParamId::ECHO_TO_REVERB_SEND).clamp(0.0, 1.0));
        self.return_hpf_hz
            .set(params.get(ParamId::FX_RETURN_HPF_HZ).clamp(20.0, 600.0));
        self.fx_return_level
            .set(params.get(ParamId::FX_RETURN_LEVEL).clamp(0.0, 1.0));
        self.fx_return_kill_gate
            .set(if params.get_bool(ParamId::FX_RETURN_KILL) {
                0.0
            } else {
                1.0
            });
    }

    #[inline]
    fn read_pre_delay(line: &mut DelayLine, input: f32, delay_samples: f32) -> f32 {
        let delayed = if delay_samples <= 0.0 {
            input
        } else if delay_samples < 1.0 {
            let one_frame = line.read(1.0);
            input + (one_frame - input) * delay_samples
        } else {
            line.read(delay_samples)
        };
        line.write(if input.abs() < 1.0e-20 { 0.0 } else { input });
        delayed
    }

    /// Processes one stereo frame through Tape Echo, optional one-way Echo->Reverb cross-feed,
    /// Reverb pre-delay, Spring/Room tank, reverb HPF, wet return HPF, and master FX return level/kill.
    #[inline]
    pub fn process(&mut self, echo_in: [f32; 2], reverb_in: [f32; 2]) -> FxRackOutput {
        let echo_in = [sanitize(echo_in[0]), sanitize(echo_in[1])];
        let reverb_in = [sanitize(reverb_in[0]), sanitize(reverb_in[1])];
        let echo_gate = self.echo_gate.next();
        let reverb_gate = self.reverb_gate.next();

        // Bypass both input and return so a disabled module cannot accumulate hidden tails.
        let echo = self
            .echo
            .process([echo_in[0] * echo_gate, echo_in[1] * echo_gate]);
        let echo_return_gain = self.echo_return.next() * echo_gate;
        let echo_tap = [echo[0] * echo_return_gain, echo[1] * echo_return_gain];

        // One-way dub cross-feed: post-echo-wet feeds reverb input; reverb never feeds echo.
        let cross_feed = self.echo_to_reverb.next() * echo_gate;
        let reverb_fed = [
            (reverb_in[0] + echo[0] * cross_feed) * reverb_gate,
            (reverb_in[1] + echo[1] * cross_feed) * reverb_gate,
        ];

        let pre_delay = self.pre_delay_samples.next();
        let reverb_delayed = [
            Self::read_pre_delay(&mut self.pre_delay_left, reverb_fed[0], pre_delay),
            Self::read_pre_delay(&mut self.pre_delay_right, reverb_fed[1], pre_delay),
        ];

        let reverb_mix = self.reverb_type.next();
        // Once a type switch has finished, flush the unused tank so its old tail cannot return.
        let reverb = if reverb_mix <= 1.0e-5 {
            if self.room_active {
                self.room.clear();
                self.room_active = false;
            }
            self.spring_active = true;
            self.spring.process(reverb_delayed)
        } else if reverb_mix >= 1.0 - 1.0e-5 {
            if self.spring_active {
                self.spring.clear();
                self.spring_active = false;
            }
            self.room_active = true;
            self.room.process(reverb_delayed)
        } else {
            self.spring_active = true;
            self.room_active = true;
            let spring = self.spring.process(reverb_delayed);
            let room = self.room.process(reverb_delayed);
            [
                spring[0] + (room[0] - spring[0]) * reverb_mix,
                spring[1] + (room[1] - spring[1]) * reverb_mix,
            ]
        };

        let reverb = [
            self.reverb_hpf_left.process(reverb[0]),
            self.reverb_hpf_right.process(reverb[1]),
        ];
        let reverb_return_gain = self.reverb_return.next() * reverb_gate;
        let reverb_tap = [
            reverb[0] * reverb_return_gain,
            reverb[1] * reverb_return_gain,
        ];

        let wet_sum = [echo_tap[0] + reverb_tap[0], echo_tap[1] + reverb_tap[1]];

        let hpf_hz = self.return_hpf_hz.next();
        if (hpf_hz - self.cached_return_hpf_hz).abs() > 0.1 {
            self.cached_return_hpf_hz = hpf_hz;
            self.return_hpf_left
                .set_highpass(self.sample_rate, hpf_hz, FRAC_1_SQRT_2);
            self.return_hpf_right
                .set_highpass(self.sample_rate, hpf_hz, FRAC_1_SQRT_2);
        }
        let filtered = [
            self.return_hpf_left.process(wet_sum[0]),
            self.return_hpf_right.process(wet_sum[1]),
        ];

        let master_return = self.fx_return_level.next() * self.fx_return_kill_gate.next();
        let wet = [
            sanitize(filtered[0] * master_return),
            sanitize(filtered[1] * master_return),
        ];
        let echo_peak = sanitize(echo_tap[0].abs().max(echo_tap[1].abs()) * master_return);
        let reverb_peak = sanitize(reverb_tap[0].abs().max(reverb_tap[1].abs()) * master_return);

        FxRackOutput {
            wet,
            echo_peak,
            reverb_peak,
        }
    }

    /// Clears all delay lines, reverb tanks, pre-delay memory, and return HPF state in place.
    ///
    /// This zeroes about 1.6 MiB at once, on purpose. It runs once per Global Stop and takes about
    /// 0.1 ms (0.2 ms with a cold cache) on a desktop CPU, well inside a 64-frame block. Spreading
    /// it over several blocks would need valid-length tracking in every delay line to keep stale
    /// audio out of the next frame.
    pub fn clear(&mut self) {
        self.echo.clear();
        self.spring.clear();
        self.room.clear();
        self.spring_active = false;
        self.room_active = false;
        self.reverb_hpf_left.reset();
        self.reverb_hpf_right.reset();
        self.pre_delay_left.clear();
        self.pre_delay_right.clear();
        self.return_hpf_left.reset();
        self.return_hpf_right.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const SR: f32 = 48_000.0;

    fn settle(rack: &mut SoundSystemFxRack, frames: usize) {
        for _ in 0..frames {
            rack.process([0.0, 0.0], [0.0, 0.0]);
        }
    }

    #[test]
    fn fx_return_controls_shape_the_wet_signal() {
        {
            // Fx return kill and level control wet output.
            let params = ParamStore::new();
            params.set(ParamId::ECHO_TIME_MS, 30.0);
            params.set(ParamId::ECHO_FEEDBACK, 0.4);
            params.set(ParamId::ECHO_RETURN, 1.0);
            params.set(ParamId::REVERB_RETURN, 0.0);
            params.set(ParamId::FX_RETURN_LEVEL, 1.0);
            params.set_bool(ParamId::FX_RETURN_KILL, false);

            let mut rack = SoundSystemFxRack::new(SR);
            rack.set_targets(&params, 0.03);
            settle(&mut rack, 2_400);

            // Measure steady-state wet peak at unity return level.
            let mut unity_peak = 0.0f32;
            for index in 0..6_000 {
                let x = (TAU * 500.0 * index as f32 / SR).sin() * 0.5;
                let out = rack.process([x, x], [0.0, 0.0]);
                if index > 3_000 {
                    unity_peak = unity_peak.max(out.wet[0].abs());
                }
            }
            assert!(unity_peak > 0.1, "expected wet echo at unity level");

            // Drop FX_RETURN_LEVEL to 0.5 and verify proportional attenuation.
            params.set(ParamId::FX_RETURN_LEVEL, 0.5);
            rack.set_targets(&params, 0.03);
            let mut half_peak = 0.0f32;
            for index in 6_000..12_000 {
                let x = (TAU * 500.0 * index as f32 / SR).sin() * 0.5;
                let out = rack.process([x, x], [0.0, 0.0]);
                if index > 9_000 {
                    half_peak = half_peak.max(out.wet[0].abs());
                }
            }
            let ratio = half_peak / unity_peak;
            assert!(
                (ratio - 0.5).abs() < 0.08,
                "FX_RETURN_LEVEL=0.5 should halve wet output (ratio={ratio})"
            );

            // Engage FX_RETURN_KILL and verify wet output drops cleanly to zero.
            params.set_bool(ParamId::FX_RETURN_KILL, true);
            rack.set_targets(&params, 0.03);
            let mut killed_peak = 0.0f32;
            for index in 12_000..16_000 {
                let x = (TAU * 500.0 * index as f32 / SR).sin() * 0.5;
                let out = rack.process([x, x], [0.0, 0.0]);
                if index > 14_000 {
                    killed_peak = killed_peak.max(out.wet[0].abs().max(out.wet[1].abs()));
                }
            }
            assert!(
                killed_peak < 1.0e-5,
                "FX_RETURN_KILL should silence wet return, got {killed_peak}"
            );
        }
        {
            // Reverb pre delay delays wet onset.
            let params = ParamStore::new();
            params.set(ParamId::ECHO_RETURN, 0.0);
            params.set(ParamId::REVERB_DECAY, 0.7);
            params.set(ParamId::REVERB_RETURN, 1.0);
            params.set(ParamId::REVERB_PRE_DELAY_MS, 60.0);

            let mut rack = SoundSystemFxRack::new(SR);
            rack.set_targets(&params, 0.321);
            settle(&mut rack, 4_800);

            let pre_delay_frames = (0.060 * SR) as usize; // 2880 frames
            let mut before_pre_delay = 0.0f32;
            let mut after_pre_delay = 0.0f32;

            for index in 0..(pre_delay_frames + 8_000) {
                let x = if index < 120 {
                    (TAU * 800.0 * index as f32 / SR).sin() * 0.8
                } else {
                    0.0
                };
                let out = rack.process([0.0, 0.0], [x, x]);
                if index < pre_delay_frames {
                    before_pre_delay = before_pre_delay.max(out.reverb_peak);
                } else {
                    after_pre_delay = after_pre_delay.max(out.reverb_peak);
                }
            }
            assert!(
                before_pre_delay < 1.0e-5,
                "reverb should stay silent during 60 ms pre-delay, got {before_pre_delay}"
            );
            assert!(
                after_pre_delay > 0.02,
                "reverb should ring after 60 ms pre-delay, got {after_pre_delay}"
            );
        }
        {
            // Fx return hpf attenuates sub bass on wet return.
            let params = ParamStore::new();
            params.set(ParamId::ECHO_TIME_MS, 25.0);
            params.set(ParamId::ECHO_FEEDBACK, 0.0);
            params.set(ParamId::ECHO_MODULATION, 0.0);
            params.set(ParamId::ECHO_SATURATION, 0.0);
            params.set(ParamId::ECHO_RETURN, 1.0);
            params.set(ParamId::REVERB_RETURN, 0.0);
            params.set(ParamId::FX_RETURN_HPF_HZ, 400.0);

            let mut rack = SoundSystemFxRack::new(SR);
            rack.set_targets(&params, 0.025);
            settle(&mut rack, 4_800);

            let mut sub_peak = 0.0f32;
            for index in 0..8_000 {
                let x = (TAU * 45.0 * index as f32 / SR).sin() * 0.5;
                let out = rack.process([x, x], [0.0, 0.0]);
                if index > 4_000 {
                    sub_peak = sub_peak.max(out.wet[0].abs());
                }
            }

            rack.clear();
            let mut high_peak = 0.0f32;
            for index in 0..8_000 {
                let x = (TAU * 1_500.0 * index as f32 / SR).sin() * 0.5;
                let out = rack.process([x, x], [0.0, 0.0]);
                if index > 4_000 {
                    high_peak = high_peak.max(out.wet[0].abs());
                }
            }

            assert!(
                high_peak > sub_peak * 10.0,
                "400 Hz wet return HPF should strongly attenuate 45 Hz vs 1.5 kHz (sub={sub_peak}, high={high_peak})"
            );
        }
        {
            // Ping pong separates centered impulse across stereo channels.
            let params = ParamStore::new();
            params.set(ParamId::ECHO_TIME_MS, 50.0);
            params.set(ParamId::ECHO_FEEDBACK, 0.65);
            params.set(ParamId::ECHO_MODULATION, 0.0);
            params.set(ParamId::ECHO_SATURATION, 0.0);
            params.set(ParamId::ECHO_TONE, 1.0);
            params.set(ParamId::ECHO_RETURN, 1.0);
            params.set(ParamId::REVERB_RETURN, 0.0);
            params.set_bool(ParamId::ECHO_PING_PONG, true);

            let mut rack = SoundSystemFxRack::new(SR);
            rack.set_targets(&params, 0.05);
            // `TapeEcho::time` glides smoothly (coeff 0.0004), so settle ~0.5 s before measuring taps.
            settle(&mut rack, 24_000);

            // Short centered mono burst (10 ms at 1 kHz).
            let delay_frames = (0.05 * SR) as usize; // 2400 frames
            let burst_len = 480;
            let mut tap1_l = 0.0f32;
            let mut tap1_r = 0.0f32;
            let mut tap2_l = 0.0f32;
            let mut tap2_r = 0.0f32;

            for index in 0..(delay_frames * 3) {
                let x = if index < burst_len {
                    (TAU * 1_000.0 * index as f32 / SR).sin() * 0.6
                } else {
                    0.0
                };
                let out = rack.process([x, x], [0.0, 0.0]);
                if (delay_frames..(delay_frames + burst_len + 120)).contains(&index) {
                    tap1_l = tap1_l.max(out.wet[0].abs());
                    tap1_r = tap1_r.max(out.wet[1].abs());
                } else if ((delay_frames * 2)..(delay_frames * 2 + burst_len + 120))
                    .contains(&index)
                {
                    tap2_l = tap2_l.max(out.wet[0].abs());
                    tap2_r = tap2_r.max(out.wet[1].abs());
                }
            }

            assert!(
                tap1_l > 0.2 && tap1_l > tap1_r * 10.0,
                "first ping-pong tap should land on Left (L={tap1_l}, R={tap1_r})"
            );
            assert!(
                tap2_r > 0.1 && tap2_r > tap2_l * 10.0,
                "second ping-pong tap should bounce to Right (L={tap2_l}, R={tap2_r})"
            );
        }
    }

    #[test]
    fn fx_routing_sums_sends_and_cross_feeds_one_way() {
        {
            // Echo to reverb cross feed is strictly one way.
            let params = ParamStore::new();
            params.set(ParamId::ECHO_TIME_MS, 30.0);
            params.set(ParamId::ECHO_FEEDBACK, 0.4);
            params.set(ParamId::ECHO_RETURN, 0.0);
            params.set(ParamId::ECHO_TO_REVERB_SEND, 1.0);
            params.set(ParamId::REVERB_DECAY, 0.7);
            params.set(ParamId::REVERB_RETURN, 1.0);
            params.set(ParamId::REVERB_PRE_DELAY_MS, 0.0);

            let mut rack = SoundSystemFxRack::new(SR);
            rack.set_targets(&params, 0.03);
            settle(&mut rack, 2_400);

            // Feed ONLY echo_in; reverb_in is zero, yet cross-feed should excite reverb.
            let mut reverb_peak_from_echo = 0.0f32;
            for index in 0..12_000 {
                let x = if index < 1_000 {
                    (TAU * 600.0 * index as f32 / SR).sin() * 0.6
                } else {
                    0.0
                };
                let out = rack.process([x, x], [0.0, 0.0]);
                reverb_peak_from_echo = reverb_peak_from_echo.max(out.reverb_peak);
            }
            assert!(
                reverb_peak_from_echo > 0.02,
                "ECHO_TO_REVERB_SEND should excite reverb from echo wet (got {reverb_peak_from_echo})"
            );

            // Now clear, turn ECHO_RETURN back up, and feed ONLY reverb_in; echo must stay silent.
            rack.clear();
            params.set(ParamId::ECHO_RETURN, 1.0);
            rack.set_targets(&params, 0.03);
            settle(&mut rack, 2_400);

            let mut echo_peak_from_reverb = 0.0f32;
            for index in 0..12_000 {
                let x = if index < 1_000 {
                    (TAU * 600.0 * index as f32 / SR).sin() * 0.6
                } else {
                    0.0
                };
                let out = rack.process([0.0, 0.0], [x, x]);
                echo_peak_from_reverb = echo_peak_from_reverb.max(out.echo_peak);
            }
            assert!(
                echo_peak_from_reverb < 1.0e-6,
                "reverb must never feed back into echo (got {echo_peak_from_reverb})"
            );
        }
        {
            // Send return summing combines deck a deck b mic and siren.
            let sources = [
                FxSendSource {
                    signal: [0.4, 0.2],
                    echo_send: 0.5,
                    reverb_send: 0.25,
                },
                FxSendSource {
                    signal: [0.2, 0.6],
                    echo_send: 0.25,
                    reverb_send: 0.5,
                },
                FxSendSource {
                    signal: [0.3, 0.3],
                    echo_send: 1.0,
                    reverb_send: 0.5,
                },
                FxSendSource {
                    signal: [0.5, 0.5],
                    echo_send: 0.2,
                    reverb_send: 0.4,
                },
            ];
            let (echo_in, reverb_in) = SoundSystemFxRack::sum_sends(&sources);
            assert!((echo_in[0] - (0.2 + 0.05 + 0.3 + 0.1)).abs() < 1.0e-6);
            assert!((echo_in[1] - (0.1 + 0.15 + 0.3 + 0.1)).abs() < 1.0e-6);
            assert!((reverb_in[0] - (0.1 + 0.1 + 0.15 + 0.2)).abs() < 1.0e-6);
            assert!((reverb_in[1] - (0.05 + 0.3 + 0.15 + 0.2)).abs() < 1.0e-6);

            let params = ParamStore::new();
            params.set(ParamId::ECHO_TIME_MS, 25.0);
            params.set(ParamId::ECHO_RETURN, 1.0);
            params.set(ParamId::REVERB_RETURN, 1.0);
            let mut rack = SoundSystemFxRack::new(SR);
            rack.set_targets(&params, 0.025);
            settle(&mut rack, 2_400);

            let mut wet_peak = 0.0f32;
            for index in 0..6_000 {
                let tone = (TAU * 440.0 * index as f32 / SR).sin();
                let frame_sources = [
                    FxSendSource {
                        signal: [tone * 0.2, tone * 0.2],
                        echo_send: 0.5,
                        reverb_send: 0.25,
                    },
                    FxSendSource {
                        signal: [tone * 0.2, tone * 0.2],
                        echo_send: 0.25,
                        reverb_send: 0.5,
                    },
                    FxSendSource {
                        signal: [tone * 0.2, tone * 0.2],
                        echo_send: 0.5,
                        reverb_send: 0.5,
                    },
                    FxSendSource {
                        signal: [tone * 0.2, tone * 0.2],
                        echo_send: 0.5,
                        reverb_send: 0.25,
                    },
                ];
                let (e, r) = SoundSystemFxRack::sum_sends(&frame_sources);
                let out = rack.process(e, r);
                wet_peak = wet_peak.max(out.wet[0].abs().max(out.wet[1].abs()));
            }
            assert!(
                wet_peak > 0.1,
                "summed Deck A/B/Mic/Siren sends should return audible wet mix, got {wet_peak}"
            );
        }
    }

    /// RMS of the settled second half of one second of a sine at `freq`.
    fn sine_rms(freq: f32, mut process: impl FnMut(f32) -> f32) -> f32 {
        let mut energy = 0.0f64;
        for index in 0..48_000 {
            let out = process((TAU * freq * index as f32 / SR).sin() * 0.25);
            if index >= 24_000 {
                energy += f64::from(out) * f64::from(out);
            }
        }
        (energy / 24_000.0).sqrt() as f32
    }

    #[test]
    fn reverb_return_hpf_cuts_lows_and_leaves_echo_alone() {
        let params = ParamStore::new();
        params.set(ParamId::ECHO_TIME_MS, 25.0);
        params.set(ParamId::ECHO_FEEDBACK, 0.0);
        params.set(ParamId::ECHO_MODULATION, 0.0);
        params.set(ParamId::ECHO_SATURATION, 0.0);
        params.set(ParamId::ECHO_RETURN, 1.0);
        params.set(ParamId::REVERB_RETURN, 1.0);
        params.set(ParamId::REVERB_PRE_DELAY_MS, 0.0);
        params.set(ParamId::FX_RETURN_HPF_HZ, 20.0);
        params.set(ParamId::FX_RETURN_LEVEL, 1.0);

        // Reverb: compare the rack with a bare tank to isolate the return filtering.
        let reverb_gain = |freq: f32| {
            let mut rack = SoundSystemFxRack::new(SR);
            rack.set_targets(&params, 0.025);
            settle(&mut rack, 24_000);
            let through = sine_rms(freq, |x| rack.process([0.0, 0.0], [x, x]).wet[0]);

            let mut tank = SpringReverb::new(SR);
            tank.set_decay(params.get(ParamId::REVERB_DECAY));
            tank.set_damping(params.get(ParamId::REVERB_DAMPING));
            tank.set_tone(params.get(ParamId::REVERB_TONE));
            for _ in 0..24_000 {
                tank.process([0.0, 0.0]);
            }
            through / sine_rms(freq, |x| tank.process([x, x])[0])
        };
        let (low, mid) = (reverb_gain(60.0), reverb_gain(1_000.0));
        assert!(
            low < mid * 0.25,
            "reverb return should cut 60 Hz (60 Hz gain={low}, 1 kHz gain={mid})"
        );

        // Echo: the rack must pass what the bare echo produces, lows included.
        let mut rack = SoundSystemFxRack::new(SR);
        rack.set_targets(&params, 0.025);
        settle(&mut rack, 24_000);
        let through = sine_rms(60.0, |x| rack.process([x, x], [0.0, 0.0]).wet[0]);

        let mut echo = TapeEcho::new(SR);
        echo.set_clean_time_mode(false);
        echo.set_enabled(true);
        echo.set_time(0.025);
        echo.set_feedback(0.0);
        echo.set_tone(params.get(ParamId::ECHO_TONE));
        echo.set_modulation(0.0);
        echo.set_saturation(0.0);
        echo.set_ping_pong(params.get_bool(ParamId::ECHO_PING_PONG));
        for _ in 0..24_000 {
            echo.process([0.0, 0.0]);
        }
        let bare = sine_rms(60.0, |x| echo.process([x, x])[0]);
        assert!(
            (through / bare - 1.0).abs() < 0.05,
            "the reverb HPF must not touch the echo (rack={through}, bare={bare})"
        );
    }

    #[test]
    fn switching_reverb_type_never_resurfaces_a_stale_tail() {
        for first in [0.0f32, 1.0] {
            let params = ParamStore::new();
            params.set(ParamId::ECHO_RETURN, 0.0);
            params.set(ParamId::REVERB_DECAY, 1.0);
            params.set(ParamId::REVERB_RETURN, 1.0);
            params.set(ParamId::REVERB_PRE_DELAY_MS, 0.0);
            params.set(ParamId::REVERB_TYPE, first);

            let mut rack = SoundSystemFxRack::new(SR);
            rack.set_targets(&params, 0.3);
            settle(&mut rack, 24_000);
            for index in 0..4_800 {
                let x = (TAU * 700.0 * index as f32 / SR).sin() * 0.8;
                rack.process([0.0, 0.0], [x, x]);
            }
            let tail = (0..4_800)
                .map(|_| rack.process([0.0, 0.0], [0.0, 0.0]).reverb_peak)
                .fold(0.0f32, f32::max);
            assert!(
                tail > 0.01,
                "type {first}: expected a ringing tail, got {tail}"
            );

            params.set(ParamId::REVERB_TYPE, 1.0 - first);
            rack.set_targets(&params, 0.3);
            settle(&mut rack, 24_000);

            params.set(ParamId::REVERB_TYPE, first);
            rack.set_targets(&params, 0.3);
            let stale = (0..24_000)
                .map(|_| rack.process([0.0, 0.0], [0.0, 0.0]).reverb_peak)
                .fold(0.0f32, f32::max);
            assert!(
                stale < 1.0e-5,
                "type {first}: stale tail returned at {stale}"
            );
        }
    }

    fn assert_clean_fx_output(out: FxRackOutput, context: &str) {
        for sample in [out.wet[0], out.wet[1], out.echo_peak, out.reverb_peak] {
            assert!(sample.is_finite(), "{context}: non-finite sample {sample}");
            assert!(
                !sample.is_subnormal(),
                "{context}: subnormal/denormal sample {sample:e}"
            );
        }
    }

    #[test]
    fn fx_stays_bounded_and_flushes_tails_across_rates() {
        {
            // Stress max feedback saturation cross feed across sample rates.
            const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];

            for rate in RATES {
                let params = ParamStore::new();
                params.set(ParamId::ECHO_TIME_MS, 25.0);
                params.set(ParamId::ECHO_FEEDBACK, 1.05);
                params.set(ParamId::ECHO_SATURATION, 1.0);
                params.set(ParamId::ECHO_TONE, 1.0);
                params.set(ParamId::ECHO_MODULATION, 1.0);
                params.set_bool(ParamId::ECHO_PING_PONG, true);
                params.set(ParamId::ECHO_RETURN, 1.5);
                params.set(ParamId::ECHO_TO_REVERB_SEND, 1.0);
                params.set(ParamId::REVERB_DECAY, 1.0);
                params.set(ParamId::REVERB_DAMPING, 0.0);
                params.set(ParamId::REVERB_TONE, 1.0);
                params.set(ParamId::REVERB_PRE_DELAY_MS, 120.0);
                params.set(ParamId::REVERB_RETURN, 1.5);
                params.set(ParamId::FX_RETURN_LEVEL, 1.0);
                params.set_bool(ParamId::FX_RETURN_KILL, false);

                let mut rack = SoundSystemFxRack::new(rate);
                rack.set_targets(&params, 0.025);

                // A long run at the engine rate catches slow growth in the feedback loops.
                let seconds = if rate == SR { 5.0 } else { 2.0 };
                let total_frames = (rate * seconds) as usize;
                let burst_frames = (rate * 0.25) as usize;
                let mut peak = 0.0f32;

                for index in 0..total_frames {
                    let tone = if index < burst_frames {
                        (TAU * 220.0 * index as f32 / rate).sin() * 0.9
                    } else if index == burst_frames + 10 {
                        // Inject denormal and non-finite edge inputs mid-tail.
                        1.0e-42_f32
                    } else if index == burst_frames + 20 {
                        f32::NAN
                    } else {
                        0.0
                    };
                    let out = rack.process([tone, tone], [tone * 0.5, tone * 0.5]);
                    assert_clean_fx_output(out, "max_feedback_stress");
                    peak = peak.max(out.wet[0].abs().max(out.wet[1].abs()));
                }
                assert!(
                    peak > 0.1 && peak < 8.0,
                    "rate={rate}: unexpected peak {peak}"
                );
            }
        }
        {
            // Kill toggles stay clean and global stop flushes ringing tails across sample rates.
            const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];

            for rate in RATES {
                let params = ParamStore::new();
                params.set(ParamId::ECHO_TIME_MS, 35.0);
                params.set(ParamId::ECHO_FEEDBACK, 0.95);
                params.set(ParamId::ECHO_SATURATION, 0.8);
                params.set(ParamId::ECHO_TO_REVERB_SEND, 0.8);
                params.set(ParamId::ECHO_RETURN, 1.2);
                params.set(ParamId::REVERB_DECAY, 0.95);
                params.set(ParamId::REVERB_PRE_DELAY_MS, 40.0);
                params.set(ParamId::REVERB_RETURN, 1.2);
                params.set(ParamId::FX_RETURN_LEVEL, 1.0);

                let mut rack = SoundSystemFxRack::new(rate);

                // Rapidly toggle FX_RETURN_KILL every 64 frames under heavy drive.
                for block in 0..120 {
                    params.set_bool(ParamId::FX_RETURN_KILL, block % 2 == 1);
                    rack.set_targets(&params, 0.035);
                    for frame in 0..64 {
                        let idx = block * 64 + frame;
                        let x = (TAU * 330.0 * idx as f32 / rate).sin() * 0.7;
                        let out = rack.process([x, -x], [x * 0.5, x * 0.5]);
                        assert_clean_fx_output(out, "rapid_fx_return_kill");
                    }
                }

                // Un-kill and drive signal. The tail must keep ringing once the input stops.
                params.set_bool(ParamId::FX_RETURN_KILL, false);
                rack.set_targets(&params, 0.035);
                let drive = |rack: &mut SoundSystemFxRack| {
                    for index in 0..2_048 {
                        let x = (TAU * 440.0 * index as f32 / rate).sin() * 0.7;
                        let out = rack.process([x, x], [x, x]);
                        assert_clean_fx_output(out, "pre_mid_signal_clear");
                    }
                };
                drive(&mut rack);
                let mut tail = 0.0f32;
                for _ in 0..9_600 {
                    let out = rack.process([0.0, 0.0], [0.0, 0.0]);
                    assert_clean_fx_output(out, "ringing_tail");
                    tail = tail.max(out.wet[0].abs().max(out.wet[1].abs()));
                }
                assert!(tail > 0.05, "rate={rate}: no audible tail, got {tail}");

                // Global Stop clears the rack in the middle of a signal.
                drive(&mut rack);
                rack.clear();

                // Immediately after mid-signal clear with zero input, wet output must be exact zero.
                let mut residual = 0.0f32;
                for _ in 0..2_048 {
                    let out = rack.process([0.0, 0.0], [0.0, 0.0]);
                    assert_clean_fx_output(out, "post_mid_signal_clear");
                    residual = residual.max(out.wet[0].abs().max(out.wet[1].abs()));
                }
                assert_eq!(
                    residual, 0.0,
                    "rate={rate}: mid-signal clear() must flush all tails to exact zero, got {residual}"
                );
            }
        }
    }
}
