//! Post-filter master effects, with smoothed dry/wet transitions.

use super::biquad::Smoothed;
use super::track::ENGINE_RATE;
use crate::params::{ParamId, ParamStore};
use std::f32::consts::TAU;

pub(super) struct Inserts {
    drive: Smoothed,
    drive_mix: Smoothed,
    tremolo_rate: Smoothed,
    tremolo_depth: Smoothed,
    phase: f32,
}

impl Inserts {
    pub(super) fn new() -> Self {
        Self {
            drive: Smoothed::new(drive_amount(ParamId::DUB_DRIVE_AMOUNT.spec().default)),
            drive_mix: Smoothed::new(0.0),
            tremolo_rate: Smoothed::new(ParamId::TREMOLO_RATE_HZ.spec().default),
            tremolo_depth: Smoothed::new(0.0),
            phase: 0.0,
        }
    }

    pub(super) fn set_targets(&mut self, params: &ParamStore) {
        self.drive
            .set(drive_amount(params.get(ParamId::DUB_DRIVE_AMOUNT)));
        self.drive_mix
            .set(if params.get_bool(ParamId::DUB_DRIVE_ENABLED) {
                params.get(ParamId::DUB_DRIVE_MIX)
            } else {
                0.0
            });
        self.tremolo_rate.set(params.get(ParamId::TREMOLO_RATE_HZ));
        self.tremolo_depth
            .set(if params.get_bool(ParamId::TREMOLO_ENABLED) {
                params.get(ParamId::TREMOLO_DEPTH)
            } else {
                0.0
            });
    }

    #[inline]
    pub(super) fn process(&mut self, mut frame: [f32; 2]) -> [f32; 2] {
        let drive = self.drive.next();
        let mix = self.drive_mix.next();
        if mix > 0.00001 {
            for sample in &mut frame {
                // Boost low levels and soften peaks; 0 dB drive leaves the signal unchanged.
                let saturated = *sample * (1.0 + 0.5 * drive) / (1.0 + drive * sample.abs());
                *sample += (saturated - *sample) * mix;
            }
        }

        let rate = self.tremolo_rate.next();
        let depth = self.tremolo_depth.next();
        if depth > 0.00001 {
            let gain = 1.0 - depth * (1.0 - (TAU * self.phase).cos()) * 0.5;
            frame = [frame[0] * gain, frame[1] * gain];
            self.phase += rate / ENGINE_RATE as f32;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            }
        }
        frame
    }
}

fn drive_amount(db: f32) -> f32 {
    10.0f32.powf(db / 20.0) - 1.0
}
