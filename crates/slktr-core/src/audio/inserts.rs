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
/// The colour filter is exactly dry inside this fraction of centre travel, then reaches 100%
/// wet within [`COLOR_WET_RAMP`]. Mid-sweep is fully filtered instead of a 50/50 parallel blend
/// that would comb-filter the dry and filtered signals.
const COLOR_WET_DEADZONE: f32 = 0.03;
const COLOR_WET_RAMP: f32 = 0.02;
const COLOR_WET_EPSILON: f32 = 1.0e-5;
const GLUE_RATIO: f32 = 4.0;
const GLUE_ATTACK_SECONDS: f32 = 0.012;
const GLUE_RELEASE_SECONDS: f32 = 0.16;

pub struct Inserts {
    sample_rate: f32,
    color_amount: Smoothed,
    color_sweep: Smoothed,
    color_wet: Smoothed,
    color_active: bool,
    color_low: [StateVariableFilter; 2],
    color_high: [StateVariableFilter; 2],
    color_k: Smoothed,
    glue_mix: Smoothed,
    glue_threshold: Smoothed,
    glue_env: f32,
    glue_gain: f32,
    glue_attack: f32,
    glue_release: f32,
}

impl Inserts {
    pub fn new() -> Self {
        Self::with_sample_rate(ENGINE_RATE)
    }

    pub fn with_sample_rate(rate: u32) -> Self {
        let sample_rate = rate as f32;
        let sweep = ParamId::COLOR_FILTER_SWEEP.spec().default;
        let q = ParamId::COLOR_FILTER_RESONANCE.spec().default;
        let threshold_db = ParamId::BUS_GLUE_THRESHOLD_DB.spec().default;
        let (attack, release) = ballistics(rate);
        Self {
            sample_rate,
            color_amount: Smoothed::at_rate(0.0, 0.002, sample_rate),
            color_sweep: Smoothed::at_rate(sweep, 0.002, sample_rate),
            color_wet: Smoothed::at_rate(0.0, 0.01, sample_rate),
            color_active: false,
            color_low: [StateVariableFilter::default(); 2],
            color_high: [StateVariableFilter::default(); 2],
            color_k: Smoothed::at_rate(1.0 / q.max(0.2), 0.002, sample_rate),
            glue_mix: Smoothed::at_rate(0.0, 0.002, sample_rate),
            glue_threshold: Smoothed::at_rate(db_to_gain(threshold_db), 0.002, sample_rate),
            glue_env: 0.0,
            glue_gain: 1.0,
            glue_attack: attack,
            glue_release: release,
        }
    }

    pub fn set_targets(&mut self, params: &ParamStore) {
        let color_on = params.get_bool(ParamId::COLOR_FILTER_ENABLED);
        let sweep = params.get(ParamId::COLOR_FILTER_SWEEP).clamp(-1.0, 1.0);
        let resonance = params.get(ParamId::COLOR_FILTER_RESONANCE).clamp(0.2, 12.0);
        self.color_amount.set(if color_on { 1.0 } else { 0.0 });
        self.color_sweep.set(sweep);
        self.color_k.set(1.0 / resonance);

        let glue_on = params.get_bool(ParamId::BUS_GLUE_ENABLED);
        self.glue_mix.set(if glue_on {
            params.get(ParamId::BUS_GLUE_MIX).clamp(0.0, 1.0)
        } else {
            0.0
        });
        let threshold_db = params.get(ParamId::BUS_GLUE_THRESHOLD_DB).clamp(-48.0, 0.0);
        self.glue_threshold.set(db_to_gain(threshold_db));
    }

    /// Applies the colour filter followed by bus glue. Kept for focused DSP tests; the engine
    /// calls the two stages separately so the FX clean bypass rejoins before the glue.
    #[cfg(test)]
    #[inline]
    fn process(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let filtered = self.process_color(frame);
        self.process_glue(filtered).0
    }

    #[inline]
    pub fn process_color(&mut self, mut frame: [f32; 2]) -> [f32; 2] {
        let enabled = self.color_amount.next();
        let sweep = self.color_sweep.next();
        self.color_wet.set(color_wet_target(sweep) * enabled);
        let wet = self.color_wet.next();
        if wet <= COLOR_WET_EPSILON {
            // Parked at centre or disabled: drain any residual filter energy so a later sweep
            // cannot burst a stale resonant state back into the mix.
            if self.color_active {
                for filter in &mut self.color_low {
                    filter.reset();
                }
                for filter in &mut self.color_high {
                    filter.reset();
                }
                self.color_active = false;
            }
            return frame;
        }
        self.color_active = true;
        let color_k = self.color_k.next();
        let (low_hz, high_hz) = color_cutoffs(sweep);
        let low_g = svf_g(self.sample_rate, low_hz);
        let high_g = svf_g(self.sample_rate, high_hz);
        let (low_left, _, _) = self.color_low[0].process(frame[0], low_g, color_k);
        let (_, high_left, _) = self.color_high[0].process(frame[0], high_g, color_k);
        let (low_right, _, _) = self.color_low[1].process(frame[1], low_g, color_k);
        let (_, high_right, _) = self.color_high[1].process(frame[1], high_g, color_k);
        let filtered = if sweep < 0.0 {
            [low_left, low_right]
        } else {
            [high_left, high_right]
        };
        frame[0] += (filtered[0] - frame[0]) * wet;
        frame[1] += (filtered[1] - frame[1]) * wet;
        frame
    }

    /// Runs bus glue and returns the frame plus the applied gain reduction in dB. The engine
    /// runs this after the per-deck FX clean bypass has rejoined the mix.
    #[inline]
    pub fn process_glue(&mut self, frame: [f32; 2]) -> ([f32; 2], f32) {
        let mix = self.glue_mix.next();
        // Keep the detector and gain computer tracking even while the blend is closed, so
        // re-engaging the glue never starts from a stale envelope.
        let detect = frame[0].abs().max(frame[1].abs());
        let coeff = if detect > self.glue_env {
            self.glue_attack
        } else {
            self.glue_release
        };
        let env = self.glue_env + coeff * (detect - self.glue_env);
        self.glue_env = if env < 1.0e-20 { 0.0 } else { env };
        let threshold = self.glue_threshold.next();
        if mix <= 0.000_01 {
            self.glue_gain = 1.0;
            return (frame, 0.0);
        }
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
        let applied_gain = 1.0 + (self.glue_gain - 1.0) * mix;
        let reduction_db = if applied_gain < 0.999_99 {
            -20.0 * applied_gain.max(1.0e-6).log10()
        } else {
            0.0
        };
        let compressed = [frame[0] * self.glue_gain, frame[1] * self.glue_gain];
        (
            [
                frame[0] + (compressed[0] - frame[0]) * mix,
                frame[1] + (compressed[1] - frame[1]) * mix,
            ],
            reduction_db,
        )
    }

    #[cfg(test)]
    pub fn color_blend(&self) -> f32 {
        self.color_wet.current()
    }
}

impl Default for Inserts {
    fn default() -> Self {
        Self::new()
    }
}

/// Narrow, fast wet ramp: exact dry through [`COLOR_WET_DEADZONE`], then 100% wet by
/// [`COLOR_WET_DEADZONE`] + [`COLOR_WET_RAMP`]. No parallel dry/wet blend survives across the
/// usable sweep, so mid-sweep cannot comb-filter.
fn color_wet_target(sweep: f32) -> f32 {
    let travel = (sweep.abs() - COLOR_WET_DEADZONE) / COLOR_WET_RAMP;
    let travel = travel.clamp(0.0, 1.0);
    travel * travel * (3.0 - 2.0 * travel)
}

/// Maps the bipolar sweep to the low-pass and high-pass corners.
///
/// Negative travel sweeps the resonant low-pass exponentially from 20 kHz down to 80 Hz;
/// positive travel sweeps the resonant high-pass from 20 Hz up to 4 kHz. Centre leaves both
/// filters parked at their neutral ends, and the wet blend goes to zero.
pub fn color_cutoffs(sweep: f32) -> (f32, f32) {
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
    fn colour_filter_is_neutral_at_centre_and_resets_cleanly() {
        {
            // Colour filter sweep mapping and wet ramp.
            let (low, high) = color_cutoffs(0.0);
            assert!(
                (low - COLOR_LP_MAX_HZ).abs() < 0.01,
                "centre low-pass should park at {COLOR_LP_MAX_HZ} Hz, got {low}"
            );
            assert!(
                (high - COLOR_HP_MIN_HZ).abs() < 0.01,
                "centre high-pass should park at {COLOR_HP_MIN_HZ} Hz, got {high}"
            );
            let (low, _) = color_cutoffs(-1.0);
            assert!(
                (low - COLOR_MIN_HZ).abs() < 0.01,
                "full low sweep should reach {COLOR_MIN_HZ} Hz, got {low}"
            );
            let (_, high) = color_cutoffs(1.0);
            assert!(
                (high - COLOR_HP_MAX_HZ).abs() < 0.01,
                "full high sweep should reach {COLOR_HP_MAX_HZ} Hz, got {high}"
            );

            assert_eq!(settled_blend(0.0), 0.0, "centre should be exactly dry");
            assert_eq!(settled_blend(0.03), 0.0, "3% stays inside the deadzone");
            let edge = settled_blend(0.04);
            assert!(
                (0.35..=0.65).contains(&edge),
                "the ramp should be mid-way at 4% travel, got {edge}"
            );
            for sweep in [-0.05, -0.2, -0.5, -1.0, 0.05, 0.5, 1.0] {
                let blend = settled_blend(sweep);
                assert!(
                    blend > 0.999,
                    "sweep {sweep} should be fully wet, got {blend}"
                );
            }
        }
        {
            // Colour filter is exactly neutral at centre.
            let params = ParamStore::new();
            params.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
            let mut inserts = Inserts::new();
            inserts.set_targets(&params);
            for _ in 0..512 {
                let output = inserts.process([0.25, -0.25]);
                assert_eq!(output, [0.25, -0.25]);
            }
        }
        {
            // Centre reset drains stale filter energy and thumps nothing.
            let params = ParamStore::new();
            params.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
            params.set(ParamId::COLOR_FILTER_SWEEP, -0.9);
            params.set(ParamId::COLOR_FILTER_RESONANCE, 8.0);
            let mut inserts = Inserts::new();
            inserts.set_targets(&params);
            for frame in 0..24_000 {
                let sample = (std::f32::consts::TAU * 440.0 * frame as f32 / 48_000.0).sin() * 0.5;
                let _ = inserts.process_color([sample, sample]);
            }
            assert!(
                inserts
                    .color_low
                    .iter()
                    .any(|filter| filter.energy() > 1.0e-3),
                "the resonant sweep should leave live integrator state"
            );

            params.set(ParamId::COLOR_FILTER_SWEEP, 0.0);
            inserts.set_targets(&params);
            for _ in 0..48_000 {
                let _ = inserts.process_color([0.0, 0.0]);
            }
            assert_eq!(inserts.color_blend(), 0.0);
            assert!(
                inserts
                    .color_low
                    .iter()
                    .chain(inserts.color_high.iter())
                    .all(|filter| filter.energy() == 0.0),
                "both L/R SVFs must be reset when the wet blend settles to zero"
            );

            // A step after the park must pass exactly dry; no decaying filter tail may escape.
            for _ in 0..16 {
                assert_eq!(inserts.process_color([0.3, -0.2]), [0.3, -0.2]);
                assert_eq!(inserts.process([0.3, -0.2]), [0.3, -0.2]);
            }
        }
    }

    fn settled_blend(sweep: f32) -> f32 {
        let params = ParamStore::new();
        params.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
        params.set(ParamId::COLOR_FILTER_SWEEP, sweep);
        let mut inserts = Inserts::new();
        inserts.set_targets(&params);
        for _ in 0..4_800 {
            let _ = inserts.process_color([0.0, 0.0]);
        }
        inserts.color_blend()
    }

    #[test]
    fn inserts_reduce_and_time_the_same_across_rates() {
        {
            // Bus glue reduces hot signal and reports gain reduction.
            let params = ParamStore::new();
            params.set_bool(ParamId::BUS_GLUE_ENABLED, true);
            params.set(ParamId::BUS_GLUE_THRESHOLD_DB, -30.0);
            params.set(ParamId::BUS_GLUE_MIX, 1.0);
            let mut inserts = Inserts::new();
            inserts.set_targets(&params);
            let mut output = [0.0; 2];
            let mut reduction = 0.0f32;
            for _ in 0..48_000 {
                let (frame, gr) = inserts.process_glue([0.7, 0.7]);
                output = frame;
                reduction = reduction.max(gr);
            }
            assert!(output[0] < 0.65, "glue should pull a hot DC signal down");
            assert!(output[0] > 0.0, "glue output should stay non-silent");
            assert!(
                reduction > 1.0,
                "glue should report real gain reduction, got {reduction} dB"
            );
        }
        {
            // Compressor times and colour filter match across rates.
            let mut attack_ms = [0.0f64; 2];
            let mut release_ms = [0.0f64; 2];
            let mut filter_gain = [0.0f32; 2];
            for (slot, rate) in [44_100u32, 48_000].into_iter().enumerate() {
                let params = ParamStore::new();
                params.set_bool(ParamId::BUS_GLUE_ENABLED, true);
                params.set(ParamId::BUS_GLUE_MIX, 1.0);
                params.set(ParamId::BUS_GLUE_THRESHOLD_DB, -30.0);
                let mut inserts = Inserts::with_sample_rate(rate);
                inserts.set_targets(&params);
                for _ in 0..((rate as f32 * 0.5) as usize) {
                    let _ = inserts.process_glue([0.0, 0.0]);
                }
                let mut attack_frames = None;
                for frame in 0..(rate as usize) {
                    let (_, gr) = inserts.process_glue([0.7, 0.7]);
                    if gr >= 3.0 {
                        attack_frames = Some(frame + 1);
                        break;
                    }
                }
                attack_ms[slot] = attack_frames.expect("glue never compressed") as f64 * 1_000.0
                    / f64::from(rate);
                let mut release_frames = None;
                for frame in 0..(rate * 2) {
                    let (_, gr) = inserts.process_glue([0.0, 0.0]);
                    if gr <= 1.0 {
                        release_frames = Some(frame + 1);
                        break;
                    }
                }
                release_ms[slot] =
                    release_frames.expect("glue never released") as f64 * 1_000.0 / f64::from(rate);

                let color = ParamStore::new();
                color.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
                color.set(
                    ParamId::COLOR_FILTER_RESONANCE,
                    std::f32::consts::FRAC_1_SQRT_2,
                );
                color.set(ParamId::COLOR_FILTER_SWEEP, -0.5425);
                let mut filter = Inserts::with_sample_rate(rate);
                filter.set_targets(&color);
                let frames = (rate as f32 * 0.5) as usize;
                let mut energy = 0.0f64;
                let rate_f = rate as f32;
                for index in 0..frames {
                    let x = (std::f32::consts::TAU * 1_000.0 * index as f32 / rate_f).sin() * 0.5;
                    let out = filter.process_color([x, x]);
                    if index >= frames / 2 {
                        energy += f64::from(out[0]) * f64::from(out[0]);
                    }
                }
                let rms = (energy / (frames / 2) as f64).sqrt();
                filter_gain[slot] = (rms / f64::from(0.5 / std::f32::consts::SQRT_2)) as f32;
            }
            let attack_diff = (attack_ms[0] - attack_ms[1]).abs() / attack_ms[1];
            assert!(
                attack_diff < 0.03,
                "glue attack differed by {:.2}%: {attack_ms:?} ms",
                attack_diff * 100.0
            );
            let release_diff = (release_ms[0] - release_ms[1]).abs() / release_ms[1];
            assert!(
                release_diff < 0.03,
                "glue release differed by {:.2}%: {release_ms:?} ms",
                release_diff * 100.0
            );
            let target = std::f32::consts::FRAC_1_SQRT_2;
            assert!(
                (filter_gain[0] - target).abs() < 0.03 && (filter_gain[1] - target).abs() < 0.03,
                "colour low-pass should be -3 dB at its cutoff: {filter_gain:?}"
            );
            let filter_diff = (filter_gain[0] - filter_gain[1]).abs() / filter_gain[1];
            assert!(
                filter_diff < 0.02,
                "colour filter -3 dB point differed by {:.2}%: {filter_gain:?}",
                filter_diff * 100.0
            );
        }
    }
}
