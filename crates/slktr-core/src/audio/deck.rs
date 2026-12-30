//! Deck playhead, varispeed pitch, momentary nudge and the vinyl backspin envelope.
//!
//! Decoding and file I/O stay in the engine/worker; this module owns the fractional playhead so
//! pitch changes interpolate between frames and never read a whole-frame step. Both decks own one
//! `Deck`, so the playhead, pitch, nudge and backspin state are independent.

use super::biquad::{Smoothed, coeff_at_rate};
use super::keylock::KeylockAdapter;
use super::track::{ENGINE_RATE, Track};

/// Total vinyl backspin / pull-up duration.
pub const BACKSPIN_TOTAL_SECONDS: f32 = 0.85;

const BRAKE_SECONDS: f32 = 0.08;
const DEFAULT_START_MS: f32 = 10.0;
const DEFAULT_BRAKE_MS: f32 = 80.0;
const ZIP_SECONDS: f32 = 0.45;
const COAST_SECONDS: f32 = 0.32;
const BACKSPIN_SPEED: f32 = -10.0;

/// Envelope lengths in output frames for one engine rate.
#[derive(Clone, Copy, Debug)]
struct RampLengths {
    total: u32,
    brake: u32,
    zip: u32,
    coast: u32,
    /// 10 ms click-free tail.
    fade: u32,
    /// Resume ramp after a cancelled spin: the vinyl start time.
    cancel: u32,
    /// Half of the anti-click seek crossfade. A clock/sync seek fades out for this long, jumps,
    /// then fades back in for the same duration (10 ms total).
    seek: u32,
    /// 4 ms fade-in applied when a deck starts from silence (e.g. Instant Doubles).
    micro_fade_in: u32,
}

/// Output frames in half of the anti-click seek crossfade.
pub(crate) const fn seek_ramp_frames(sample_rate: u32) -> u32 {
    sample_rate / 200
}

impl RampLengths {
    fn new(sample_rate: u32, start_ms: f32, brake_ms: f32) -> Self {
        let frames = |seconds: f32| (seconds * sample_rate as f32) as u32;
        let ms_frames = |ms: f32| (f64::from(ms) * f64::from(sample_rate) / 1_000.0).round() as u32;
        let brake = ms_frames(brake_ms);
        Self {
            // The default spin is `BACKSPIN_TOTAL_SECONDS`; another brake time stretches it.
            total: frames(BACKSPIN_TOTAL_SECONDS) - frames(BRAKE_SECONDS) + brake,
            brake,
            zip: frames(ZIP_SECONDS),
            coast: frames(COAST_SECONDS),
            fade: sample_rate / 100,
            // At least one frame: the ramp divides by it.
            cancel: ms_frames(start_ms).max(1),
            seek: seek_ramp_frames(sample_rate),
            micro_fade_in: sample_rate / 250,
        }
    }
}

/// Fastest timecode rate the deck follows in either direction.
const TIMECODE_RATE_LIMIT: f64 = 16.0;
/// One-pole step at 48 kHz (about 1.3 ms) that hides the speed steps between blocks of timecode.
const TIMECODE_RATE_COEFF: f64 = 1.0 / 64.0;
/// Below this speed the output fades out, so a stopped record is silent instead of holding one
/// sample value as DC.
const TIMECODE_FADE_RATE: f64 = 0.02;

/// What moves the playhead.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum DeckDrive {
    /// Pitch fader or tempo sync, plus nudge.
    #[default]
    Internal,
    /// A timecode record. Pitch fader, sync, nudge and their speed limits do not apply. `0.0` is
    /// stopped and negative is reverse.
    Timecode { rate: f64 },
}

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

#[derive(Clone, Copy)]
struct SeekRamp {
    target: f64,
    elapsed: u32,
}

pub struct Deck {
    /// The engine rate: how many frames this deck renders per second.
    sample_rate: u32,
    ramps: RampLengths,
    start_ms: f32,
    brake_ms: f32,
    timecode_coeff: f64,
    /// Playhead in the loaded track's own frames.
    position: f64,
    pitch: Smoothed,
    nudge: Smoothed,
    sync_rate: Smoothed,
    sync_active: bool,
    drive: DeckDrive,
    /// Smoothed timecode rate that moves the playhead, and the gain that fades a stopped record.
    timecode_rate: f64,
    timecode_gain: f64,
    backspin: Option<BackspinState>,
    seek_ramp: Option<SeekRamp>,
    micro_fade_in_elapsed: Option<u32>,
    /// The last [`Deck::set_transport`] state. `None` for a caller that never sets it.
    transport: Option<bool>,
    /// Platter speed as a fraction of the playback rate, ramped by PLAY and PAUSE.
    motor: f64,
}

impl Deck {
    /// A deck at the default engine rate.
    pub fn new() -> Self {
        Self::with_sample_rate(ENGINE_RATE)
    }

    /// A deck for an engine at `sample_rate`. Tracks may have another rate.
    pub fn with_sample_rate(sample_rate: u32) -> Self {
        let rate = sample_rate as f32;
        Self {
            sample_rate,
            ramps: RampLengths::new(sample_rate, DEFAULT_START_MS, DEFAULT_BRAKE_MS),
            start_ms: DEFAULT_START_MS,
            brake_ms: DEFAULT_BRAKE_MS,
            timecode_coeff: timecode_coeff(sample_rate),
            position: 0.0,
            pitch: Smoothed::at_rate(1.0, 0.002, rate),
            nudge: Smoothed::at_rate(0.0, 0.002, rate),
            sync_rate: Smoothed::at_rate(1.0, 0.002, rate),
            sync_active: false,
            drive: DeckDrive::Internal,
            timecode_rate: 0.0,
            timecode_gain: 1.0,
            backspin: None,
            seek_ramp: None,
            micro_fade_in_elapsed: None,
            transport: None,
            motor: 1.0,
        }
    }

    /// Moves the deck to another engine rate while no stream is rendering it.
    ///
    /// The playhead, pitch, sync and timecode state stay. A pending seek lands at once and a
    /// running backspin keeps its place in the envelope.
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        if sample_rate == self.sample_rate {
            return;
        }
        if let Some(ramp) = self.seek_ramp.take()
            && ramp.elapsed <= self.ramps.seek
        {
            self.position = ramp.target;
        }
        self.micro_fade_in_elapsed = None;
        let scale = f64::from(sample_rate) / f64::from(self.sample_rate);
        let rescale = |frames: u32| (f64::from(frames) * scale) as u32;
        if let Some(spin) = self.backspin.as_mut() {
            spin.elapsed = rescale(spin.elapsed);
            if let Some(cancel) = spin.cancel.as_mut() {
                cancel.elapsed = rescale(cancel.elapsed);
            }
        }
        let rate = sample_rate as f32;
        for smoother in [&mut self.pitch, &mut self.nudge, &mut self.sync_rate] {
            *smoother = Smoothed::at_rate(smoother.current(), 0.002, rate);
        }
        self.sample_rate = sample_rate;
        self.ramps = RampLengths::new(sample_rate, self.start_ms, self.brake_ms);
        self.timecode_coeff = timecode_coeff(sample_rate);
    }

    /// Sets the vinyl start (`0..=2000` ms) and brake (`20..=2000` ms) times. A non-finite value
    /// takes the default. Safe to call every audio block: it does not allocate.
    ///
    /// The brake is the first part of a backspin and the start is the ramp back to play when a
    /// backspin is cancelled. A running spin keeps its times; new ones apply from the next spin.
    pub fn set_vinyl_ramps_ms(&mut self, start_ms: f32, brake_ms: f32) {
        let start_ms = if start_ms.is_finite() {
            start_ms.clamp(0.0, 2_000.0)
        } else {
            DEFAULT_START_MS
        };
        let brake_ms = if brake_ms.is_finite() {
            brake_ms.clamp(20.0, 2_000.0)
        } else {
            DEFAULT_BRAKE_MS
        };
        if start_ms == self.start_ms && brake_ms == self.brake_ms {
            return;
        }
        self.start_ms = start_ms;
        self.brake_ms = brake_ms;
        if self.backspin.is_none() {
            self.ramps = RampLengths::new(self.sample_rate, start_ms, brake_ms);
        }
    }

    /// PLAY or PAUSE for the internal motor. Call once per audio block, before any seek.
    ///
    /// PLAY ramps up over the vinyl start time and PAUSE ramps down over the brake time, so keep
    /// rendering while [`Deck::is_braking`]. The first call, and any call during a backspin or a
    /// timecode drive, takes effect at once. Does not allocate.
    pub fn set_transport(&mut self, playing: bool) {
        let first = self.transport.replace(playing).is_none();
        if first || self.backspin.is_some() || self.drive != DeckDrive::Internal {
            self.motor = f64::from(u8::from(playing));
        } else if playing && self.start_ms == 0.0 {
            self.motor = 1.0;
        }
    }

    /// True while a PAUSE is still slowing the platter.
    pub fn is_braking(&self) -> bool {
        self.drive == DeckDrive::Internal && self.transport == Some(false) && self.motor > 0.0
    }

    /// True while PLAY or PAUSE still changes the speed of the internal motor.
    pub fn is_transport_ramping(&self) -> bool {
        self.is_braking()
            || (self.drive == DeckDrive::Internal
                && self.transport == Some(true)
                && self.motor < 1.0)
    }

    /// Advances the PLAY/PAUSE ramp by one output frame and returns the platter speed fraction.
    #[inline]
    fn next_motor(&mut self) -> f64 {
        let Some(playing) = self.transport else {
            return 1.0;
        };
        if self.drive != DeckDrive::Internal {
            return 1.0;
        }
        let motor = self.motor;
        self.motor = if playing {
            (motor + 1.0 / f64::from(self.ramps.cancel)).min(1.0)
        } else {
            (motor - 1.0 / f64::from(self.ramps.brake)).max(0.0)
        };
        motor
    }

    pub fn set_position(&mut self, frame: u64) {
        self.position = frame as f64;
        self.seek_ramp = None;
        // A jump on a paused deck is a cue: it must not sound the rest of the brake.
        if self.transport == Some(false) {
            self.motor = 0.0;
        }
    }

    /// Requests a click-free seek. The deck fades out, jumps to `frame`, then fades back in.
    pub fn seek_smoothed(&mut self, frame: u64) {
        self.seek_ramp = Some(SeekRamp {
            target: frame as f64,
            elapsed: 0,
        });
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

    /// Selects what moves the playhead. Call once per audio block.
    ///
    /// A timecode rate is limited to `-16.0..=16.0`, and a non-finite rate counts as stopped.
    /// Timecode takes over from the current speed, so the change does not click.
    pub fn set_drive(&mut self, drive: DeckDrive) {
        if drive == DeckDrive::Internal
            && self.drive != DeckDrive::Internal
            && let Some(playing) = self.transport
        {
            self.motor = f64::from(u8::from(playing));
        }
        self.drive = match drive {
            DeckDrive::Internal => DeckDrive::Internal,
            DeckDrive::Timecode { rate } => {
                if self.drive == DeckDrive::Internal {
                    self.timecode_rate = f64::from(self.playback_rate());
                    self.timecode_gain = 1.0;
                }
                let rate = if rate.is_finite() { rate } else { 0.0 };
                DeckDrive::Timecode {
                    rate: rate.clamp(-TIMECODE_RATE_LIMIT, TIMECODE_RATE_LIMIT),
                }
            }
        };
    }

    pub fn drive(&self) -> DeckDrive {
        self.drive
    }

    /// Sets the varispeed pitch in percent. The playhead ratio is `1 + percent / 100`.
    pub fn set_pitch_percent(&mut self, percent: f32) {
        self.pitch.set((1.0 + percent / 100.0).clamp(0.5, 2.0));
    }

    /// Snaps the varispeed pitch in percent immediately, bypassing the smoother so a cloned deck
    /// (Instant Doubles) starts at the exact source rate on frame 0.
    pub fn snap_pitch_percent(&mut self, percent: f32) {
        self.pitch.snap((1.0 + percent / 100.0).clamp(0.5, 2.0));
    }

    /// Arms a 4 ms linear 0.0 → 1.0 gain ramp for the next output frames.
    pub fn start_micro_fade_in(&mut self) {
        self.micro_fade_in_elapsed = Some(0);
        // Instant Doubles joins at full speed, without the PLAY ramp.
        if self.transport == Some(true) {
            self.motor = 1.0;
        }
    }

    /// Applies the armed micro-fade-in gain to one output frame and disarms at unity.
    #[inline]
    fn apply_micro_fade_in(&mut self, sample: [f32; 2]) -> [f32; 2] {
        let Some(elapsed) = self.micro_fade_in_elapsed else {
            return sample;
        };
        let gain = elapsed as f32 / self.ramps.micro_fade_in as f32;
        self.micro_fade_in_elapsed = if elapsed + 1 >= self.ramps.micro_fade_in {
            None
        } else {
            Some(elapsed + 1)
        };
        [sample[0] * gain, sample[1] * gain]
    }

    /// Transport direction shared with snapshots: reverse while backspinning or running a
    /// negative rate, forward while playing, otherwise stopped/parked. A timecode record at rest
    /// is stopped even while the deck is playing.
    pub fn transport_direction(&self, is_playing: bool) -> i8 {
        if self.backspin.is_some() {
            return -1;
        }
        let rate = self.playback_rate();
        if !is_playing || rate.abs() < 1.0e-4 {
            0
        } else if rate < 0.0 {
            -1
        } else {
            1
        }
    }

    /// Sets the momentary nudge in percentage points, added on top of varispeed or sync.
    pub fn set_nudge_percent(&mut self, percent: f32) {
        self.nudge.set((percent / 100.0).clamp(-0.2, 0.2));
    }

    /// Applies the clock's tempo sync. While active, the sync rate replaces the pitch fader;
    /// the manual nudge remains additive. The rate change is smoothed to avoid a speed jump.
    pub fn set_sync(&mut self, active: bool, rate: f32) {
        if active && !self.sync_active {
            // Start from the fader's current speed so enabling sync is a smooth transition.
            self.sync_rate.snap(self.pitch.current());
        }
        self.sync_active = active;
        if active {
            // Sync rate range plus the clock's +-2% trim. Nudge remains additive on top.
            self.sync_rate.set(rate.clamp(0.49, 2.04));
        }
    }

    /// The smoothed playback ratio the clock should see. Sync replaces the pitch fader when
    /// active; nudge is always additive. A timecode drive reports its signed rate instead.
    pub fn playback_rate(&self) -> f32 {
        if let DeckDrive::Timecode { rate } = self.drive {
            return rate as f32;
        }
        let base = if self.sync_active {
            self.sync_rate.current()
        } else {
            self.pitch.current()
        };
        base + self.nudge.current()
    }

    /// Advances the smoothed speed for one output frame.
    #[inline]
    fn next_speed(&mut self) -> f64 {
        if let DeckDrive::Timecode { rate } = self.drive {
            self.timecode_rate += (rate - self.timecode_rate) * self.timecode_coeff;
            if (rate - self.timecode_rate).abs() < 1.0e-6 {
                self.timecode_rate = rate;
            }
            // Smoothing the gain keeps it up while a scratch passes through zero speed.
            let gain = (self.timecode_rate.abs() / TIMECODE_FADE_RATE).min(1.0);
            self.timecode_gain += (gain - self.timecode_gain) * self.timecode_coeff;
            if (gain - self.timecode_gain).abs() < 1.0e-6 {
                self.timecode_gain = gain;
            }
            return self.timecode_rate;
        }
        let base = if self.sync_active {
            self.sync_rate.next()
        } else {
            self.pitch.next()
        };
        f64::from(base + self.nudge.next())
    }

    /// Moves the playhead by one output frame at `speed`, converted to the track's frames. Reverse
    /// stops at frame zero, and a record running past the end of the
    /// track waits there, so turning it back is heard at once.
    #[inline]
    fn advance(&mut self, speed: f64, track: &Track) {
        self.position = (self.position + speed * track.step_at(self.sample_rate)).max(0.0);
        if self.drive != DeckDrive::Internal {
            self.position = self.position.min(track.frames() as f64);
        }
    }

    /// Track audio under the playhead, faded out as a timecode record comes to rest.
    #[inline]
    fn source_frame(&self, track: &Track) -> [f32; 2] {
        let sample = track.interpolated_frame(self.position);
        if self.drive == DeckDrive::Internal {
            return sample;
        }
        let gain = self.timecode_gain as f32;
        [sample[0] * gain, sample[1] * gain]
    }

    /// Advances the playhead at the current smoothed pitch plus nudge, or performs the seek
    /// crossfade when one is pending.
    #[inline]
    pub fn next_sample(&mut self, track: &Track) -> [f32; 2] {
        if let Some(ramp) = self.seek_ramp {
            let half = self.ramps.seek;
            // At the midpoint the playhead jumps; both sides of the crossfade are near zero.
            if ramp.elapsed == half {
                self.position = ramp.target;
            }
            let motor = self.next_motor();
            let sample = self.source_frame(track);
            let gain = motor_gain(motor)
                * if ramp.elapsed < half {
                    1.0 - ramp.elapsed as f32 / half as f32
                } else {
                    (ramp.elapsed - half) as f32 / half as f32
                };
            let speed = self.next_speed() * motor;
            self.advance(speed, track);
            let next_elapsed = ramp.elapsed + 1;
            if next_elapsed >= half * 2 {
                self.seek_ramp = None;
            } else {
                self.seek_ramp = Some(SeekRamp {
                    elapsed: next_elapsed,
                    ..ramp
                });
            }
            return self.apply_micro_fade_in([sample[0] * gain, sample[1] * gain]);
        }
        let motor = self.next_motor();
        let sample = self.source_frame(track);
        let speed = self.next_speed() * motor;
        self.advance(speed, track);
        let gain = motor_gain(motor);
        self.apply_micro_fade_in([sample[0] * gain, sample[1] * gain])
    }

    /// True while the anti-click seek crossfade owns the output.
    pub fn is_seek_ramping(&self) -> bool {
        self.seek_ramp.is_some()
    }

    /// True while a smoothed seek is still fading out: the playhead has not jumped yet.
    pub fn seek_jump_pending(&self) -> bool {
        self.seek_ramp
            .is_some_and(|ramp| ramp.elapsed <= self.ramps.seek)
    }

    /// Key-locked variant of [`Self::next_sample`]. The adapter returns the varispeed frame while
    /// bypassed/priming, then the blended key-locked frame. Once the adapter is audible, its
    /// acknowledged source playhead becomes the deck's canonical position.
    #[inline]
    pub fn next_sample_keylocked(
        &mut self,
        track: &Track,
        adapter: &mut KeylockAdapter,
    ) -> [f32; 2] {
        // Key-lock would hold the pitch through a PLAY or PAUSE ramp, so varispeed renders it.
        if self.seek_ramp.is_some() || self.is_transport_ramping() {
            return self.next_sample(track);
        }
        let normal = self.source_frame(track);
        let output = adapter.next_frame(normal);
        // The speed keeps smoothing while key-lock owns the playhead. The engine passes it to the
        // adapter, so freezing it here would freeze pitch, sync and timecode changes.
        let speed = self.next_speed();
        if adapter.mix() > 0.0 {
            self.position = adapter.position_frame() as f64;
        } else {
            self.advance(speed, track);
        }
        self.apply_micro_fade_in(output)
    }

    /// Begins the fixed-duration brake → reverse zip → coast envelope.
    pub fn start_backspin(&mut self) {
        self.ramps = RampLengths::new(self.sample_rate, self.start_ms, self.brake_ms);
        // The spin replaces a brake; a paused deck stays stopped after it.
        if self.transport == Some(false) {
            self.motor = 0.0;
        }
        self.backspin = Some(BackspinState {
            elapsed: 0,
            start_speed: self.playback_rate(),
            cancel: None,
        });
    }

    /// Requests a short speed ramp back to normal forward playback instead of a hard cut.
    pub fn cancel_backspin(&mut self) {
        let target_speed = self.playback_rate();
        let Some(state) = self.backspin.as_mut() else {
            return;
        };
        if state.cancel.is_some() {
            return;
        }
        let current = backspin_speed(&self.ramps, state.elapsed, state.start_speed);
        state.cancel = Some(CancelRamp {
            elapsed: 0,
            from_speed: current,
            target_speed,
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
        let ramps = self.ramps;
        let step = track.step_at(self.sample_rate);
        let Some(state) = self.backspin.as_mut() else {
            return ([0.0, 0.0], None);
        };

        if let Some(cancel) = state.cancel.as_mut() {
            let progress = (cancel.elapsed as f32 / ramps.cancel as f32).clamp(0.0, 1.0);
            let smooth = smoothstep(progress);
            let speed = cancel.from_speed + (cancel.target_speed - cancel.from_speed) * smooth;
            let sample = track.interpolated_frame(self.position);
            self.position = (self.position + f64::from(speed) * step).max(0.0);
            cancel.elapsed += 1;
            if cancel.elapsed >= ramps.cancel {
                self.backspin = None;
                return (sample, Some(BackspinEnd::Cancelled));
            }
            return (sample, None);
        }

        let elapsed = state.elapsed;
        if elapsed >= ramps.total {
            self.backspin = None;
            return ([0.0, 0.0], Some(BackspinEnd::Landed));
        }

        let speed = backspin_speed(&ramps, elapsed, state.start_speed);
        let gain = tail_gain(&ramps, elapsed);
        let sample = track.interpolated_frame(self.position);
        self.position = (self.position + f64::from(speed) * step).max(0.0);
        state.elapsed += 1;
        let sample = [sample[0] * gain, sample[1] * gain];
        if state.elapsed >= ramps.total {
            self.backspin = None;
            (sample, Some(BackspinEnd::Landed))
        } else {
            (sample, None)
        }
    }

    /// Snaps to a landing frame after a completed spin.
    pub fn land_backspin(&mut self, frame: u64) {
        self.backspin = None;
        self.seek_ramp = None;
        self.position = frame as f64;
    }

    /// Current smoothed playback ratio, useful for offline verification.
    #[cfg(test)]
    pub fn speed(&self) -> f32 {
        self.playback_rate()
    }

    /// True when playback has run off the end. A timecode record that is stopped or reversing
    /// there has not ended.
    pub fn at_or_past_end(&self, track: &Track) -> bool {
        let forward = match self.drive {
            DeckDrive::Internal => true,
            DeckDrive::Timecode { rate } => rate > 0.0,
        };
        forward && self.position >= track.frames() as f64
    }
}

impl Default for Deck {
    fn default() -> Self {
        Self::new()
    }
}

/// Fades a nearly stopped platter, like a stopped timecode record, so it does not hold one level.
#[inline]
fn motor_gain(motor: f64) -> f32 {
    (motor / TIMECODE_FADE_RATE).min(1.0) as f32
}

#[inline]
fn smoothstep(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

fn timecode_coeff(sample_rate: u32) -> f64 {
    if sample_rate == ENGINE_RATE {
        TIMECODE_RATE_COEFF
    } else {
        f64::from(coeff_at_rate(
            TIMECODE_RATE_COEFF as f32,
            sample_rate as f32,
        ))
    }
}

fn backspin_speed(ramps: &RampLengths, elapsed: u32, start_speed: f32) -> f32 {
    if elapsed < ramps.brake {
        let progress = elapsed as f32 / ramps.brake as f32;
        start_speed * (1.0 - smoothstep(progress))
    } else if elapsed < ramps.brake + ramps.zip {
        let progress = (elapsed - ramps.brake) as f32 / ramps.zip as f32;
        // Zero slope at both ends: joins the brake cleanly and hands a full reverse speed to
        // the coast segment.
        let eased = progress * progress;
        BACKSPIN_SPEED * eased
    } else {
        let progress = ((elapsed - ramps.brake - ramps.zip).min(ramps.coast) as f32
            / ramps.coast as f32)
            .clamp(0.0, 1.0);
        BACKSPIN_SPEED * (1.0 - smoothstep(progress))
    }
}

fn tail_gain(ramps: &RampLengths, elapsed: u32) -> f32 {
    let remaining = ramps.total.saturating_sub(elapsed);
    if remaining < ramps.fade {
        remaining as f32 / ramps.fade as f32
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deck_speed_pitch_and_timecode_drive() {
        {
            // Deck speed combines pitch sync and nudge.
            let mut deck = Deck::new();
            let track = Track::from_pcm("sine", ENGINE_RATE, 2, &[0.1; 4_800]).unwrap();
            deck.set_position(0);
            deck.set_pitch_percent(12.0);
            for _ in 0..4_800 {
                let _ = deck.next_sample(&track);
            }
            assert!(
                deck.position_frames() > 5_000,
                "12% pitch should advance the playhead faster than unity, got {}",
                deck.position_frames()
            );

            let mut deck = Deck::new();
            let track = Track::from_pcm("sine", ENGINE_RATE, 2, &[0.1; 48_000]).unwrap();
            deck.set_pitch_percent(6.0);
            deck.set_nudge_percent(3.5);
            for _ in 0..20_000 {
                let _ = deck.next_sample(&track);
            }
            assert!(
                (deck.speed() - 1.095).abs() < 0.001,
                "nudge should add on top of varispeed: {}",
                deck.speed()
            );

            deck.set_nudge_percent(0.0);
            for _ in 0..20_000 {
                let _ = deck.next_sample(&track);
            }
            assert!(
                (deck.speed() - 1.06).abs() < 0.001,
                "nudge release should return to varispeed: {}",
                deck.speed()
            );

            let mut deck = Deck::new();
            let track = Track::from_pcm("sine", ENGINE_RATE, 2, &[0.1; 48_000 * 4]).unwrap();
            deck.set_pitch_percent(10.0);
            deck.set_sync(true, 0.8);
            deck.set_nudge_percent(3.5);
            for _ in 0..40_000 {
                let _ = deck.next_sample(&track);
            }
            assert!(
                (deck.speed() - 0.835).abs() < 0.002,
                "sync should replace the pitch fader while keeping nudge additive: {}",
                deck.speed()
            );
            deck.set_sync(false, 1.0);
            for _ in 0..40_000 {
                let _ = deck.next_sample(&track);
            }
            assert!(
                (deck.speed() - 1.135).abs() < 0.002,
                "disabling sync should restore the pitch fader plus nudge: {}",
                deck.speed()
            );
        }
        {
            // Pitch changes reach the deck while key lock is audible.
            use crate::audio::keylock::KeylockConfig;
            use std::sync::Arc;

            let track = Arc::new(Track::from_pcm("dc", ENGINE_RATE, 2, &[0.1; 96_000]).unwrap());
            let mut adapter = KeylockAdapter::new(
                Arc::clone(&track),
                KeylockConfig {
                    source_frames: track.frames(),
                    initial_position: 0,
                    initial_rate: 1.0,
                    initially_enabled: true,
                    output_sample_rate: ENGINE_RATE,
                },
            )
            .unwrap();
            let mut deck = Deck::new();
            for _ in 0..1_000 {
                let _ = deck.next_sample_keylocked(&track, &mut adapter);
            }
            assert!(adapter.mix() > 0.999);
            deck.set_pitch_percent(8.0);
            for _ in 0..8_000 {
                let _ = deck.next_sample_keylocked(&track, &mut adapter);
            }
            assert!((deck.playback_rate() - 1.08).abs() < 0.001);
        }
        {
            // Timecode drive scratches within the track and ignores the fader.
            let track = Track::from_pcm("dc", ENGINE_RATE, 2, &[0.5; 96_000]).unwrap();
            let mut deck = Deck::new();
            let mut last = 0.5;
            let mut run = |deck: &mut Deck, rate: f64, frames: usize| {
                deck.set_drive(DeckDrive::Timecode { rate });
                for _ in 0..frames {
                    let sample = deck.next_sample(&track)[0];
                    assert!((sample - last).abs() < 0.02, "click at rate {rate}");
                    last = sample;
                }
                last
            };
            deck.set_position(24_000);
            deck.set_pitch_percent(50.0);
            deck.set_nudge_percent(10.0);
            deck.set_sync(true, 1.5);

            run(&mut deck, 1.0, 1_000);
            assert!((deck.position() - 25_000.0).abs() < 1.0);
            run(&mut deck, -4.0, 2_000);
            assert!((17_000.0..17_500.0).contains(&deck.position()));
            assert_eq!(deck.playback_rate(), -4.0);
            assert_eq!(deck.transport_direction(true), -1);
            assert_eq!(deck.transport_direction(false), 0);

            // A stopped record parks the playhead and goes silent rather than holding DC.
            assert_eq!(run(&mut deck, 0.0, 4_000), 0.0);
            let parked = deck.position();
            run(&mut deck, 0.0, 1_000);
            assert_eq!(deck.position(), parked);
            assert_eq!(deck.transport_direction(true), 0);

            // Reverse stops at zero, forward stops at the end, and only forward counts as ended.
            run(&mut deck, -16.0, 4_000);
            assert_eq!(deck.position(), 0.0);
            deck.set_position(track.frames() - 10);
            deck.set_drive(DeckDrive::Timecode { rate: 8.0 });
            for _ in 0..500 {
                let _ = deck.next_sample(&track);
            }
            assert_eq!(deck.position_frames(), track.frames());
            assert!(deck.at_or_past_end(&track));
            for rate in [0.0, -1.0] {
                deck.set_drive(DeckDrive::Timecode { rate });
                assert!(!deck.at_or_past_end(&track));
            }

            for (rate, expected) in [
                (f64::NAN, 0.0),
                (f64::INFINITY, 0.0),
                (100.0, 16.0),
                (-100.0, -16.0),
            ] {
                deck.set_drive(DeckDrive::Timecode { rate });
                assert_eq!(deck.drive(), DeckDrive::Timecode { rate: expected });
            }
            deck.set_drive(DeckDrive::Internal);
            assert!(deck.playback_rate() > 0.0);
        }
    }

    #[test]
    fn ramps_fades_and_cue_jumps_are_click_free() {
        {
            // Micro fade in starts at zero and reaches unity.
            let mut deck = Deck::new();
            deck.snap_pitch_percent(10.0);
            assert!(
                (deck.speed() - 1.1).abs() < 1e-6,
                "snap_pitch_percent should bypass the pitch smoother: {}",
                deck.speed()
            );
            deck.snap_pitch_percent(0.0);
            assert_eq!(deck.transport_direction(false), 0);
            assert_eq!(deck.transport_direction(true), 1);

            let track = Track::from_pcm("dc", ENGINE_RATE, 2, &[0.5; 4_800]).unwrap();
            deck.set_position(0);
            deck.start_micro_fade_in();
            let first = deck.next_sample(&track);
            assert_eq!(first, [0.0, 0.0], "micro fade should start silent");
            let mut last = 0.0_f32;
            for index in 1..deck.ramps.micro_fade_in {
                let sample = deck.next_sample(&track);
                assert!(
                    sample[0].is_finite() && sample[1].is_finite(),
                    "micro fade must stay finite"
                );
                let expected = 0.5 * index as f32 / deck.ramps.micro_fade_in as f32;
                assert!(
                    (sample[0] - expected).abs() < 1e-5,
                    "ramp at frame {index} should be {expected}, got {}",
                    sample[0]
                );
                last = sample[0];
            }
            assert!((last - 0.497_396).abs() < 1e-4);
            let full = deck.next_sample(&track);
            assert!(
                (full[0] - 0.5).abs() < 1e-5 && (full[1] - 0.5).abs() < 1e-5,
                "micro fade should reach unity after the ramp: {full:?}"
            );

            deck.start_backspin();
            assert_eq!(
                deck.transport_direction(true),
                -1,
                "backspin should report reverse direction"
            );
        }
        {
            // Vinyl ramps keep the defaults and clamp custom times.
            let track = Track::from_pcm("dc", ENGINE_RATE, 2, &[0.1; 48_000 * 4]).unwrap();
            // Frames of a full spin, and of the ramp back to play after a cancel.
            let measure = |deck: &mut Deck| {
                let run = |deck: &mut Deck| {
                    (1..ENGINE_RATE * 8)
                        .find(|_| deck.next_backspin(&track).1.is_some())
                        .unwrap()
                };
                deck.set_position(96_000);
                deck.start_backspin();
                let spin = run(deck);
                deck.start_backspin();
                deck.cancel_backspin();
                (spin, run(deck))
            };

            let mut deck = Deck::new();
            let default = measure(&mut deck);
            assert_eq!(deck.ramps.brake, 3_840);
            assert_eq!(default.1, 480);
            assert!(default.0.abs_diff(40_800) <= 1, "{}", default.0);
            deck.set_vinyl_ramps_ms(10.0, 80.0);
            assert_eq!(measure(&mut deck), default);

            deck.set_vinyl_ramps_ms(500.0, 1_080.0);
            assert_eq!(measure(&mut deck), (default.0 + 48_000, 24_000));
            deck.set_vinyl_ramps_ms(-1.0, 0.0);
            assert_eq!((deck.ramps.cancel, deck.ramps.brake), (1, 960));
            deck.set_vinyl_ramps_ms(9_000.0, 9_000.0);
            assert_eq!((deck.ramps.cancel, deck.ramps.brake), (96_000, 96_000));
            deck.set_vinyl_ramps_ms(f32::NAN, f32::NAN);
            assert_eq!(measure(&mut deck), default);

            // A running spin keeps its envelope; the change waits for the next one.
            deck.start_backspin();
            deck.set_vinyl_ramps_ms(10.0, 2_000.0);
            assert_eq!(deck.ramps.brake, 3_840);
            deck.stop_backspin();
            deck.start_backspin();
            assert_eq!(deck.ramps.brake, 96_000);
        }
        {
            // Play and pause ramp the speed and cue jumps stay crisp.
            let track = Track::from_pcm("dc", ENGINE_RATE, 2, &[0.5; 48_000 * 4]).unwrap();
            let step = |deck: &mut Deck| {
                let before = deck.position();
                let _ = deck.next_sample(&track);
                deck.position() - before
            };
            let mut deck = Deck::new();
            deck.set_vinyl_ramps_ms(100.0, 200.0);
            deck.set_transport(false);
            deck.set_transport(true);
            let up: Vec<f64> = (0..4_802).map(|_| step(&mut deck)).collect();
            assert_eq!(up[0], 0.0);
            assert!((up[2_400] - 0.5).abs() < 0.01, "{}", up[2_400]);
            assert!((up[4_801] - 1.0).abs() < 1e-9);

            deck.set_transport(false);
            let down: Vec<f64> = (0..9_600).map(|_| step(&mut deck)).collect();
            assert!((down[4_800] - 0.5).abs() < 0.01, "{}", down[4_800]);
            assert!(down.windows(2).all(|pair| pair[1] <= pair[0] + 1e-9));
            assert_eq!(step(&mut deck), 0.0);
            assert!(!deck.is_braking());

            // A 0 ms start is instant.
            deck.set_vinyl_ramps_ms(0.0, 200.0);
            deck.set_transport(true);
            assert!((step(&mut deck) - 1.0).abs() < 1e-9);

            // A cue jump keeps full speed while playing and ends the brake when pausing.
            deck.seek_smoothed(48_000);
            assert!((step(&mut deck) - 1.0).abs() < 1e-9);
            deck.set_transport(false);
            deck.set_position(1_000);
            assert!(!deck.is_braking());
        }
        {
            // Sync seek fades out jumps and fades back in.
            let mut deck = Deck::new();
            let track = Track::from_pcm("dc", ENGINE_RATE, 2, &[0.5; 48_000 * 4]).unwrap();
            deck.set_position(0);
            deck.seek_smoothed(96_000);
            let mut minimum = f32::MAX;
            for _ in 0..seek_ramp_frames(ENGINE_RATE) * 2 {
                let sample = deck.next_sample(&track);
                assert!(sample[0].is_finite() && sample[1].is_finite());
                minimum = minimum.min(sample[0]);
            }
            assert!(
                minimum.abs() < 0.05,
                "seek midpoint should be faded: {minimum}"
            );
            assert!(
                deck.position_frames() >= 96_000,
                "seek should land at the requested frame"
            );
        }
    }

    #[test]
    fn backspin_handles_landing_underflow_and_cancel() {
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
        assert_eq!(
            ended,
            Some(BackspinEnd::Landed),
            "backspin from a mid-track position should land on cue"
        );
        assert!(
            deck.position_frames() < 48_000,
            "backspin should move the playhead backward"
        );
        assert!(
            !deck.is_backspinning(),
            "backspin should stop once it lands"
        );

        let mut deck = Deck::new();
        let track = Track::from_pcm("sine", ENGINE_RATE, 2, &[0.2; 48_000]).unwrap();
        deck.set_position(0);
        deck.start_backspin();
        for _ in 0..(BACKSPIN_TOTAL_SECONDS * ENGINE_RATE as f32 + 2.0) as usize {
            let (sample, end) = deck.next_backspin(&track);
            assert!(
                sample[0].is_finite() && sample[1].is_finite(),
                "backspin at frame zero must stay finite"
            );
            if end.is_some() {
                break;
            }
        }
        assert_eq!(
            deck.position_frames(),
            0,
            "backspin at frame zero must not underflow"
        );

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
            assert!(
                sample[0].is_finite() && sample[1].is_finite(),
                "cancelled backspin should stay finite"
            );
            if end == Some(BackspinEnd::Cancelled) {
                cancelled = true;
                break;
            }
        }
        assert!(cancelled, "cancel should ramp back and report Cancelled");
        assert!(!deck.is_backspinning(), "cancel should stop the backspin");
    }

    fn tone_track(sample_rate: u32, seconds: u32, hz: f32) -> Track {
        let frames = sample_rate as usize * seconds as usize;
        let mut pcm = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let time = frame as f32 / sample_rate as f32;
            let sample = (std::f32::consts::TAU * hz * time).sin() * 0.5;
            pcm.push(sample);
            pcm.push(sample);
        }
        Track::from_pcm_at("tone", sample_rate, sample_rate, 2, &pcm).unwrap()
    }

    fn rising_zero_crossing_hz(samples: &[f32], sample_rate: u32) -> f64 {
        let mut first = None;
        let mut last = None;
        let mut count = 0usize;
        for (index, pair) in samples.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            if a <= 0.0 && b > 0.0 {
                let frac = f64::from(-a / (b - a));
                let time = (index as f64 + frac) / f64::from(sample_rate);
                first.get_or_insert(time);
                last = Some(time);
                count += 1;
            }
        }
        assert!(count > 4, "too few zero crossings");
        (count - 1) as f64 / (last.unwrap() - first.unwrap())
    }

    #[test]
    fn playback_in_seconds_matches_at_every_rate() {
        {
            // Playhead and tone match seconds at every rate combination.
            let hz = 440.0_f32;
            for track_rate in [44_100u32, 48_000] {
                let track = tone_track(track_rate, 4, hz);
                for engine_rate in [44_100u32, 48_000] {
                    for pitch_percent in [0.0_f32, 8.0] {
                        let context = format!(
                            "{track_rate} Hz track, {engine_rate} Hz engine, pitch {pitch_percent}%"
                        );
                        let mut deck = Deck::with_sample_rate(engine_rate);
                        deck.set_position(0);
                        deck.set_pitch_percent(pitch_percent);
                        let frames = engine_rate as usize;
                        let mut rendered = Vec::with_capacity(frames);
                        for _ in 0..frames {
                            rendered.push(deck.next_sample(&track)[0]);
                        }
                        let playhead_seconds = deck.position() / f64::from(track_rate);
                        let expected_seconds = 1.0 + f64::from(pitch_percent) / 100.0;
                        assert!(
                            (playhead_seconds - expected_seconds).abs() < 1e-3,
                            "{context}: playhead {playhead_seconds} s"
                        );
                        let window = &rendered[frames / 10..frames * 9 / 10];
                        let measured = rising_zero_crossing_hz(window, engine_rate);
                        let expected_hz = f64::from(hz) * expected_seconds;
                        assert!(
                            (measured - expected_hz).abs() / expected_hz < 1e-3,
                            "{context}: tone {measured} Hz, expected {expected_hz} Hz"
                        );
                    }
                }
            }
        }
        {
            // Backspin duration is the same in seconds at both rates.
            let mut durations = Vec::new();
            for engine_rate in [44_100u32, 48_000] {
                let track = tone_track(engine_rate, 2, 440.0);
                let mut deck = Deck::with_sample_rate(engine_rate);
                deck.set_position(u64::from(engine_rate));
                deck.start_backspin();
                let mut frames = 0u32;
                loop {
                    let (_, end) = deck.next_backspin(&track);
                    frames += 1;
                    if let Some(end) = end {
                        assert_eq!(end, BackspinEnd::Landed);
                        break;
                    }
                    assert!(frames < engine_rate * 2, "backspin never ended");
                }
                durations.push(f64::from(frames) / f64::from(engine_rate));
            }
            for duration in &durations {
                assert!(
                    (duration - f64::from(BACKSPIN_TOTAL_SECONDS)).abs() < 1e-4,
                    "backspin took {duration} s"
                );
            }
            assert!((durations[0] - durations[1]).abs() < 1e-9, "{durations:?}");
        }
        {
            // Set sample rate keeps seconds and lands a pending seek.
            let track = tone_track(48_000, 4, 440.0);
            let mut deck = Deck::with_sample_rate(48_000);
            for _ in 0..4_800 {
                let _ = deck.next_sample(&track);
            }
            let before = deck.position() / 48_000.0;
            assert!((before - 0.1).abs() < 1e-9, "{before}");
            deck.set_sample_rate(44_100);
            assert!(
                (deck.position() / 48_000.0 - before).abs() < 1e-9,
                "position moved in seconds: {}",
                deck.position() / 48_000.0
            );
            for _ in 0..4_410 {
                let _ = deck.next_sample(&track);
            }
            assert!(
                (deck.position() / 48_000.0 - 0.2).abs() < 1e-6,
                "after 0.1 s at a 44.1 kHz engine: {} s",
                deck.position() / 48_000.0
            );

            let mut deck = Deck::with_sample_rate(48_000);
            deck.set_position(0);
            deck.seek_smoothed(96_000);
            assert!(deck.is_seek_ramping() && deck.seek_jump_pending());
            deck.set_sample_rate(44_100);
            assert_eq!(deck.position_frames(), 96_000);
            assert!(!deck.is_seek_ramping());
            assert!((deck.position() / 48_000.0 - 2.0).abs() < 1e-9);
        }
    }
}
