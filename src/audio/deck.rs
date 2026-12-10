//! Deck playhead, varispeed pitch and momentary pitch nudge.
//!
//! Decoding and file I/O stay in the engine/worker; this module owns the fractional playhead so
//! pitch changes interpolate between frames and never read a whole-frame step. Both decks own one
//! `Deck`, so the playhead, pitch and nudge smoothers are independent.

use super::biquad::Smoothed;
use super::track::Track;

pub struct Deck {
    position: f64,
    pitch: Smoothed,
    nudge: Smoothed,
}

impl Deck {
    pub fn new() -> Self {
        Self {
            position: 0.0,
            pitch: Smoothed::with_coeff(1.0, 0.002),
            nudge: Smoothed::with_coeff(0.0, 0.002),
        }
    }

    pub fn set_position(&mut self, frame: u64) {
        self.position = frame as f64;
    }

    pub fn position_frames(&self) -> u64 {
        self.position.max(0.0) as u64
    }

    pub fn position(&self) -> f64 {
        self.position
    }

    /// Sets the varispeed pitch in percent. The playhead ratio is `1 + percent / 100`.
    pub fn set_pitch_percent(&mut self, percent: f32) {
        self.pitch.set((1.0 + percent / 100.0).clamp(0.5, 2.0));
    }

    /// Sets the momentary nudge in percentage points, added on top of varispeed.
    pub fn set_nudge_percent(&mut self, percent: f32) {
        self.nudge.set((percent / 100.0).clamp(-0.2, 0.2));
    }

    /// Advances the playhead at the current smoothed pitch plus nudge.
    #[inline]
    pub fn next_sample(&mut self, track: &Track) -> [f32; 2] {
        let sample = track.interpolated_frame(self.position);
        self.position += f64::from(self.pitch.next() + self.nudge.next());
        sample
    }

    /// Current smoothed playback ratio, useful for offline verification.
    #[cfg(test)]
    pub fn speed(&self) -> f32 {
        self.pitch.current() + self.nudge.current()
    }

    pub fn at_or_past_end(&self, track: &Track) -> bool {
        self.position >= track.frames() as f64
    }
}

impl Default for Deck {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::track::ENGINE_RATE;

    #[test]
    fn pitch_ratio_advances_the_playhead() {
        let mut deck = Deck::new();
        let track = Track::from_pcm("sine", ENGINE_RATE, 2, &[0.1; 4_800]).unwrap();
        deck.set_position(0);
        deck.set_pitch_percent(12.0);
        for _ in 0..4_800 {
            let _ = deck.next_sample(&track);
        }
        assert!(deck.position_frames() > 5_000);
    }

    #[test]
    fn nudge_bends_on_top_of_varispeed_and_releases() {
        let mut deck = Deck::new();
        let track = Track::from_pcm("sine", ENGINE_RATE, 2, &[0.1; 48_000]).unwrap();
        deck.set_pitch_percent(6.0);
        deck.set_nudge_percent(3.5);
        for _ in 0..20_000 {
            let _ = deck.next_sample(&track);
        }
        assert!((deck.speed() - 1.095).abs() < 0.001, "{}", deck.speed());

        deck.set_nudge_percent(0.0);
        for _ in 0..20_000 {
            let _ = deck.next_sample(&track);
        }
        assert!((deck.speed() - 1.06).abs() < 0.001, "{}", deck.speed());
    }
}
