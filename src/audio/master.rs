//! Lookahead brickwall limiter for the master bus.
//!
//! The detector sees the input immediately while the audio path is delayed by a short lookahead
//! (3 ms by default). Gain reduction has an instant attack and a smooth exponential release, and
//! the output is hard-clamped to the ceiling as a final guard.

const LOOKAHEAD_MS: f32 = 3.0;
const RELEASE_SECONDS: f32 = 0.18;

pub struct LookaheadLimiter {
    delay_l: Box<[f32]>,
    delay_r: Box<[f32]>,
    window: Box<[f32]>,
    delay_write: usize,
    window_write: usize,
    gain: f32,
    release_coeff: f32,
}

impl LookaheadLimiter {
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate_f = sample_rate as f32;
        let lookahead = ((sample_rate_f * LOOKAHEAD_MS / 1_000.0).round() as usize).max(1);
        let release_coeff = 1.0 - (-1.0 / (RELEASE_SECONDS * sample_rate_f)).exp();
        Self {
            delay_l: vec![0.0; lookahead].into_boxed_slice(),
            delay_r: vec![0.0; lookahead].into_boxed_slice(),
            window: vec![0.0; lookahead + 1].into_boxed_slice(),
            delay_write: 0,
            window_write: 0,
            gain: 1.0,
            release_coeff,
        }
    }

    #[cfg(test)]
    pub fn lookahead_samples(&self) -> usize {
        self.delay_l.len()
    }

    /// Processes one stereo frame and returns `(left, right, gain_reduction_db, clipped)`.
    ///
    /// `ceiling` is a linear amplitude. The output is clamped to the ceiling even after the gain
    /// stage, so the brickwall guarantee is absolute apart from floating-point rounding.
    #[inline]
    pub fn process(&mut self, left: f32, right: f32, ceiling: f32) -> (f32, f32, f32, bool) {
        let ceiling = ceiling.clamp(0.01, 1.0);
        let delayed_l = self.delay_l[self.delay_write];
        let delayed_r = self.delay_r[self.delay_write];
        self.delay_l[self.delay_write] = left;
        self.delay_r[self.delay_write] = right;
        self.delay_write += 1;
        if self.delay_write >= self.delay_l.len() {
            self.delay_write = 0;
        }

        let peak = left.abs().max(right.abs());
        self.window[self.window_write] = peak;
        self.window_write += 1;
        if self.window_write >= self.window.len() {
            self.window_write = 0;
        }
        let window_peak = self
            .window
            .iter()
            .fold(0.0f32, |peak, sample| peak.max(*sample));

        let desired = if window_peak > ceiling {
            ceiling / window_peak
        } else {
            1.0
        };
        if desired < self.gain {
            // Instant attack: the delayed signal gives the gain time to settle before the peak
            // reaches the output.
            self.gain = desired;
        } else {
            self.gain += self.release_coeff * (desired - self.gain);
        }

        let reduced_l = (delayed_l * self.gain).clamp(-ceiling, ceiling);
        let reduced_r = (delayed_r * self.gain).clamp(-ceiling, ceiling);
        let reduction_db = if self.gain < 1.0 {
            -20.0 * self.gain.max(1.0e-6).log10()
        } else {
            0.0
        };
        (reduced_l, reduced_r, reduction_db, peak > ceiling)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hot_input_is_brickwalled_and_reports_reduction() {
        let mut limiter = LookaheadLimiter::new(48_000);
        let mut peak = 0.0f32;
        let mut reduction = 0.0f32;
        for frame in 0..48_000 {
            let sample = (std::f32::consts::TAU * 80.0 * frame as f32 / 48_000.0).sin() * 8.0;
            let (left, right, gr, _) = limiter.process(sample, sample, 0.966);
            peak = peak.max(left.abs().max(right.abs()));
            reduction = reduction.max(gr);
        }
        assert!(peak <= 0.966 + 1.0e-6, "peak {peak}");
        assert!(reduction > 0.0);
    }

    #[test]
    fn lookahead_is_short() {
        let limiter = LookaheadLimiter::new(48_000);
        assert_eq!(limiter.lookahead_samples(), 144);
    }
}
