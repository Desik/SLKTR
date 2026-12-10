//! Deck playhead, varispeed pitch, momentary nudge and the vinyl backspin envelope.
//!
//! Decoding and file I/O stay in the engine/worker; this module owns the fractional playhead so
//! pitch changes interpolate between frames and never read a whole-frame step. Both decks own one
//! `Deck`, so the playhead, pitch, nudge and backspin state are independent.

use super::biquad::Smoothed;
use super::track::{ENGINE_RATE, Track};

/// Total vinyl backspin / pull-up duration.
pub const BACKSPIN_TOTAL_SECONDS: f32 = 0.85;

const BRAKE_SECONDS: f32 = 0.08;
const ZIP_SECONDS: f32 = 0.45;
const COAST_SECONDS: f32 = 0.32;
const BACKSPIN_SPEED: f32 = -10.0;

const TOTAL_SAMPLES: u32 = (BACKSPIN_TOTAL_SECONDS * ENGINE_RATE as f32) as u32;
const BRAKE_SAMPLES: u32 = (BRAKE_SECONDS * ENGINE_RATE as f32) as u32;
const ZIP_SAMPLES: u32 = (ZIP_SECONDS * ENGINE_RATE as f32) as u32;
const COAST_SAMPLES: u32 = (COAST_SECONDS * ENGINE_RATE as f32) as u32;
const FADE_SAMPLES: u32 = ENGINE_RATE / 100; // 10 ms click-free tail
const CANCEL_SAMPLES: u32 = ENGINE_RATE / 100; // 10 ms resume ramp

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackspinEnd {
    /// The spin ran to the end; the caller should land on the cue point.
    Landed,
    /// PLAY cancelled the spin; leave the playhead where the ramp ended.
    Cancelled,
}

struct BackspinState {
    elapsed: u32,
    start_speed: f32,
    cancel: Option<CancelRamp>,
}

struct CancelRamp {
    elapsed: u32,
    from_speed: f32,
    target_speed: f32,
}

pub struct Deck {
    position: f64,
    pitch: Smoothed,
    nudge: Smoothed,
    backspin: Option<BackspinState>,
}

impl Deck {
    pub fn new() -> Self {
        Self {
            position: 0.0,
            pitch: Smoothed::with_coeff(1.0, 0.002),
            nudge: Smoothed::with_coeff(0.0, 0.002),
            backspin: None,
        }
    }

    pub fn set_position(&mut self, frame: u64) {
        self.position = frame as f64;
    }

    pub fn position_frames(&self) -> u64 {
        if !self.position.is_finite() {
            return 0;
        }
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

    /// Begins the fixed-duration brake → reverse zip → coast envelope.
    pub fn start_backspin(&mut self) {
        self.backspin = Some(BackspinState {
            elapsed: 0,
            start_speed: self.pitch.current() + self.nudge.current(),
            cancel: None,
        });
    }

    /// Requests a short speed ramp back to normal forward playback instead of a hard cut.
    pub fn cancel_backspin(&mut self) {
        let Some(state) = self.backspin.as_mut() else {
            return;
        };
        if state.cancel.is_some() {
            return;
        }
        let current = backspin_speed(state.elapsed, state.start_speed);
        state.cancel = Some(CancelRamp {
            elapsed: 0,
            from_speed: current,
            target_speed: self.pitch.current() + self.nudge.current(),
        });
    }

    /// Drops the envelope without a ramp (used when a deck leaves FILE mode or unloads).
    pub fn stop_backspin(&mut self) {
        self.backspin = None;
    }

    pub fn is_backspinning(&self) -> bool {
        self.backspin.is_some()
    }

    /// Renders one sample of the backspin envelope. Reverse playback clamps at frame zero.
    ///
    /// Returns the sample plus an end marker when the spin lands or a PLAY cancel completes.
    pub fn next_backspin(&mut self, track: &Track) -> ([f32; 2], Option<BackspinEnd>) {
        let Some(state) = self.backspin.as_mut() else {
            return ([0.0, 0.0], None);
        };

        if let Some(cancel) = state.cancel.as_mut() {
            let progress = (cancel.elapsed as f32 / CANCEL_SAMPLES as f32).clamp(0.0, 1.0);
            let smooth = smoothstep(progress);
            let speed = cancel.from_speed + (cancel.target_speed - cancel.from_speed) * smooth;
            let sample = track.interpolated_frame(self.position);
            self.position = (self.position + f64::from(speed)).max(0.0);
            cancel.elapsed += 1;
            if cancel.elapsed >= CANCEL_SAMPLES {
                self.backspin = None;
                return (sample, Some(BackspinEnd::Cancelled));
            }
            return (sample, None);
        }

        let elapsed = state.elapsed;
        if elapsed >= TOTAL_SAMPLES {
            self.backspin = None;
            return ([0.0, 0.0], Some(BackspinEnd::Landed));
        }

        let speed = backspin_speed(elapsed, state.start_speed);
        let gain = tail_gain(elapsed);
        let sample = track.interpolated_frame(self.position);
        self.position = (self.position + f64::from(speed)).max(0.0);
        state.elapsed += 1;
        let sample = [sample[0] * gain, sample[1] * gain];
        if state.elapsed >= TOTAL_SAMPLES {
            self.backspin = None;
            (sample, Some(BackspinEnd::Landed))
        } else {
            (sample, None)
        }
    }

    /// Snaps to a landing frame after a completed spin.
    pub fn land_backspin(&mut self, frame: u64) {
        self.backspin = None;
        self.position = frame as f64;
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

#[inline]
fn smoothstep(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

fn backspin_speed(elapsed: u32, start_speed: f32) -> f32 {
    if elapsed < BRAKE_SAMPLES {
        let progress = elapsed as f32 / BRAKE_SAMPLES as f32;
        start_speed * (1.0 - smoothstep(progress))
    } else if elapsed < BRAKE_SAMPLES + ZIP_SAMPLES {
        let progress = (elapsed - BRAKE_SAMPLES) as f32 / ZIP_SAMPLES as f32;
        // Zero slope at both ends: joins the brake cleanly and hands a full reverse speed to
        // the coast segment.
        let eased = progress * progress;
        BACKSPIN_SPEED * eased
    } else {
        let progress = ((elapsed - BRAKE_SAMPLES - ZIP_SAMPLES).min(COAST_SAMPLES) as f32
            / COAST_SAMPLES as f32)
            .clamp(0.0, 1.0);
        BACKSPIN_SPEED * (1.0 - smoothstep(progress))
    }
}

fn tail_gain(elapsed: u32) -> f32 {
    let remaining = TOTAL_SAMPLES.saturating_sub(elapsed);
    if remaining < FADE_SAMPLES {
        remaining as f32 / FADE_SAMPLES as f32
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn backspin_reverses_the_playhead_and_finishes() {
        let mut deck = Deck::new();
        let track = Track::from_pcm("sine", ENGINE_RATE, 2, &[0.1; 48_000 * 4]).unwrap();
        deck.set_position(48_000);
        deck.start_backspin();
        let mut ended = None;
        for _ in 0..(BACKSPIN_TOTAL_SECONDS * ENGINE_RATE as f32 + 2.0) as usize {
            let (_, end) = deck.next_backspin(&track);
            if end.is_some() {
                ended = end;
                break;
            }
        }
        assert_eq!(ended, Some(BackspinEnd::Landed));
        assert!(deck.position_frames() < 48_000);
        assert!(!deck.is_backspinning());
    }

    #[test]
    fn backspin_at_frame_zero_never_underflows() {
        let mut deck = Deck::new();
        let track = Track::from_pcm("sine", ENGINE_RATE, 2, &[0.2; 48_000]).unwrap();
        deck.set_position(0);
        deck.start_backspin();
        for _ in 0..(BACKSPIN_TOTAL_SECONDS * ENGINE_RATE as f32 + 2.0) as usize {
            let (sample, end) = deck.next_backspin(&track);
            assert!(sample[0].is_finite() && sample[1].is_finite());
            if end.is_some() {
                break;
            }
        }
        assert_eq!(deck.position_frames(), 0);
    }

    #[test]
    fn cancel_ramps_back_to_forward_speed() {
        let mut deck = Deck::new();
        let track = Track::from_pcm("sine", ENGINE_RATE, 2, &[0.1; 48_000 * 4]).unwrap();
        deck.set_position(48_000);
        deck.start_backspin();
        for _ in 0..12_000 {
            let _ = deck.next_backspin(&track);
        }
        deck.cancel_backspin();
        let mut cancelled = false;
        for _ in 0..1_000 {
            let (sample, end) = deck.next_backspin(&track);
            assert!(sample[0].is_finite() && sample[1].is_finite());
            if end == Some(BackspinEnd::Cancelled) {
                cancelled = true;
                break;
            }
        }
        assert!(cancelled);
        assert!(!deck.is_backspinning());
    }
}
