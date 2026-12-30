//! Software phono correction for a turntable on a LIVE deck.

use slktr_core::audio::dvs::{DcBlocker, PhonoEq, RiaaEq};

/// Length of the switch crossfade, in seconds.
const FADE_SECS: f32 = 0.020;

/// Switches the RIAA curve in and out of a LIVE input without a click.
///
/// Lives in the output callback: `process` and `set_enabled` never allocate or lock.
pub(super) struct LiveRiaa {
    enabled: bool,
    /// Current blend weight: 0 is the plain input, 1 is the corrected sound.
    mix: f32,
    /// Mix change per sample for a 20 ms fade at the current rate.
    fade_step: f32,
    dc: DcBlocker,
    eq: RiaaEq,
}

impl LiveRiaa {
    /// Computes the filter for the engine rate. Call off the audio thread.
    pub(super) fn new(sample_rate: u32) -> Self {
        let mut eq = RiaaEq::new(sample_rate);
        eq.set_mode(PhonoEq::Riaa);
        let fade_frames = (sample_rate as f32 * FADE_SECS).round().max(1.0);
        Self {
            enabled: false,
            mix: 0.0,
            fade_step: 1.0 / fade_frames,
            dc: DcBlocker::new(sample_rate),
            eq,
        }
    }

    /// Rebuilds the filter for another engine rate and keeps the switch. Call off the audio thread.
    pub(super) fn set_sample_rate(&mut self, sample_rate: u32) {
        let enabled = self.enabled;
        *self = Self::new(sample_rate);
        self.enabled = enabled;
        self.mix = if enabled { 1.0 } else { 0.0 };
    }

    pub(super) fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        // Coming from fully off, start clean and fade in from the plain sound. A switch during a
        // fade keeps the running filters and continues from the current mix, so it cannot jump.
        if enabled && self.mix <= 0.0 {
            self.dc.reset();
            self.eq.reset();
            self.mix = 0.0;
        }
        self.enabled = enabled;
    }

    /// Forgets the sound so far, for a new capture session. The switch keeps its position.
    pub(super) fn reset(&mut self) {
        self.dc.reset();
        self.eq.reset();
        // The bus itself fades in from silence after a reset, so an enabled filter starts
        // corrected at once instead of fading a second time.
        self.mix = if self.enabled { 1.0 } else { 0.0 };
    }

    #[inline]
    pub(super) fn process(&mut self, sample: [f32; 2]) -> [f32; 2] {
        // Fully off: bit-exact pass-through, no filtering work.
        if !self.enabled && self.mix <= 0.0 {
            return sample;
        }
        let (dc_left, dc_right) = self.dc.process(sample[0], sample[1]);
        let (left, right) = self.eq.process(dc_left, dc_right);
        if self.enabled {
            self.mix = (self.mix + self.fade_step).min(1.0);
        } else {
            self.mix = (self.mix - self.fade_step).max(0.0);
        }
        let mix = self.mix;
        let out = [blend(sample[0], left, mix), blend(sample[1], right, mix)];
        if !self.enabled && self.mix <= 0.0 {
            self.dc.reset();
            self.eq.reset();
        }
        out
    }
}

/// Blends plain and corrected sound in double precision so hostile inputs can never overflow.
#[inline]
fn blend(plain: f32, corrected: f32, mix: f32) -> f32 {
    let plain = if plain.is_finite() {
        f64::from(plain)
    } else {
        0.0
    };
    let corrected = if corrected.is_finite() {
        f64::from(corrected)
    } else {
        0.0
    };
    let mix = if mix.is_finite() {
        f64::from(mix.clamp(0.0, 1.0))
    } else {
        0.0
    };
    let out = if mix <= 0.0 {
        plain
    } else if mix >= 1.0 {
        corrected
    } else {
        plain * (1.0 - mix) + corrected * mix
    };
    let limit = f64::from(f32::MAX);
    out.clamp(-limit, limit) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn sine(rate: u32, freq: f64, amp: f64, n: usize) -> [f32; 2] {
        let phase = TAU * freq * n as f64 / f64::from(rate);
        [(amp * phase.sin()) as f32, 0.0]
    }

    /// Feeds `count` samples from `from` into `riaa` and returns the largest step between two
    /// neighbouring outputs, carrying the previous output across calls.
    fn run_and_step(
        riaa: &mut LiveRiaa,
        rate: u32,
        freq: f64,
        amp: f64,
        from: usize,
        count: usize,
        previous: &mut Option<f32>,
    ) -> f32 {
        let mut max_step = 0.0_f32;
        for n in from..from + count {
            let out = riaa.process(sine(rate, freq, amp, n))[0];
            if let Some(prev) = *previous {
                max_step = max_step.max((out - prev).abs());
            }
            *previous = Some(out);
        }
        max_step
    }

    // The curve after the 10 Hz DC blocker: at 100 Hz its first-order roll-off adds about
    // -0.04 dB, well inside the 0.2 dB allowance.
    const CURVE: [(f64, f64); 3] = [(100.0, 13.09), (1_000.0, 0.0), (10_000.0, -13.73)];

    #[test]
    fn riaa_curve_is_exact_off_and_safe_on() {
        // Off is bit exact.
        {
            let mut riaa = LiveRiaa::new(48_000);
            let patterns = [
                0.0_f32,
                -0.0,
                1.0,
                -1.0,
                0.123_456_79,
                -0.987_654_3,
                f32::MIN_POSITIVE,
                f32::from_bits(1),
                f32::MAX,
                f32::MIN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NAN,
            ];
            for &left in &patterns {
                for &right in &patterns {
                    let out = riaa.process([left, right]);
                    assert_eq!(out[0].to_bits(), left.to_bits());
                    assert_eq!(out[1].to_bits(), right.to_bits());
                    // Repeating the same switch value must do nothing.
                    riaa.set_enabled(false);
                    assert_eq!(riaa.process([left, right])[0].to_bits(), left.to_bits());
                }
            }
            // After a full fade back out, the pass-through is bit exact again.
            riaa.set_enabled(true);
            riaa.process([0.5, -0.5]);
            riaa.set_enabled(false);
            for _ in 0..2_000 {
                riaa.process([0.0, 0.0]);
            }
            for &sample in &[0.25_f32, -0.75, f32::NAN, f32::INFINITY] {
                assert_eq!(
                    riaa.process([sample, -sample])[0].to_bits(),
                    sample.to_bits()
                );
            }
        }

        // On follows the riaa curve.
        {
            for rate in [44_100_u32, 48_000] {
                for (freq, expected_db) in CURVE {
                    let mut riaa = LiveRiaa::new(rate);
                    riaa.set_enabled(true);
                    let amp = 0.05;
                    let settle = rate as usize / 2;
                    let measure = rate as usize;
                    let mut energy = 0.0_f64;
                    for n in 0..settle + measure {
                        let out = riaa.process(sine(rate, freq, amp, n));
                        if n >= settle {
                            energy += f64::from(out[0]).powi(2);
                        }
                    }
                    let reference = amp * amp * 0.5 * measure as f64;
                    let db = 10.0 * (energy / reference).log10();
                    assert!(
                        (db - expected_db).abs() < 0.2,
                        "{rate} Hz, {freq} Hz: {db:.3} dB, expected {expected_db:.2} dB"
                    );
                }
            }
        }

        // Active output is always finite.
        {
            let bad = [
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::MAX,
                f32::MIN,
                f32::from_bits(1),
            ];
            for rate in [44_100_u32, 48_000] {
                let mut riaa = LiveRiaa::new(rate);
                riaa.set_enabled(true);
                for &sample in &bad {
                    let out = riaa.process([sample, -sample]);
                    assert!(
                        out[0].is_finite() && out[1].is_finite(),
                        "{rate} Hz fade-in: {sample}"
                    );
                }
                riaa.reset();
                for &sample in &bad {
                    let out = riaa.process([sample, -sample]);
                    assert!(
                        out[0].is_finite() && out[1].is_finite(),
                        "{rate} Hz on: {sample}"
                    );
                }
                riaa.set_enabled(false);
                for n in 0..(rate / 50 - 1) {
                    let out = riaa.process([f32::MAX, f32::NAN]);
                    assert!(
                        out[0].is_finite() && out[1].is_finite(),
                        "{rate} Hz fade-out at {n}"
                    );
                }
            }
        }

        // A constant offset does not come through amplified.
        {
            for rate in [44_100_u32, 48_000] {
                let mut riaa = LiveRiaa::new(rate);
                riaa.set_enabled(true);
                riaa.reset();
                let mut tail_peak = 0.0_f32;
                let total = 2 * rate as usize;
                for n in 0..total {
                    let out = riaa.process([0.25, -0.25]);
                    if n >= total - rate as usize / 4 {
                        tail_peak = tail_peak.max(out[0].abs()).max(out[1].abs());
                    }
                }
                assert!(tail_peak < 1.0e-5, "{rate} Hz: settled peak {tail_peak}");
            }
        }
    }

    #[test]
    fn riaa_switching_never_jumps() {
        // Switching on and off never steps past the signals.
        {
            let rate = 48_000_u32;
            let (freq, amp) = (100.0_f64, 0.4);
            let mut previous = None;
            let plain_step = run_and_step(
                &mut LiveRiaa::new(rate),
                rate,
                freq,
                amp,
                0,
                9_600,
                &mut previous,
            );
            let mut corrected = LiveRiaa::new(rate);
            corrected.set_enabled(true);
            corrected.reset();
            previous = None;
            let corrected_step =
                run_and_step(&mut corrected, rate, freq, amp, 0, 9_600, &mut previous);
            let reference = plain_step.max(corrected_step);
            let margin = reference * 1.25 + 1.0e-4;

            let mut riaa = LiveRiaa::new(rate);
            previous = None;
            let mut max_step = run_and_step(&mut riaa, rate, freq, amp, 0, 3_401, &mut previous);
            riaa.set_enabled(true);
            max_step = max_step.max(run_and_step(
                &mut riaa,
                rate,
                freq,
                amp,
                3_401,
                4_800,
                &mut previous,
            ));
            riaa.set_enabled(false);
            max_step = max_step.max(run_and_step(
                &mut riaa,
                rate,
                freq,
                amp,
                8_201,
                9_600,
                &mut previous,
            ));
            assert!(
                max_step <= margin,
                "max step {max_step} above {margin} (steady reference {reference})"
            );
        }

        // Reset and repeated switch start correct and keep the fade.
        {
            let mut riaa = LiveRiaa::new(48_000);
            riaa.reset();
            assert_eq!(riaa.mix, 0.0);
            riaa.set_enabled(true);
            riaa.reset();
            assert_eq!(riaa.mix, 1.0);
            // An unchanged switch value must not touch a running fade.
            let mut riaa = LiveRiaa::new(48_000);
            riaa.set_enabled(true);
            riaa.process([1.0, 1.0]);
            let mix = riaa.mix;
            assert!(mix > 0.0 && mix < 1.0);
            riaa.set_enabled(true);
            assert_eq!(riaa.mix, mix);
        }

        // Toggling in the middle of a fade does not jump.
        {
            let rate = 48_000_u32;
            let (freq, amp) = (100.0_f64, 0.4);
            let mut previous = None;
            let plain_step = run_and_step(
                &mut LiveRiaa::new(rate),
                rate,
                freq,
                amp,
                0,
                4_800,
                &mut previous,
            );
            let mut corrected = LiveRiaa::new(rate);
            corrected.set_enabled(true);
            corrected.reset();
            previous = None;
            let corrected_step =
                run_and_step(&mut corrected, rate, freq, amp, 0, 4_800, &mut previous);
            let reference = plain_step.max(corrected_step);
            let margin = reference * 1.25 + 1.0e-4;

            let fade = (f64::from(rate) * f64::from(FADE_SECS)).round() as usize;
            let mut riaa = LiveRiaa::new(rate);
            previous = None;
            let mut at = 0;
            let mut max_step = 0.0_f32;
            let mut feed = |riaa: &mut LiveRiaa, count: usize, max_step: &mut f32| {
                *max_step = max_step.max(run_and_step(
                    riaa,
                    rate,
                    freq,
                    amp,
                    at,
                    count,
                    &mut previous,
                ));
                at += count;
            };
            feed(&mut riaa, 3_001, &mut max_step);
            riaa.set_enabled(true);
            feed(&mut riaa, fade / 4, &mut max_step);
            riaa.set_enabled(false);
            feed(&mut riaa, fade / 8, &mut max_step);
            riaa.set_enabled(true);
            feed(&mut riaa, fade / 3, &mut max_step);
            riaa.set_enabled(false);
            feed(&mut riaa, rate as usize, &mut max_step);
            riaa.set_enabled(true);
            feed(&mut riaa, rate as usize, &mut max_step);
            assert!(
                max_step <= margin,
                "max step {max_step} above {margin} (steady reference {reference})"
            );
        }
    }
}
