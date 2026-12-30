//! Lookahead brickwall limiter for the master bus.
//!
//! The detector sees the input immediately while the audio path is delayed by a short lookahead
//! (3 ms by default). Gain reduction has an instant attack and a smooth exponential release, and
//! the output is hard-clamped to the ceiling as a final guard.

const LOOKAHEAD_MS: f32 = 3.0;
const RELEASE_SECONDS: f32 = 0.18;

/// Monotonic decreasing ring-deque for O(1) amortized sliding-window maximum without heap
/// allocations on the audio thread.
struct PeakDeque {
    entries: Box<[(u64, f32)]>,
    head: usize,
    len: usize,
    window: u64,
    index: u64,
}

impl PeakDeque {
    fn new(window: usize) -> Self {
        let cap = (window + 1).max(2);
        Self {
            entries: vec![(0, 0.0); cap].into_boxed_slice(),
            head: 0,
            len: 0,
            window: window as u64,
            index: 0,
        }
    }

    #[inline]
    fn push(&mut self, value: f32) -> f32 {
        let cap = self.entries.len();
        let idx = self.index;
        self.index = self.index.wrapping_add(1);

        // Evict expired entries from the front.
        while self.len > 0 {
            let (front_idx, _) = self.entries[self.head];
            if idx.wrapping_sub(front_idx) >= self.window {
                self.head = (self.head + 1) % cap;
                self.len -= 1;
            } else {
                break;
            }
        }

        // Maintain decreasing values from front to back.
        while self.len > 0 {
            let back = (self.head + self.len - 1) % cap;
            if self.entries[back].1 <= value {
                self.len -= 1;
            } else {
                break;
            }
        }

        let tail = (self.head + self.len) % cap;
        self.entries[tail] = (idx, value);
        self.len += 1;
        self.entries[self.head].1
    }
}

pub struct LookaheadLimiter {
    delay_l: Box<[f32]>,
    delay_r: Box<[f32]>,
    peak_window: PeakDeque,
    delay_write: usize,
    gain: f32,
    attack_coeff: f32,
    release_coeff: f32,
}

impl LookaheadLimiter {
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate_f = sample_rate as f32;
        let lookahead = ((sample_rate_f * LOOKAHEAD_MS / 1_000.0).round() as usize).max(1);
        // Smooth attack reaches ~99% of target reduction over the 3 ms lookahead window.
        let attack_coeff = 1.0 - (-4.6 / lookahead as f32).exp();
        let release_coeff = 1.0 - (-1.0 / (RELEASE_SECONDS * sample_rate_f)).exp();
        Self {
            delay_l: vec![0.0; lookahead].into_boxed_slice(),
            delay_r: vec![0.0; lookahead].into_boxed_slice(),
            peak_window: PeakDeque::new(lookahead + 1),
            delay_write: 0,
            gain: 1.0,
            attack_coeff,
            release_coeff,
        }
    }

    #[cfg(test)]
    pub fn lookahead_samples(&self) -> usize {
        self.delay_l.len()
    }

    /// Processes one stereo frame and returns `(left, right, linear_gain, clipped_l, clipped_r)`.
    ///
    /// Avoiding `log10` per sample lets the audio block compute gain reduction in dB once from
    /// the minimum gain across the block.
    #[inline]
    pub fn process_gain(
        &mut self,
        left: f32,
        right: f32,
        ceiling: f32,
    ) -> (f32, f32, f32, bool, bool) {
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
        let window_peak = self.peak_window.push(peak);

        let desired = if window_peak > ceiling {
            ceiling / window_peak
        } else {
            1.0
        };
        if desired < self.gain {
            // Smooth attack over the lookahead window avoids a 1-sample step discontinuity.
            self.gain += self.attack_coeff * (desired - self.gain);
        } else {
            self.gain += self.release_coeff * (desired - self.gain);
        }

        let reduced_l = (delayed_l * self.gain).clamp(-ceiling, ceiling);
        let reduced_r = (delayed_r * self.gain).clamp(-ceiling, ceiling);
        (
            reduced_l,
            reduced_r,
            self.gain,
            left.abs() > ceiling,
            right.abs() > ceiling,
        )
    }

    /// Processes one stereo frame and returns `(left, right, gain_reduction_db, clipped)`.
    ///
    /// `ceiling` is a linear amplitude. The output is clamped to the ceiling even after the gain
    /// stage, so the brickwall guarantee is absolute apart from floating-point rounding.
    #[inline]
    #[cfg(test)]
    pub fn process(&mut self, left: f32, right: f32, ceiling: f32) -> (f32, f32, f32, bool) {
        let (reduced_l, reduced_r, gain, clipped_l, clipped_r) =
            self.process_gain(left, right, ceiling);
        let reduction_db = if gain < 1.0 {
            -20.0 * gain.max(1.0e-6).log10()
        } else {
            0.0
        };
        (reduced_l, reduced_r, reduction_db, clipped_l || clipped_r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_brickwalls_times_and_reports_clipping() {
        {
            // Hot input is brickwalled and reports reduction.
            let mut limiter = LookaheadLimiter::new(48_000);
            assert_eq!(
                limiter.lookahead_samples(),
                144,
                "limiter lookahead must stay at 144 samples (3 ms at 48 kHz) for latency alignment"
            );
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
        {
            // Lookahead and release times match across rates.
            let mut lookahead_ms = [0.0f64; 2];
            let mut release_ms = [0.0f64; 2];
            for (slot, rate) in [44_100u32, 48_000].into_iter().enumerate() {
                let mut limiter = LookaheadLimiter::new(rate);
                lookahead_ms[slot] = limiter.lookahead_samples() as f64 * 1_000.0 / f64::from(rate);
                let ceiling = 0.1f32;
                let attack_frames = rate as usize;
                for _ in 0..attack_frames {
                    let _ = limiter.process_gain(1.0, 1.0, ceiling);
                }
                let mut recovered = None;
                for frame in 0..(rate * 2) {
                    let (_, _, gain, _, _) = limiter.process_gain(0.0, 0.0, ceiling);
                    if gain >= 0.5 {
                        recovered = Some(frame + 1);
                        break;
                    }
                }
                let frames = recovered.expect("limiter never released");
                release_ms[slot] = frames as f64 * 1_000.0 / f64::from(rate);
            }
            let lookahead_diff = (lookahead_ms[0] - lookahead_ms[1]).abs() / lookahead_ms[1];
            assert!(
                lookahead_diff < 0.03,
                "lookahead differed by {:.2}%: {lookahead_ms:?} ms",
                lookahead_diff * 100.0
            );
            let release_diff = (release_ms[0] - release_ms[1]).abs() / release_ms[1];
            assert!(
                release_diff < 0.03,
                "release differed by {:.2}%: {release_ms:?} ms",
                release_diff * 100.0
            );
        }
        {
            // Clip detection isolates left and right excursions.
            let mut limiter = LookaheadLimiter::new(48_000);
            let (_, _, _, left_only_l, left_only_r) = limiter.process_gain(1.5, 0.2, 0.95);
            assert!(left_only_l);
            assert!(!left_only_r);

            let (_, _, _, right_only_l, right_only_r) = limiter.process_gain(0.2, -1.5, 0.95);
            assert!(!right_only_l);
            assert!(right_only_r);
        }
    }
}
