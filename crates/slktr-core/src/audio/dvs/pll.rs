//! Quadrature carrier tracking: signed platter velocity, signal levels and wiring checks.
//!
//! Forward playback is `L = A cos(theta)`, `R = A sin(theta)` with `theta` rising, so
//! `z = L + jR` turns anticlockwise. Reverse playback turns it clockwise.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::dc::{flush, sanitize};

const FLOOR_DB: f32 = -96.0;
const DEFAULT_THRESHOLD_DB: f32 = -42.0;
/// The gate closes at half the opening power, so a level on the threshold cannot chatter.
const GATE_CLOSE_RATIO: f64 = 0.5;

/// Loop bandwidth while tracking steadily, and while catching a scratch or reversal.
const STEADY_HZ: f64 = 40.0;
const SCRATCH_HZ: f64 = 500.0;
/// Phase lag, in radians, that opens the loop to its full bandwidth.
const SCRATCH_LAG: f64 = 0.6;
/// Limit on stored phase lag, so noise bursts cannot wind up the loop.
const MAX_LAG: f64 = 8.0;

const GATE_SECONDS: f64 = 0.001;
const LEVEL_SECONDS: f64 = 0.010;
const CONFIDENCE_SECONDS: f64 = 0.003;
const LOCK_SECONDS: f64 = 0.005;
const STOP_SECONDS: f64 = 0.012;
/// Quadrature is averaged over carrier cycles, not time, so a slow record is not misread as
/// mono while the needle covers only part of one cycle.
const QUADRATURE_CYCLES: f64 = 8.0;
const QUADRATURE_MAX_SECONDS: f64 = 0.5;

/// Samples weaker than this fraction of the recent power have no usable phase.
const DROPOUT_RATIO: f64 = 0.1;
/// Circularity below this is a wiring fault, not a carrier. Velocity then falls to zero.
const MIN_CIRCULARITY: f64 = 0.25;
/// Level, quadrature and lock figures refresh once per this many samples.
const REPORT_INTERVAL: u32 = 16;

/// Latest carrier measurement.
#[derive(Clone, Copy, Debug, Default)]
pub struct PllOutput {
    /// Signed speed: `1.0` is nominal forward, `-1.0` nominal reverse, `0.0` stopped.
    pub velocity: f64,
    /// Carrier phase in `[-PI, PI]`. Holds its last value while there is no signal.
    pub phase_radians: f32,
    /// Departure from ideal 90-degree stereo: `0.0` is ideal, `PI/2` is mono or one dead
    /// channel. Reads `0.0` while there is no signal to measure.
    pub phase_error: f32,
    /// Smoothed stereo carrier amplitude.
    pub amplitude: f32,
    /// Left and right RMS level in dBFS, floored at `-96.0`.
    pub level_db: [f32; 2],
    /// `0.0..=1.0`: near one for a clean carrier, near zero for silence, faults and noise.
    pub confidence: f32,
}

/// Second-order quadrature tracking loop.
///
/// The loop follows the unwrapped carrier phase, so a fast reversal cannot make it skip a
/// cycle and lock to the wrong speed. It is critically damped at every bandwidth.
#[derive(Clone, Copy, Debug)]
pub struct QuadraturePll {
    sample_rate: f64,
    /// Carrier phase step per sample at nominal speed.
    nominal_step: f64,
    threshold_power: f64,
    gate_coeff: f64,
    level_coeff: f64,
    confidence_coeff: f64,
    lock_coeff: f64,
    stop_decay: f64,

    /// Tracked phase step per sample, and how far the loop lags the measured phase.
    step: f64,
    lag: f64,
    lag_power: f64,
    previous_phase: f64,
    /// Mean absolute phase step, used to pace the quadrature averages.
    travel: f64,
    gate_power: f64,
    gate_open: bool,
    level_power: [f64; 2],
    /// Averages of `L*L`, `R*R` and `L*R`.
    quadrature: [f64; 3],
    circularity: f64,
    target_confidence: f64,
    confidence: f64,
    report_countdown: u32,
    output: PllOutput,
}

impl QuadraturePll {
    pub fn new(sample_rate: u32, carrier_hz: f32) -> Self {
        let sample_rate = f64::from(sample_rate.max(8_000));
        let coeff = |seconds: f64| 1.0 - (-1.0 / (seconds * sample_rate)).exp();
        let mut pll = Self {
            sample_rate,
            nominal_step: TAU * 1_000.0 / sample_rate,
            threshold_power: 0.0,
            gate_coeff: coeff(GATE_SECONDS),
            level_coeff: coeff(LEVEL_SECONDS),
            confidence_coeff: coeff(CONFIDENCE_SECONDS),
            lock_coeff: coeff(LOCK_SECONDS),
            stop_decay: 1.0 - coeff(STOP_SECONDS),
            step: 0.0,
            lag: 0.0,
            lag_power: 0.0,
            previous_phase: 0.0,
            travel: 0.0,
            gate_power: 0.0,
            gate_open: false,
            level_power: [0.0; 2],
            quadrature: [0.0; 3],
            circularity: 0.0,
            target_confidence: 0.0,
            confidence: 0.0,
            report_countdown: 0,
            output: PllOutput::default(),
        };
        pll.set_carrier_hz(carrier_hz);
        pll.set_threshold_db(DEFAULT_THRESHOLD_DB);
        pll.reset();
        pll
    }

    /// Sets the carrier frequency at nominal speed. Ignores non-finite values.
    pub fn set_carrier_hz(&mut self, carrier_hz: f32) {
        if carrier_hz.is_finite() {
            let hz = f64::from(carrier_hz).clamp(100.0, self.sample_rate * 0.4);
            self.nominal_step = TAU * hz / self.sample_rate;
        }
    }

    /// Sets the RMS level that counts as a signal, in dBFS. Ignores non-finite values.
    pub fn set_threshold_db(&mut self, threshold_db: f32) {
        if threshold_db.is_finite() {
            let db = f64::from(threshold_db.clamp(FLOOR_DB, 0.0));
            self.threshold_power = 10.0_f64.powf(db / 10.0);
        }
    }

    #[inline]
    pub fn process_sample(&mut self, left: f32, right: f32) -> PllOutput {
        let (left, right) = (sanitize(left), sanitize(right));
        let (left_power, right_power) = (left * left, right * right);
        let power = left_power + right_power;

        for (level, input) in self.level_power.iter_mut().zip([left_power, right_power]) {
            *level = flush(*level + self.level_coeff * (input - *level));
        }
        self.gate_power = flush(self.gate_power + self.gate_coeff * (power - self.gate_power));
        // Mean channel power, so the threshold reads as per-channel RMS.
        let gate_level = self.gate_power * 0.5;
        let was_open = self.gate_open;
        self.gate_open = if was_open {
            gate_level >= self.threshold_power * GATE_CLOSE_RATIO
        } else {
            gate_level >= self.threshold_power
        };

        if self.gate_open {
            let phase = right.atan2(left);
            if !was_open {
                self.previous_phase = phase;
            }
            let turn = wrap(phase - self.previous_phase);
            self.previous_phase = phase;
            self.track_quadrature(left, right, turn);
            if self.circularity >= MIN_CIRCULARITY {
                // Coast through dropouts: a near-silent sample has no meaningful phase.
                let usable = power >= self.gate_power * DROPOUT_RATIO;
                self.track_velocity(if usable { turn } else { self.step });
            } else {
                self.slow_down();
            }
            self.output.phase_radians = phase as f32;
        } else {
            self.slow_down();
        }

        if self.report_countdown == 0 {
            self.report_countdown = REPORT_INTERVAL;
            self.refresh_report();
        }
        self.report_countdown -= 1;

        let target = if self.gate_open {
            self.target_confidence
        } else {
            0.0
        };
        self.confidence =
            flush(self.confidence + self.confidence_coeff * (target - self.confidence));
        self.output.confidence = self.confidence as f32;
        self.output.velocity = self.step / self.nominal_step;
        self.output
    }

    pub fn output(&self) -> PllOutput {
        self.output
    }

    /// Clears all signal history. Keeps the carrier frequency and threshold.
    pub fn reset(&mut self) {
        self.step = 0.0;
        self.lag = 0.0;
        self.lag_power = 0.0;
        self.previous_phase = 0.0;
        self.travel = 0.0;
        self.gate_power = 0.0;
        self.gate_open = false;
        self.level_power = [0.0; 2];
        self.quadrature = [0.0; 3];
        self.circularity = 0.0;
        self.target_confidence = 0.0;
        self.confidence = 0.0;
        self.report_countdown = 0;
        self.output = PllOutput {
            level_db: [FLOOR_DB; 2],
            ..PllOutput::default()
        };
    }

    /// Alpha-beta update with both poles at `1 - bandwidth`, so it never overshoots.
    #[inline]
    fn track_velocity(&mut self, turn: f64) {
        let innovation = (self.lag + turn - self.step).clamp(-MAX_LAG, MAX_LAG);
        let urgency = (innovation / SCRATCH_LAG).powi(2).min(1.0);
        let hz = STEADY_HZ + (SCRATCH_HZ - STEADY_HZ) * urgency;
        let bandwidth = (TAU * hz / self.sample_rate).min(0.5);
        let keep = 1.0 - bandwidth;
        self.lag = flush(innovation * keep * keep);
        self.step = flush(self.step + innovation * bandwidth * bandwidth).clamp(-PI, PI);
        self.lag_power =
            flush(self.lag_power + self.lock_coeff * (self.lag * self.lag - self.lag_power));
    }

    #[inline]
    fn slow_down(&mut self) {
        self.lag = 0.0;
        self.step *= self.stop_decay;
        if self.step.abs() < self.nominal_step * 1.0e-5 {
            self.step = 0.0;
        }
    }

    /// Measures how close the L/R figure is to a circle: `1.0` ideal, `0.0` a straight line.
    #[inline]
    fn track_quadrature(&mut self, left: f64, right: f64, turn: f64) {
        self.travel = flush(self.travel + self.gate_coeff * (turn.abs() - self.travel));
        let slowest = 1.0 / (QUADRATURE_MAX_SECONDS * self.sample_rate);
        let coeff = (self.travel / (TAU * QUADRATURE_CYCLES)).max(slowest);
        for (average, input) in
            self.quadrature
                .iter_mut()
                .zip([left * left, right * right, left * right])
        {
            *average = flush(*average + coeff * (input - *average));
        }
        // `sqrt(1 - correlation^2) * 2 sqrt(PL PR) / (PL + PR)`, simplified.
        let [l, r, cross] = self.quadrature;
        let total = l + r;
        self.circularity = if total > 0.0 {
            (2.0 * (l * r - cross * cross).max(0.0).sqrt() / total).min(1.0)
        } else {
            0.0
        };
    }

    fn refresh_report(&mut self) {
        let [left, right] = self.level_power;
        self.output.level_db = [power_db(left), power_db(right)];
        self.output.amplitude = (left + right).sqrt() as f32;
        self.output.phase_error = if self.gate_open {
            (FRAC_PI_2 - self.circularity.asin()) as f32
        } else {
            0.0
        };
        let level = ramp(
            self.gate_power * 0.5,
            self.threshold_power * GATE_CLOSE_RATIO,
            self.threshold_power * 2.0,
        );
        let quadrature = ramp(self.circularity, MIN_CIRCULARITY, 0.8);
        let lock = 1.0 / (1.0 + self.lag_power * self.lag_power);
        self.target_confidence = level * quadrature * lock;
    }
}

/// Wraps the difference of two `atan2` angles into `[-PI, PI]`.
#[inline]
fn wrap(angle: f64) -> f64 {
    if angle > PI {
        angle - TAU
    } else if angle < -PI {
        angle + TAU
    } else {
        angle
    }
}

/// Linear ramp from zero at `low` to one at `high`.
fn ramp(value: f64, low: f64, high: f64) -> f64 {
    ((value - low) / (high - low)).clamp(0.0, 1.0)
}

fn power_db(power: f64) -> f32 {
    ((10.0 * power.max(1.0e-12).log10()) as f32).max(FLOOR_DB)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turntable stand-in that keeps the carrier phase continuous across speed changes.
    struct Platter {
        rate: u32,
        carrier: f64,
        phase: f64,
        noise: u32,
    }

    impl Platter {
        fn new(rate: u32, carrier: f64) -> Self {
            Self {
                rate,
                carrier,
                phase: 0.7,
                noise: 0x1234_5678,
            }
        }

        fn pll(&self) -> QuadraturePll {
            QuadraturePll::new(self.rate, self.carrier as f32)
        }

        fn next(&mut self, velocity: f64) -> (f64, f64) {
            self.phase += TAU * self.carrier * velocity / f64::from(self.rate);
            (0.5 * self.phase.cos(), 0.5 * self.phase.sin())
        }

        /// White noise in `-1.0..1.0`.
        fn hiss(&mut self) -> f64 {
            self.noise ^= self.noise << 13;
            self.noise ^= self.noise >> 17;
            self.noise ^= self.noise << 5;
            f64::from(self.noise) / f64::from(u32::MAX) * 2.0 - 1.0
        }

        fn play(&mut self, pll: &mut QuadraturePll, velocity: f64, seconds: f64) -> PllOutput {
            for _ in 0..(seconds * f64::from(self.rate)) as u32 {
                let (l, r) = self.next(velocity);
                pll.process_sample(l as f32, r as f32);
            }
            pll.output()
        }
    }

    #[test]
    fn pll_tracks_steady_sweeps_and_scratches() {
        {
            // Locks to steady speeds in both directions.
            for rate in [44_100, 48_000, 96_000] {
                for carrier in [1_000.0, 2_000.0, 2_500.0] {
                    for velocity in [1.0, -1.0, 0.5, 1.5, -0.5, -1.5, 0.05, 3.0, -3.0] {
                        let mut platter = Platter::new(rate, carrier);
                        let mut pll = platter.pll();
                        platter.play(&mut pll, velocity, 0.2);
                        for _ in 0..rate / 20 {
                            let (l, r) = platter.next(velocity);
                            let out = pll.process_sample(l as f32, r as f32);
                            let error = out.velocity / velocity - 1.0;
                            assert!(error.abs() < 0.002, "{rate}/{carrier}/{velocity}: {out:?}");
                            assert!(
                                out.confidence > 0.95,
                                "{rate}/{carrier}/{velocity}: {out:?}"
                            );
                            assert!(
                                out.phase_error < 0.05,
                                "{rate}/{carrier}/{velocity}: {out:?}"
                            );
                        }
                        let out = pll.output();
                        assert!((out.amplitude - 0.5).abs() < 0.01, "{out:?}");
                        for db in out.level_db {
                            assert!((db + 9.03).abs() < 0.2 || velocity.abs() < 0.1, "{out:?}");
                        }
                    }
                }
            }
        }
        {
            // Follows a pitch sweep.
            for direction in [1.0, -1.0] {
                let mut platter = Platter::new(48_000, 1_000.0);
                let mut pll = platter.pll();
                platter.play(&mut pll, 0.5 * direction, 0.2);
                for n in 0..96_000 {
                    let velocity = direction * (0.5 + f64::from(n) / 96_000.0);
                    let (l, r) = platter.next(velocity);
                    let out = pll.process_sample(l as f32, r as f32);
                    assert!(
                        (out.velocity - velocity).abs() < 0.01,
                        "{velocity}: {out:?}"
                    );
                }
                let out = platter.play(&mut pll, 1.5 * direction, 0.05);
                assert!((out.velocity / (1.5 * direction) - 1.0).abs() < 0.002);
            }
        }
        {
            // Instant reversal settles in milliseconds without overshoot.
            for (from, to) in [(1.0, -1.0), (-1.0, 1.0), (3.0, -3.0), (-3.0, 3.0)] {
                let mut platter = Platter::new(48_000, 1_000.0);
                let mut pll = platter.pll();
                platter.play(&mut pll, from, 0.2);
                for n in 0..4_800 {
                    let (l, r) = platter.next(to);
                    let out = pll.process_sample(l as f32, r as f32);
                    assert!(out.velocity.abs() < f64::abs(to) * 1.05, "{n}: {out:?}");
                    if n > 144 {
                        assert!(out.velocity * to > 0.0, "{n}: wrong direction {out:?}");
                    }
                    if n > 960 {
                        assert!((out.velocity / to - 1.0).abs() < 0.02, "{n}: {out:?}");
                    }
                }
            }
        }
        {
            // Keeps up with a baby scratch.
            for carrier in [1_000.0, 2_500.0] {
                let mut platter = Platter::new(48_000, carrier);
                let mut pll = platter.pll();
                platter.play(&mut pll, 0.0, 0.05);
                for n in 0..48_000 {
                    // Six strokes a second, peaking at three times normal speed.
                    let velocity = 3.0 * (TAU * 6.0 * f64::from(n) / 48_000.0).sin();
                    let (l, r) = platter.next(velocity);
                    let out = pll.process_sample(l as f32, r as f32);
                    if n > 4_800 {
                        assert!(
                            (out.velocity - velocity).abs() < 0.35,
                            "{n} {velocity}: {out:?}"
                        );
                        assert!(out.confidence > 0.8, "{n} {velocity}: {out:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn pll_handles_lift_faults_and_hostile_input() {
        {
            // Needle lift falls smoothly to zero.
            let mut platter = Platter::new(48_000, 1_000.0);
            let mut pll = platter.pll();
            let mut last = platter.play(&mut pll, -1.0, 0.2).velocity;
            for _ in 0..24_000 {
                // A -66 dBFS noise floor remains after the lift.
                let (l, r) = (platter.hiss() * 0.0005, platter.hiss() * 0.0005);
                let velocity = pll.process_sample(l as f32, r as f32).velocity;
                assert!(
                    velocity <= 0.0 && velocity >= last - 1.0e-3,
                    "{last} -> {velocity}"
                );
                assert!((velocity - last).abs() < 0.01, "{last} -> {velocity}");
                last = velocity;
            }
            let out = pll.output();
            assert_eq!(out.velocity, 0.0);
            assert!(out.confidence < 0.01 && out.level_db[0] < -60.0, "{out:?}");
        }
        {
            // Wiring faults and noise are not trusted.
            type Wiring = fn(f64, f64) -> (f64, f64);
            let faults: [(&str, Wiring); 4] = [
                ("mono", |l, _| (l, l)),
                ("inverted mono", |l, _| (l, -l)),
                ("dead right", |l, _| (l, 0.0)),
                ("dead left", |_, r| (0.0, r)),
            ];
            for (name, wire) in faults {
                for hiss in [0.0, 0.005] {
                    // Start from a good lock, so the fault has to be noticed rather than assumed.
                    let mut platter = Platter::new(48_000, 1_000.0);
                    let mut pll = platter.pll();
                    platter.play(&mut pll, 1.0, 0.2);
                    for n in 0..24_000 {
                        let (l, r) = platter.next(1.0);
                        let (l, r) = wire(l, r);
                        let (l, r) = (l + platter.hiss() * hiss, r + platter.hiss() * hiss);
                        let out = pll.process_sample(l as f32, r as f32);
                        if n > 12_000 {
                            assert!(out.phase_error > 1.3, "{name}: {out:?}");
                            assert!(out.confidence < 0.05, "{name}: {out:?}");
                            assert!(out.velocity.abs() < 0.05, "{name}: {out:?}");
                        }
                    }
                }
            }

            let mut platter = Platter::new(48_000, 1_000.0);
            let mut pll = platter.pll();
            for n in 0..48_000 {
                let (l, r) = (platter.hiss() * 0.5, platter.hiss() * 0.5);
                let out = pll.process_sample(l as f32, r as f32);
                assert!(n < 4_800 || out.confidence < 0.3, "noise {n}: {out:?}");
            }
        }
        {
            // Tolerates imperfect cartridges.
            // 2 dB channel imbalance, 10 degrees of skew and hiss about 30 dB down.
            let mut platter = Platter::new(48_000, 1_000.0);
            let mut pll = platter.pll();
            let mut mean = 0.0;
            for n in 0..96_000 {
                let (l, _) = platter.next(1.0);
                let r = 0.4 * (platter.phase + 0.175).sin();
                let (l, r) = (l + platter.hiss() * 0.02, r + platter.hiss() * 0.02);
                let out = pll.process_sample(l as f32, r as f32);
                if n >= 48_000 {
                    mean += out.velocity / 48_000.0;
                    assert!((out.velocity - 1.0).abs() < 0.03, "{out:?}");
                    assert!(out.confidence > 0.9, "{out:?}");
                }
            }
            assert!((mean - 1.0).abs() < 0.0005, "biased speed {mean}");
        }
        {
            // Hostile input stays finite and the loop recovers.
            let mut platter = Platter::new(48_000, 1_000.0);
            let mut pll = platter.pll();
            pll.set_carrier_hz(f32::NAN);
            pll.set_threshold_db(f32::NAN);
            let bad = [
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::MAX,
                f32::MIN,
                f32::from_bits(1),
            ];
            for n in 0..6_000 {
                let out = pll.process_sample(bad[n % bad.len()], bad[(n / 7) % bad.len()]);
                assert!(out.velocity.is_finite() && out.amplitude.is_finite());
                assert!(out.phase_radians.is_finite() && out.phase_error.is_finite());
                assert!(out.level_db.iter().all(|db| db.is_finite()));
                assert!((0.0..=1.0).contains(&out.confidence));
            }
            let out = platter.play(&mut pll, 1.0, 0.3);
            assert!((out.velocity - 1.0).abs() < 0.002, "{out:?}");
            assert!(out.confidence > 0.95, "{out:?}");
        }
    }
}
