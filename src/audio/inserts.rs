//! Master inserts: a DJM-style bipolar colour filter followed by a parallel bus glue
//! compressor.
//!
//! Both processors are click-free: enabling a module, sweeping the colour control and changing
//! the glue blend all crossfade through one-pole smoothers. Coefficients are refreshed at block
//! boundaries and every buffer is allocated in `new`, so the render callback never touches the
//! heap.

use super::biquad::Smoothed;
use super::svf::{StateVariableFilter, svf_g};
use super::track::ENGINE_RATE;
use crate::params::{ParamId, ParamStore};

const COLOR_MIN_HZ: f32 = 80.0;
const COLOR_LP_MAX_HZ: f32 = 20_000.0;
const COLOR_HP_MIN_HZ: f32 = 20.0;
const COLOR_HP_MAX_HZ: f32 = 4_000.0;
const GLUE_RATIO: f32 = 4.0;
const GLUE_ATTACK_SECONDS: f32 = 0.012;
const GLUE_RELEASE_SECONDS: f32 = 0.16;

pub(super) struct Inserts {
    color_amount: Smoothed,
    color_sweep: Smoothed,
    color_low: [StateVariableFilter; 2],
    color_high: [StateVariableFilter; 2],
    color_low_g: f32,
    color_high_g: f32,
    color_k: f32,
    glue_mix: Smoothed,
    glue_threshold_db: f32,
    glue_env: f32,
    glue_gain: f32,
    glue_attack: f32,
    glue_release: f32,
}

impl Inserts {
    pub(super) fn new() -> Self {
        let sweep = ParamId::COLOR_FILTER_SWEEP.spec().default;
        let q = ParamId::COLOR_FILTER_RESONANCE.spec().default;
        let (low_hz, high_hz) = color_cutoffs(sweep);
        let (attack, release) = ballistics(ENGINE_RATE);
        Self {
            color_amount: Smoothed::with_coeff(0.0, 0.002),
            color_sweep: Smoothed::with_coeff(sweep, 0.002),
            color_low: [StateVariableFilter::default(); 2],
            color_high: [StateVariableFilter::default(); 2],
            color_low_g: svf_g(ENGINE_RATE as f32, low_hz),
            color_high_g: svf_g(ENGINE_RATE as f32, high_hz),
            color_k: 1.0 / q.max(0.2),
            glue_mix: Smoothed::with_coeff(0.0, 0.002),
            glue_threshold_db: ParamId::BUS_GLUE_THRESHOLD_DB.spec().default,
            glue_env: 0.0,
            glue_gain: 1.0,
            glue_attack: attack,
            glue_release: release,
        }
    }

    pub(super) fn set_targets(&mut self, params: &ParamStore) {
        let color_on = params.get_bool(ParamId::COLOR_FILTER_ENABLED);
        let sweep = params.get(ParamId::COLOR_FILTER_SWEEP).clamp(-1.0, 1.0);
        let resonance = params.get(ParamId::COLOR_FILTER_RESONANCE).clamp(0.2, 12.0);
        self.color_amount.set(if color_on { 1.0 } else { 0.0 });
        self.color_sweep.set(sweep);
        self.color_k = 1.0 / resonance;
        let (low_hz, high_hz) = color_cutoffs(sweep);
        self.color_low_g = svf_g(ENGINE_RATE as f32, low_hz);
        self.color_high_g = svf_g(ENGINE_RATE as f32, high_hz);

        let glue_on = params.get_bool(ParamId::BUS_GLUE_ENABLED);
        self.glue_mix.set(if glue_on {
            params.get(ParamId::BUS_GLUE_MIX).clamp(0.0, 1.0)
        } else {
            0.0
        });
        self.glue_threshold_db = params.get(ParamId::BUS_GLUE_THRESHOLD_DB).clamp(-48.0, 0.0);
    }

    #[inline]
    pub(super) fn process(&mut self, mut frame: [f32; 2]) -> [f32; 2] {
        frame = self.process_color(frame);
        self.process_glue(frame)
    }

    #[inline]
    fn process_color(&mut self, mut frame: [f32; 2]) -> [f32; 2] {
        let sweep = self.color_sweep.next();
        let amount = self.color_amount.next() * sweep.abs();
        if amount <= 0.000_01 {
            return frame;
        }
        let (low_left, _, _) = self.color_low[0].process(frame[0], self.color_low_g, self.color_k);
        let (_, high_left, _) =
            self.color_high[0].process(frame[0], self.color_high_g, self.color_k);
        let (low_right, _, _) = self.color_low[1].process(frame[1], self.color_low_g, self.color_k);
        let (_, high_right, _) =
            self.color_high[1].process(frame[1], self.color_high_g, self.color_k);
        let wet = if sweep < 0.0 {
            [low_left, low_right]
        } else {
            [high_left, high_right]
        };
        frame[0] += (wet[0] - frame[0]) * amount;
        frame[1] += (wet[1] - frame[1]) * amount;
        frame
    }

    #[inline]
    fn process_glue(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let mix = self.glue_mix.next();
        // Keep the detector and gain computer tracking even while the blend is closed, so
        // re-engaging the glue never starts from a stale envelope.
        let detect = frame[0].abs().max(frame[1].abs());
        let coeff = if detect > self.glue_env {
            self.glue_attack
        } else {
            self.glue_release
        };
        self.glue_env += coeff * (detect - self.glue_env);
        let threshold = db_to_gain(self.glue_threshold_db);
        let desired = if self.glue_env > threshold && self.glue_env > 0.0 {
            (threshold / self.glue_env).powf(1.0 - 1.0 / GLUE_RATIO)
        } else {
            1.0
        };
        let gain_coeff = if desired < self.glue_gain {
            self.glue_attack
        } else {
            self.glue_release
        };
        self.glue_gain += gain_coeff * (desired - self.glue_gain);
        if mix <= 0.000_01 {
            return frame;
        }
        let compressed = [frame[0] * self.glue_gain, frame[1] * self.glue_gain];
        [
            frame[0] + (compressed[0] - frame[0]) * mix,
            frame[1] + (compressed[1] - frame[1]) * mix,
        ]
    }
}

/// Maps the bipolar sweep to the low-pass and high-pass corners.
///
/// Negative travel sweeps the resonant low-pass exponentially from 20 kHz down to 80 Hz;
/// positive travel sweeps the resonant high-pass from 20 Hz up to 4 kHz. Centre leaves both
/// filters parked at their neutral ends, and the wet blend goes to zero.
fn color_cutoffs(sweep: f32) -> (f32, f32) {
    let sweep = sweep.clamp(-1.0, 1.0);
    let low = if sweep < 0.0 {
        COLOR_MIN_HZ * (COLOR_LP_MAX_HZ / COLOR_MIN_HZ).powf(1.0 + sweep)
    } else {
        COLOR_LP_MAX_HZ
    };
    let high = if sweep > 0.0 {
        COLOR_HP_MIN_HZ * (COLOR_HP_MAX_HZ / COLOR_HP_MIN_HZ).powf(sweep)
    } else {
        COLOR_HP_MIN_HZ
    };
    (low, high)
}

fn ballistics(sample_rate: u32) -> (f32, f32) {
    let sample_rate = sample_rate as f32;
    (
        1.0 - (-1.0 / (GLUE_ATTACK_SECONDS * sample_rate)).exp(),
        1.0 - (-1.0 / (GLUE_RELEASE_SECONDS * sample_rate)).exp(),
    )
}

fn db_to_gain(db: f32) -> f32 {
    10.0f32.powf(db / 20.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_maps_to_the_documented_corners() {
        let (low, high) = color_cutoffs(0.0);
        assert!((low - COLOR_LP_MAX_HZ).abs() < 0.01);
        assert!((high - COLOR_HP_MIN_HZ).abs() < 0.01);
        let (low, _) = color_cutoffs(-1.0);
        assert!((low - COLOR_MIN_HZ).abs() < 0.01);
        let (_, high) = color_cutoffs(1.0);
        assert!((high - COLOR_HP_MAX_HZ).abs() < 0.01);
    }

    #[test]
    fn colour_filter_is_exactly_neutral_at_centre() {
        let params = ParamStore::new();
        params.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
        let mut inserts = Inserts::new();
        inserts.set_targets(&params);
        for _ in 0..512 {
            let output = inserts.process([0.25, -0.25]);
            assert_eq!(output, [0.25, -0.25]);
        }
    }

    #[test]
    fn bus_glue_reduces_a_hot_signal_when_engaged() {
        let params = ParamStore::new();
        params.set_bool(ParamId::BUS_GLUE_ENABLED, true);
        params.set(ParamId::BUS_GLUE_THRESHOLD_DB, -30.0);
        params.set(ParamId::BUS_GLUE_MIX, 1.0);
        let mut inserts = Inserts::new();
        inserts.set_targets(&params);
        let mut output = [0.0; 2];
        for _ in 0..48_000 {
            output = inserts.process([0.7, 0.7]);
        }
        assert!(output[0] < 0.65, "glue should pull a hot DC signal down");
        assert!(output[0] > 0.0);
    }
}
