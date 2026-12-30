//! Software RIAA playback equalisation for turntables wired straight into a line input.

use std::f64::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use super::dc::{flush, sanitize};

/// Standard RIAA playback time constants in seconds.
const T1: f64 = 3180.0e-6;
const T2: f64 = 318.0e-6;
const T3: f64 = 75.0e-6;
const REFERENCE_HZ: f64 = 1_000.0;

/// Which preamp the turntable signal has already been through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhonoEq {
    /// Line level: a phono preamp has already applied the RIAA curve.
    #[default]
    Line,
    /// Raw cartridge signal: apply the RIAA curve here.
    Riaa,
}

/// Fixed pole near Nyquist that lets the digital response keep falling like the analog one.
const NYQUIST_POLE: f64 = -0.45;

/// RIAA playback (de-emphasis) filter, normalised to 0 dB at 1 kHz.
///
/// Matched-Z places the three RIAA corners in a two-biquad cascade. Matched-Z alone drifts by
/// up to half a decibel near Nyquist, so a fixed extra pole and two solved zeros pull the
/// response back onto the analog curve at 14 kHz and 20 kHz.
#[derive(Clone, Copy, Debug)]
pub struct RiaaEq {
    mode: PhonoEq,
    sample_rate: f64,
    sections: [Section; 2],
    state: [[[f64; 2]; 2]; 2],
}

/// Biquad coefficients, with `a0` normalised to one.
#[derive(Clone, Copy, Debug)]
struct Section {
    b: [f64; 3],
    a: [f64; 2],
}

impl Section {
    fn from_roots(zeros: [f64; 2], poles: [f64; 2]) -> Self {
        Self {
            b: [1.0, -(zeros[0] + zeros[1]), zeros[0] * zeros[1]],
            a: [-(poles[0] + poles[1]), poles[0] * poles[1]],
        }
    }

    /// Direct-form II transposed step.
    #[inline]
    fn process(&self, state: &mut [f64; 2], input: f64) -> f64 {
        let out = self.b[0] * input + state[0];
        let next = [
            self.b[1] * input - self.a[0] * out + state[1],
            self.b[2] * input - self.a[1] * out,
        ];
        // Flush both states together. Flushing one alone upsets the pole pair and leaves a
        // residue that never decays.
        *state = if next[0].abs().max(next[1].abs()) < 1.0e-20 {
            [0.0; 2]
        } else {
            next
        };
        out
    }

    /// Power gain at `w` radians per sample.
    fn power(&self, w: f64) -> f64 {
        let (sin1, cos1) = w.sin_cos();
        let (sin2, cos2) = (2.0 * w).sin_cos();
        let power = |c0: f64, c1: f64, c2: f64| {
            (c0 + c1 * cos1 + c2 * cos2).powi(2) + (c1 * sin1 + c2 * sin2).powi(2)
        };
        power(self.b[0], self.b[1], self.b[2]) / power(1.0, self.a[0], self.a[1])
    }
}

impl RiaaEq {
    /// Computes the coefficients for `sample_rate`. Call this off the audio thread.
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate = f64::from(sample_rate.clamp(8_000, 768_000));
        let root = |t: f64| (-1.0 / (t * sample_rate)).exp();
        let (p1, z1, p2) = (root(T1), root(T2), root(T3));

        // `|1 - q/z|^2` relative to DC is `1 + spread * x`, where `x = sin^2(w / 2)`.
        let spread = |q: f64| 4.0 * q / ((1.0 - q) * (1.0 - q));
        // Inverse of `spread` for the root inside the unit circle. The bound keeps it real.
        let unspread = |k: f64| {
            let k = k.max(-0.999);
            k / (k + 2.0 + 2.0 * (k + 1.0).sqrt())
        };
        // The two extra zeros give `(1 + k1 x)(1 + k2 x) = 1 + sum x + product x^2`. Solve for
        // the sum and product that meet the analog curve at two frequencies.
        let slope_at = |freq: f64| {
            let x = (PI * freq / sample_rate).sin().powi(2);
            let poles: f64 = [p1, p2, NYQUIST_POLE]
                .into_iter()
                .map(|p| 1.0 + spread(p) * x)
                .product();
            let wanted = analog_power(freq) * poles / (1.0 + spread(z1) * x);
            (x, (wanted - 1.0) / x)
        };
        let top_hz = (0.45 * sample_rate).min(20_000.0);
        let (x_mid, mid) = slope_at(top_hz * 0.7);
        let (x_top, top) = slope_at(top_hz);
        let product = (top - mid) / (x_top - x_mid);
        let sum = mid - product * x_mid;
        let split = (sum * sum - 4.0 * product).max(0.0).sqrt();
        let (z2, z3) = (unspread((sum + split) * 0.5), unspread((sum - split) * 0.5));

        let mut eq = Self {
            mode: PhonoEq::Line,
            sample_rate,
            sections: [
                Section::from_roots([z1, z2], [p1, p2]),
                Section::from_roots([z3, 0.0], [NYQUIST_POLE, 0.0]),
            ],
            state: [[[0.0; 2]; 2]; 2],
        };
        let gain = 10.0_f64.powf(-eq.magnitude_db(REFERENCE_HZ) / 20.0);
        for b in &mut eq.sections[0].b {
            *b *= gain;
        }
        eq
    }

    /// Selects the curve. A change clears the filter so old samples cannot leak through.
    pub fn set_mode(&mut self, eq: PhonoEq) {
        if self.mode != eq {
            self.mode = eq;
            self.reset();
        }
    }

    pub fn mode(&self) -> PhonoEq {
        self.mode
    }

    #[inline]
    pub fn process(&mut self, left: f32, right: f32) -> (f32, f32) {
        let (left, right) = (sanitize(left), sanitize(right));
        match self.mode {
            PhonoEq::Line => (left as f32, right as f32),
            PhonoEq::Riaa => {
                let [first, second] = &self.sections;
                let [left_state, right_state] = &mut self.state;
                let run = |[s1, s2]: &mut [[f64; 2]; 2], input: f64| {
                    flush(second.process(s2, first.process(s1, input))) as f32
                };
                (run(left_state, left), run(right_state, right))
            }
        }
    }

    pub fn reset(&mut self) {
        self.state = [[[0.0; 2]; 2]; 2];
    }

    /// Exact gain of the digital RIAA filter at `freq_hz`, in dB.
    ///
    /// This always describes the RIAA filter, even while the mode is [`PhonoEq::Line`].
    pub fn magnitude_db(&self, freq_hz: f64) -> f64 {
        let w = TAU * freq_hz / self.sample_rate;
        10.0 * (self.sections[0].power(w) * self.sections[1].power(w)).log10()
    }
}

/// Analog RIAA playback power gain relative to DC.
fn analog_power(freq_hz: f64) -> f64 {
    let corner = |t: f64| 1.0 + (TAU * freq_hz * t).powi(2);
    corner(T2) / (corner(T1) * corner(T3))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];

    fn analog_db(freq_hz: f64) -> f64 {
        10.0 * (analog_power(freq_hz) / analog_power(REFERENCE_HZ)).log10()
    }

    #[test]
    fn riaa_matches_the_curve_and_stays_stable() {
        {
            // Matches the analog curve across the audio band.
            // Published values, so an error in `analog_power` cannot hide.
            for (freq, db) in [
                (20.0, 19.27),
                (50.0, 16.95),
                (100.0, 13.09),
                (500.0, 2.65),
                (1_000.0, 0.0),
                (2_122.0, -2.87),
                (10_000.0, -13.73),
                (20_000.0, -19.62),
            ] {
                assert!((analog_db(freq) - db).abs() < 0.02, "{freq} Hz");
            }
            for rate in RATES {
                let eq = RiaaEq::new(rate);
                for step in 0..=300 {
                    let freq = 20.0 * 1_000.0_f64.powf(f64::from(step) / 300.0);
                    let error = eq.magnitude_db(freq) - analog_db(freq);
                    assert!(error.abs() < 0.05, "{rate} Hz: {error} dB at {freq} Hz");
                }
            }
        }
        {
            // Processed audio follows the reported response.
            for rate in RATES {
                for freq in [100.0, 1_000.0, 10_000.0] {
                    let mut eq = RiaaEq::new(rate);
                    eq.set_mode(PhonoEq::Riaa);
                    let mut energy = [0.0_f64; 2];
                    for n in 0..rate * 2 {
                        let (sin, cos) = (TAU * freq * f64::from(n) / f64::from(rate)).sin_cos();
                        let (l, r) = eq.process(0.1 * cos as f32, 0.1 * sin as f32);
                        if n >= rate {
                            energy[0] += f64::from(l).powi(2);
                            energy[1] += f64::from(r).powi(2);
                        }
                    }
                    for sum in energy {
                        let db = 10.0 * (sum / (0.005 * f64::from(rate))).log10();
                        assert!(
                            (db - eq.magnitude_db(freq)).abs() < 0.01,
                            "{rate}/{freq}: {db}"
                        );
                    }
                }
            }
        }
        {
            // Unusual rates stay stable and hostile input stays finite.
            for rate in [0, 8_000, 16_000, 32_000, 192_000, 384_000, u32::MAX] {
                let mut eq = RiaaEq::new(rate);
                assert_eq!(eq.process(0.25, f32::NAN), (0.25, 0.0));
                eq.set_mode(PhonoEq::Riaa);
                for bad in [
                    f32::NAN,
                    f32::INFINITY,
                    f32::MAX,
                    f32::MIN,
                    f32::from_bits(1),
                ] {
                    let (l, r) = eq.process(bad, -bad);
                    assert!(l.is_finite() && r.is_finite(), "{rate}");
                }
                for _ in 0..100_000 {
                    let (l, r) = eq.process(0.0, 0.0);
                    assert!(l.abs() < 1_000.0 && r.abs() < 1_000.0, "{rate}: {l} {r}");
                }
                if rate <= 384_000 {
                    assert_eq!(
                        eq.state, [[[0.0; 2]; 2]; 2],
                        "{rate}: state must settle to zero"
                    );
                }
            }
        }
    }
}
