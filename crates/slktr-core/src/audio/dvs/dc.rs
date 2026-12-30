//! Stereo DC blocker for raw timecode capture.

use std::f64::consts::TAU;

const CUTOFF_HZ: f64 = 10.0;

/// Largest sample magnitude the DVS chain accepts (+36 dBFS). No converter gets near this, and
/// the bound stops one corrupt sample from ringing through the filters for seconds.
const MAX_INPUT: f64 = 64.0;

/// Replaces non-finite and subnormal-range samples with silence and bounds corrupt spikes.
#[inline]
pub(super) fn sanitize(sample: f32) -> f64 {
    if sample.is_finite() {
        flush(f64::from(sample)).clamp(-MAX_INPUT, MAX_INPUT)
    } else {
        0.0
    }
}

/// Flushes vanishing filter state to zero to prevent x86 denormal stalls during silence.
#[inline]
pub(super) fn flush(value: f64) -> f64 {
    if value.abs() < 1.0e-20 { 0.0 } else { value }
}

/// First-order 10 Hz high-pass that removes converter and preamp DC offset.
///
/// Both channels share one response, so the quadrature between them is unchanged.
#[derive(Clone, Copy, Debug)]
pub struct DcBlocker {
    coeff: f64,
    gain: f64,
    offset: [f64; 2],
}

impl DcBlocker {
    pub fn new(sample_rate: u32) -> Self {
        let coeff = 1.0 - (-TAU * CUTOFF_HZ / f64::from(sample_rate.max(8_000))).exp();
        Self {
            coeff,
            // Unity gain at Nyquist, which puts the carrier band within 0.001 dB of unity.
            gain: 1.0 - coeff * 0.5,
            offset: [0.0; 2],
        }
    }

    #[inline]
    pub fn process(&mut self, left: f32, right: f32) -> (f32, f32) {
        let [left_offset, right_offset] = &mut self.offset;
        (
            Self::channel(self.coeff, self.gain, left_offset, left),
            Self::channel(self.coeff, self.gain, right_offset, right),
        )
    }

    #[inline]
    fn channel(coeff: f64, gain: f64, offset: &mut f64, input: f32) -> f32 {
        let high = sanitize(input) - *offset;
        *offset = flush(*offset + coeff * high);
        flush(high * gain) as f32
    }

    pub fn reset(&mut self) {
        self.offset = [0.0; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dc_blocker_keeps_carrier_and_survives_hostile_input() {
        {
            // Removes dc and keeps the carrier.
            for rate in [44_100_u32, 48_000, 96_000] {
                let mut blocker = DcBlocker::new(rate);
                let (mut mean, mut energy) = ([0.0_f64; 2], [0.0_f64; 2]);
                // Measure the last whole second, so it holds exactly 1,000 carrier cycles.
                for n in 0..rate * 2 {
                    let (sin, cos) = (TAU * 1_000.0 * f64::from(n) / f64::from(rate)).sin_cos();
                    let (l, r) =
                        blocker.process((0.5 * cos + 0.3) as f32, (0.5 * sin - 0.2) as f32);
                    if n >= rate {
                        for (i, y) in [f64::from(l), f64::from(r)].into_iter().enumerate() {
                            mean[i] += y / f64::from(rate);
                            energy[i] += y * y / f64::from(rate);
                        }
                    }
                }
                for i in 0..2 {
                    assert!(mean[i].abs() < 1.0e-4, "{rate}: residual DC {}", mean[i]);
                    let gain_db = 10.0 * (energy[i] / 0.125).log10();
                    assert!(gain_db.abs() < 0.01, "{rate}: carrier gain {gain_db} dB");
                }
            }
        }
        {
            // Hostile input stays finite and silence settles to zero.
            let mut blocker = DcBlocker::new(48_000);
            for bad in [
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::MAX,
                f32::MIN,
                f32::from_bits(1),
            ] {
                let (l, r) = blocker.process(bad, -bad);
                assert!(l.is_finite() && r.is_finite());
            }
            for _ in 0..48_000 * 2 {
                blocker.process(0.0, 0.0);
            }
            assert_eq!(blocker.offset, [0.0; 2]);
            assert_eq!(blocker.process(1.0e-30, f32::NAN), (0.0, 0.0));
        }
    }
}
