//! Per-deck timecode control: settings, the INT/ABS/REL/THRU state machine and calibration.
//!
//! [`DvsMachine::step`] runs once per audio block. It takes the latest [`DvsBlock`] and the deck
//! playhead, and says how the deck should move. Nothing here allocates, locks or fails, so all of
//! it is safe on the audio thread.

use serde::{Deserialize, Serialize};

use super::decoder::{DvsBlock, DvsConfig};
use super::formats::TimecodeId;
use super::lfsr::LockState;
use super::riaa::PhonoEq;
use super::sanitize_lead_in_offset_secs;
use crate::audio::deck::{DeckDrive, seek_ramp_frames};
use crate::audio::track::ENGINE_RATE;

/// Speed below which a record counts as standing still.
const STOPPED_RATE: f64 = 0.03;
/// Signal lost after slowing to this fraction of its recent speed is a record being stopped. A
/// cartridge gets quieter as the record slows, so a weak one goes silent well before the stop.
const BRAKED_RATIO: f64 = 0.6;
const RECENT_SPEED_SECONDS: f64 = 0.300;
const RATE_LIMIT: f64 = 16.0;

/// Confidence needed to start following a record, and to keep following it.
const LOCK_CONFIDENCE: f32 = 0.5;
const KEEP_CONFIDENCE: f32 = 0.2;
/// Confidence falls faster than the measured speed when the needle lifts. A drop below this
/// fraction of recent confidence therefore means the speed is no longer real, so it is ignored.
const CONFIDENCE_DROP: f32 = 0.8;
const RECENT_CONFIDENCE_SECONDS: f64 = 0.050;
/// Longest time to run on the last speed without a usable block.
const MAX_DOUBT_SECONDS: f64 = 0.050;

/// A sudden change this large from steady speed is treated as a crackle for one block.
const JUMP_RATE: f64 = 0.6;
const JUMP_STEP: f64 = 0.15;
const STEADY_DELTA: f64 = 0.1;
/// Fastest accepted speed change, per second.
const SLEW_PER_SECOND: f64 = 500.0;
/// Smoothing for a steady record, and for a scratch.
const STEADY_SECONDS: f64 = 0.006;
const SCRATCH_SECONDS: f64 = 0.0015;

/// Distance from the needle that needs a seek: 60 ms, plus 40 ms per unit of speed.
const SEEK_SECONDS: f64 = 0.060;
/// Extra seek distance per unit of speed, in seconds.
const SEEK_SECONDS_PER_RATE: f64 = 0.040;
/// A large distance must last this long unless the decoder reports a needle drop.
const SEEK_CONFIRM_SECONDS: f64 = 0.005;
/// When ABS first locks, a playhead further than this from the needle seeks.
const ALIGN_SECONDS: f64 = 0.010;
/// Drift below this is measurement noise.
const DRIFT_DEADBAND_SECONDS: f64 = 0.0015;
const DRIFT_SECONDS: f64 = 0.25;
const DRIFT_TRIM_LIMIT: f64 = 0.02;

const FALLBACK_RAMP_SECONDS: f64 = 0.300;

// ── Settings ────────────────────────────────────────────────────────────────────────────────

/// What controls a deck.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DvsMode {
    /// SLKTR's own transport.
    #[default]
    Int,
    /// The needle sets both speed and place in the track.
    Abs,
    /// The needle sets speed only.
    Rel,
    /// The input plays straight through the deck channel.
    Thru,
}

impl DvsMode {
    /// True for the modes that read timecode.
    pub const fn is_timecode(self) -> bool {
        matches!(self, Self::Abs | Self::Rel)
    }
}

/// What a deck does when the timecode signal disappears while the record is moving.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalLossPolicy {
    /// Keep playing at the pitch fader's speed.
    #[default]
    FallbackInt,
    /// Stop the playhead until the signal returns.
    Hold,
    /// Pause the deck.
    Stop,
}

/// Saved timecode settings for one deck.
///
/// Decibels and seconds are stored in whole tenths so the type can be `Eq`. Read them through the
/// helper methods, which limit out-of-range values from a hand-edited file.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DvsDeckSettings {
    pub mode: DvsMode,
    pub format: TimecodeId,
    pub riaa: PhonoEq,
    /// `-240..=480`, or -24 to +48 dB.
    pub input_gain_tenths_db: i16,
    /// `-720..=-120`, or -72 to -12 dB.
    pub threshold_tenths_db: i16,
    /// `0..=1200`, or 0 to 120 seconds.
    pub lead_in_tenths_sec: u16,
    pub swap_channels: bool,
    pub on_signal_loss: SignalLossPolicy,
    /// `0..=2000`. How long to keep the last speed before `on_signal_loss` applies.
    pub hold_ms: u16,
    /// Return to timecode by itself after `on_signal_loss` has fallen back or stopped the deck.
    pub auto_relock: bool,
    /// Sticker Lock: raw absolute timecode position in seconds that maps to track start.
    /// `0.0..=3600.0`; non-finite values read as 0. Applied in ABS mode.
    #[serde(default)]
    pub lead_in_offset_secs: f32,
    /// Counts the DJ's mode picks, so picking the saved mode again still reaches the machine.
    /// Set it through [`Self::select_mode`]. Never saved.
    #[serde(skip)]
    pub selection: u32,
}

// Sanitized settings are always finite, so the marker trait holds for every value the app uses.
impl Eq for DvsDeckSettings {}

impl Default for DvsDeckSettings {
    fn default() -> Self {
        Self {
            mode: DvsMode::Int,
            format: TimecodeId::SeratoVinylA,
            riaa: PhonoEq::Line,
            input_gain_tenths_db: 0,
            threshold_tenths_db: -420,
            lead_in_tenths_sec: 0,
            swap_channels: false,
            on_signal_loss: SignalLossPolicy::FallbackInt,
            hold_ms: 300,
            auto_relock: true,
            lead_in_offset_secs: 0.0,
            selection: 0,
        }
    }
}

impl DvsDeckSettings {
    /// The DJ picks a mode. Unlike writing `mode`, this takes effect even when `mode` is already
    /// saved, for example to return to ABS after a cue switched the deck to REL.
    pub fn select_mode(&mut self, mode: DvsMode) {
        self.mode = mode;
        self.selection = self.selection.wrapping_add(1);
    }

    /// Copy with every number inside its documented range.
    pub fn sanitized(self) -> Self {
        Self {
            input_gain_tenths_db: self.input_gain_tenths_db.clamp(-240, 480),
            threshold_tenths_db: self.threshold_tenths_db.clamp(-720, -120),
            lead_in_tenths_sec: self.lead_in_tenths_sec.min(1_200),
            hold_ms: self.hold_ms.min(2_000),
            lead_in_offset_secs: sanitize_lead_in_offset_secs(self.lead_in_offset_secs),
            ..self
        }
    }

    pub fn input_gain_db(&self) -> f32 {
        f32::from(self.sanitized().input_gain_tenths_db) / 10.0
    }

    pub fn threshold_db(&self) -> f32 {
        f32::from(self.sanitized().threshold_tenths_db) / 10.0
    }

    pub fn lead_in_seconds(&self) -> f32 {
        f32::from(self.sanitized().lead_in_tenths_sec) / 10.0
    }

    /// Sticker Lock offset in seconds, limited to `0.0..=3600.0`.
    pub fn lead_in_offset_secs(&self) -> f32 {
        sanitize_lead_in_offset_secs(self.lead_in_offset_secs)
    }

    /// Rounds to the nearest tenth and limits the range. Ignores non-finite values.
    pub fn set_input_gain_db(&mut self, db: f32) {
        if db.is_finite() {
            self.input_gain_tenths_db = (db * 10.0).round().clamp(-240.0, 480.0) as i16;
        }
    }

    /// Rounds to the nearest tenth and limits the range. Ignores non-finite values.
    pub fn set_threshold_db(&mut self, db: f32) {
        if db.is_finite() {
            self.threshold_tenths_db = (db * 10.0).round().clamp(-720.0, -120.0) as i16;
        }
    }

    /// Rounds to the nearest tenth and limits the range. Ignores non-finite values.
    pub fn set_lead_in_seconds(&mut self, seconds: f32) {
        if seconds.is_finite() {
            self.lead_in_tenths_sec = (seconds * 10.0).round().clamp(0.0, 1_200.0) as u16;
        }
    }

    /// Limits the Sticker Lock offset to `0.0..=3600.0`. Non-finite values become 0.
    pub fn set_lead_in_offset_secs(&mut self, seconds: f32) {
        self.lead_in_offset_secs = sanitize_lead_in_offset_secs(seconds);
    }

    pub fn to_dvs_config(&self) -> DvsConfig {
        DvsConfig {
            phono_eq: self.riaa,
            input_gain_db: self.input_gain_db(),
            threshold_db: self.threshold_db(),
            swap_channels: self.swap_channels,
            lead_in_seconds: self.lead_in_seconds(),
            lead_in_offset_secs: self.lead_in_offset_secs(),
        }
    }

    /// Hold time in engine frames at `sample_rate`. Exact to the millisecond at any rate.
    fn hold_frames(&self, sample_rate: u32) -> u32 {
        let milliseconds = u64::from(self.hold_ms.min(2_000));
        (milliseconds * u64::from(sample_rate) / 1_000) as u32
    }
}

// ── State machine ───────────────────────────────────────────────────────────────────────────

/// Timecode state for display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DvsMachineState {
    /// INT mode.
    #[default]
    Idle,
    /// Playing internally until timecode locks.
    Armed,
    /// Following the record.
    Locked,
    /// Signal lost while moving; still running at the last speed.
    Coasting,
    /// Signal lost; the pitch fader is in charge.
    FallbackInt,
    /// Held at zero speed: the record is at rest, or the loss policy is `Hold` or `Stop`.
    Stopped,
    Thru,
}

/// What [`DvsMachine::step`] needs to know about one audio block.
///
/// Every frame count and position is in engine-rate frames for the machine's sample rate. The
/// caller converts a deck's track-rate frames to engine frames before filling this in.
#[derive(Clone, Copy, Debug)]
pub struct DvsStepInput {
    /// Decoder output, or `None` when no new capture audio arrived for this block. A short gap
    /// keeps the last speed. A long one counts as a lost signal.
    pub block: Option<DvsBlock>,
    /// Engine frames this block will render.
    pub frames: u32,
    /// Deck playhead at the start of the block, in engine-rate frames.
    pub playhead_frames: f64,
    /// Track length in engine-rate frames, or `0` with no track loaded.
    pub track_frames: u64,
    /// Speed the deck would have without timecode: pitch fader or sync, plus nudge.
    pub internal_rate: f32,
}

/// What the deck should do for one audio block.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DvsDriveAction {
    /// Mode in effect. It is `Rel` after a jump in ABS mode.
    pub effective_mode: DvsMode,
    pub state: DvsMachineState,
    /// Pass to `Deck::set_drive`.
    pub drive: DeckDrive,
    /// Seek target in engine-rate frames; convert to the track's frames before passing it to
    /// `Deck::seek_smoothed`. Set for one block per needle drop.
    pub seek_to_frame: Option<u64>,
    /// Set on every block while `SignalLossPolicy::Stop` holds the deck.
    pub force_pause: bool,
    /// Play the input through the deck channel. The playhead stays where it is.
    pub thru_active: bool,
    /// Speed in the `FallbackInt` state, on its way to the pitch fader's speed.
    pub fallback_rate: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Armed,
    Locked,
    Coasting,
    Fallback,
    /// The record itself stopped.
    AtRest,
    /// `SignalLossPolicy::Hold`.
    Held,
    /// `SignalLossPolicy::Stop`.
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Signal {
    Good(f64),
    /// Signal present or expected, but this block's speed cannot be trusted.
    Doubtful,
    Lost,
}

/// Timecode state machine for one deck.
///
/// The machine works in engine-rate frames at its own `sample_rate`: block lengths, playheads,
/// track lengths and seek targets all use that rate. Callers convert track frames at another rate
/// on the way in and out.
#[derive(Clone, Copy, Debug)]
pub struct DvsMachine {
    /// Engine rate this instance works at.
    sample_rate: u32,
    settings: DvsDeckSettings,
    effective_mode: DvsMode,
    phase: Phase,
    /// Smoothed speed of the record, or of the deck while the record is not in charge.
    rate: f64,
    recent_speed: f64,
    recent_confidence: f32,
    doubt_frames: u32,
    /// The last block looked like a crackle, or a jump is expected.
    accept_jump: bool,
    steady: bool,
    /// Frames spent in `Coasting` or in the fallback ramp.
    phase_frames: u32,
    ramp_from: f64,
    /// ABS still has to move the playhead to the needle.
    align: bool,
    far_frames: u32,
    settle_frames: u32,
    relocks: u64,
}

impl Default for DvsMachine {
    fn default() -> Self {
        Self::new(DvsDeckSettings::default())
    }
}

impl DvsMachine {
    /// A machine at the default engine rate.
    pub fn new(settings: DvsDeckSettings) -> Self {
        Self::with_sample_rate(settings, ENGINE_RATE)
    }

    /// A machine for an engine at `sample_rate`. Frame counts and positions use engine frames.
    pub fn with_sample_rate(settings: DvsDeckSettings, sample_rate: u32) -> Self {
        let settings = settings.sanitized();
        Self {
            sample_rate: normalize_rate(sample_rate),
            settings,
            effective_mode: settings.mode,
            phase: Phase::Armed,
            rate: 0.0,
            recent_speed: 0.0,
            recent_confidence: 0.0,
            doubt_frames: 0,
            accept_jump: true,
            steady: false,
            phase_frames: 0,
            ramp_from: 0.0,
            align: true,
            far_frames: 0,
            settle_frames: 0,
            relocks: 0,
        }
    }

    /// Moves the machine to another engine rate. Running frame counters are converted so every
    /// pending duration (hold, settle, seek confirmation and drift) keeps its time in seconds.
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sample_rate = normalize_rate(sample_rate);
        if sample_rate == self.sample_rate {
            return;
        }
        let from = self.sample_rate;
        self.doubt_frames = scale_frames(self.doubt_frames, from, sample_rate);
        self.phase_frames = scale_frames(self.phase_frames, from, sample_rate);
        self.far_frames = scale_frames(self.far_frames, from, sample_rate);
        self.settle_frames = scale_frames(self.settle_frames, from, sample_rate);
        self.sample_rate = sample_rate;
    }

    /// Applies saved settings. Safe to call on every block: the mode changes only when the
    /// setting changes or the DJ picks it again, so an automatic ABS to REL switch is kept.
    pub fn configure(&mut self, settings: DvsDeckSettings) {
        let settings = settings.sanitized();
        let picked =
            settings.mode != self.settings.mode || settings.selection != self.settings.selection;
        // A new lead-in or Sticker Lock moves the track under the needle: follow it at once.
        let remapped = settings.lead_in_tenths_sec != self.settings.lead_in_tenths_sec
            || settings.lead_in_offset_secs != self.settings.lead_in_offset_secs;
        self.settings = settings;
        if picked {
            self.set_mode(settings.mode);
        }
        self.align |= remapped;
    }

    /// Selects a mode. Choosing ABS again after an automatic switch to REL returns to the needle
    /// position. Choosing ABS or REL again after a fallback or stop waits for timecode afresh.
    pub fn set_mode(&mut self, mode: DvsMode) {
        let was_timecode = self.effective_mode.is_timecode();
        self.settings.mode = mode;
        self.effective_mode = mode;
        self.align = true;
        self.far_frames = 0;
        let following = !matches!(self.phase, Phase::Fallback | Phase::Paused);
        if !(was_timecode && mode.is_timecode() && following) {
            self.enter(Phase::Armed);
        }
    }

    /// Forgets the signal history, for example after the input device changes. Keeps settings
    /// and the sample rate.
    pub fn reset(&mut self) {
        *self = Self::with_sample_rate(self.settings, self.sample_rate);
    }

    /// Call on every cue, hot cue, beat jump or loop trigger. ABS switches to REL so the needle
    /// position does not undo the jump.
    pub fn on_transport_jump(&mut self) {
        if self.effective_mode == DvsMode::Abs {
            self.effective_mode = DvsMode::Rel;
        }
    }

    pub fn settings(&self) -> &DvsDeckSettings {
        &self.settings
    }

    pub fn effective_mode(&self) -> DvsMode {
        self.effective_mode
    }

    pub fn state(&self) -> DvsMachineState {
        match self.effective_mode {
            DvsMode::Int => DvsMachineState::Idle,
            DvsMode::Thru => DvsMachineState::Thru,
            DvsMode::Abs | DvsMode::Rel => match self.phase {
                Phase::Armed => DvsMachineState::Armed,
                Phase::Locked => DvsMachineState::Locked,
                Phase::Coasting => DvsMachineState::Coasting,
                Phase::Fallback => DvsMachineState::FallbackInt,
                Phase::AtRest | Phase::Held | Phase::Paused => DvsMachineState::Stopped,
            },
        }
    }

    /// Advances one audio block.
    pub fn step(&mut self, input: &DvsStepInput) -> DvsDriveAction {
        let internal_rate = finite(f64::from(input.internal_rate));
        let mut seek_to_frame = None;
        let mut fallback_rate = None;
        let drive = match self.effective_mode {
            DvsMode::Int => DeckDrive::Internal,
            DvsMode::Thru => DeckDrive::Timecode { rate: 0.0 },
            DvsMode::Abs | DvsMode::Rel => {
                let signal = self.read_signal(input);
                self.update_phase(signal, input);
                match self.phase {
                    Phase::Armed => {
                        self.rate = internal_rate;
                        DeckDrive::Internal
                    }
                    Phase::Locked => {
                        if let Signal::Good(velocity) = signal {
                            self.follow(velocity, input.frames);
                        }
                        let (rate, seek) = self.follow_position(input);
                        seek_to_frame = seek;
                        DeckDrive::Timecode { rate }
                    }
                    Phase::Coasting => DeckDrive::Timecode { rate: self.rate },
                    Phase::Fallback => {
                        self.phase_frames = self.phase_frames.saturating_add(input.frames);
                        let ramp_frames = ((f64::from(self.sample_rate) * FALLBACK_RAMP_SECONDS)
                            .round() as u32)
                            .max(1);
                        let progress = f64::from(self.phase_frames) / f64::from(ramp_frames);
                        let drive = if progress >= 1.0 {
                            self.rate = internal_rate;
                            DeckDrive::Internal
                        } else {
                            let eased = progress * progress * (3.0 - 2.0 * progress);
                            self.rate = self.ramp_from + (internal_rate - self.ramp_from) * eased;
                            DeckDrive::Timecode { rate: self.rate }
                        };
                        fallback_rate = Some(self.rate as f32);
                        drive
                    }
                    Phase::AtRest | Phase::Held | Phase::Paused => {
                        DeckDrive::Timecode { rate: 0.0 }
                    }
                }
            }
        };
        let timecode = self.effective_mode.is_timecode();
        DvsDriveAction {
            effective_mode: self.effective_mode,
            state: self.state(),
            drive,
            seek_to_frame,
            force_pause: timecode && self.phase == Phase::Paused,
            thru_active: self.effective_mode == DvsMode::Thru,
            fallback_rate,
        }
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.phase_frames = 0;
        match phase {
            Phase::Locked => {
                self.accept_jump = true;
                self.recent_speed = 0.0;
                self.far_frames = 0;
                self.settle_frames = 0;
            }
            Phase::Fallback => self.ramp_from = self.rate,
            Phase::AtRest | Phase::Held | Phase::Paused => self.rate = 0.0,
            Phase::Armed | Phase::Coasting => {}
        }
    }

    /// Judges whether this block's speed can be used.
    fn read_signal(&mut self, input: &DvsStepInput) -> Signal {
        self.doubt_frames = self.doubt_frames.saturating_add(input.frames);
        let max_doubt_frames = (f64::from(self.sample_rate) * MAX_DOUBT_SECONDS).round() as u32;
        let expired = self.doubt_frames >= max_doubt_frames;
        let Some(block) = input.block else {
            return if expired {
                Signal::Lost
            } else {
                Signal::Doubtful
            };
        };

        let confidence = if block.confidence.is_finite() {
            block.confidence.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let kept = 1.0 - blend(input.frames, RECENT_CONFIDENCE_SECONDS, self.sample_rate) as f32;
        self.recent_confidence = confidence.max(self.recent_confidence * kept);
        let needed = if self.phase == Phase::Locked {
            KEEP_CONFIDENCE
        } else {
            LOCK_CONFIDENCE
        };
        if confidence < needed || !block.velocity.is_finite() {
            return Signal::Lost;
        }
        let dropping = confidence < self.recent_confidence * CONFIDENCE_DROP;
        if (dropping || block.discontinuity) && !expired {
            return Signal::Doubtful;
        }
        self.doubt_frames = 0;
        Signal::Good(block.velocity)
    }

    fn update_phase(&mut self, signal: Signal, input: &DvsStepInput) {
        let good = matches!(signal, Signal::Good(_));
        match self.phase {
            Phase::Armed => {
                let ready =
                    self.effective_mode == DvsMode::Rel || self.needle_seconds(input).is_some();
                if good && ready {
                    self.align = true;
                    self.enter(Phase::Locked);
                }
            }
            Phase::Locked if signal == Signal::Lost => {
                let speed = self.rate.abs();
                let at_rest = speed < STOPPED_RATE || speed < self.recent_speed * BRAKED_RATIO;
                self.enter(if at_rest {
                    Phase::AtRest
                } else {
                    Phase::Coasting
                });
            }
            Phase::Locked => {}
            Phase::Coasting | Phase::AtRest | Phase::Held if good => self.enter(Phase::Locked),
            Phase::Fallback | Phase::Paused if good && self.settings.auto_relock => {
                self.align = true;
                self.enter(Phase::Locked);
            }
            _ => {}
        }

        if self.phase == Phase::Coasting {
            if self.phase_frames >= self.settings.hold_frames(self.sample_rate) {
                self.enter(match self.settings.on_signal_loss {
                    SignalLossPolicy::FallbackInt => Phase::Fallback,
                    SignalLossPolicy::Hold => Phase::Held,
                    SignalLossPolicy::Stop => Phase::Paused,
                });
            } else {
                self.phase_frames = self.phase_frames.saturating_add(input.frames);
            }
        }
    }

    /// Moves the smoothed speed towards the measured one.
    fn follow(&mut self, velocity: f64, frames: u32) {
        let target = velocity.clamp(-RATE_LIMIT, RATE_LIMIT);
        let mut delta = target - self.rate;
        // A crackle lasts one block; a scratch is still there on the next one.
        let crackle = delta.abs() > JUMP_RATE && self.steady && !self.accept_jump;
        self.accept_jump = crackle;
        if crackle {
            delta = JUMP_STEP.copysign(delta);
        } else {
            self.steady = delta.abs() < STEADY_DELTA;
        }
        let slew = SLEW_PER_SECOND * f64::from(frames) / f64::from(self.sample_rate);
        let urgency = (delta.abs() / STEADY_DELTA).min(1.0);
        let seconds = STEADY_SECONDS + (SCRATCH_SECONDS - STEADY_SECONDS) * urgency;
        self.rate += delta.clamp(-slew, slew) * blend(frames, seconds, self.sample_rate);
        if target.abs() < 0.002 && self.rate.abs() < 0.002 {
            self.rate = 0.0;
        }
        let kept = 1.0 - blend(frames, RECENT_SPEED_SECONDS, self.sample_rate);
        self.recent_speed = self.rate.abs().max(self.recent_speed * kept);
    }

    /// Keeps an ABS deck at the needle. Returns the speed to use and any seek.
    fn follow_position(&mut self, input: &DvsStepInput) -> (f64, Option<u64>) {
        if self.effective_mode != DvsMode::Abs || input.track_frames == 0 {
            return (self.rate, None);
        }
        let Some(seconds) = self.needle_seconds(input) else {
            return (self.rate, None);
        };
        // The decoder reports exactly zero throughout the lead-in. Wait at the start of the
        // track instead of playing ahead and being pulled back.
        let rate = if seconds <= 0.0 { 0.0 } else { self.rate };
        if self.settle_frames > 0 {
            self.settle_frames = self.settle_frames.saturating_sub(input.frames);
            return (rate, None);
        }

        let end = input.track_frames as f64;
        let rate_frames = f64::from(self.sample_rate);
        let seek_ramp = seek_ramp_frames(self.sample_rate);
        let needle = (seconds * rate_frames).clamp(0.0, end);
        let error = needle - finite(input.playhead_frames);
        let relocks = input.block.map_or(self.relocks, |block| block.relocks);
        let needle_dropped = relocks != self.relocks;
        self.relocks = relocks;

        let far = error.abs()
            > rate_frames * SEEK_SECONDS + rate_frames * SEEK_SECONDS_PER_RATE * self.rate.abs();
        let seek = if self.align {
            error.abs() > rate_frames * ALIGN_SECONDS
        } else {
            let confirm_frames = (rate_frames * SEEK_CONFIRM_SECONDS).round() as u32;
            far && (needle_dropped || self.far_frames >= confirm_frames)
        };
        self.align = false;
        if seek {
            self.far_frames = 0;
            self.settle_frames = seek_ramp.saturating_mul(4).saturating_sub(input.frames);
            // The deck jumps half way through its crossfade, so aim for where the needle will be.
            let target = needle + rate * f64::from(seek_ramp);
            return (rate, Some(target.clamp(0.0, end).round() as u64));
        }
        if far {
            self.far_frames = self.far_frames.saturating_add(input.frames);
            return (rate, None);
        }
        self.far_frames = 0;

        // Scaling the limit by speed keeps a stopped record perfectly still.
        let excess = (error.abs() - rate_frames * DRIFT_DEADBAND_SECONDS).max(0.0);
        let limit = DRIFT_TRIM_LIMIT * rate.abs().min(1.0);
        let trim = (excess / (DRIFT_SECONDS * rate_frames)).min(limit);
        (rate + trim.copysign(error), None)
    }

    /// Needle position, once the decoder is sure of it. ABS subtracts the Sticker Lock offset so
    /// the anchored record position plays the start of the track; REL ignores position entirely.
    fn needle_seconds(&self, input: &DvsStepInput) -> Option<f64> {
        let block = input.block?;
        if block.lock != LockState::Locked {
            return None;
        }
        let sticker = if self.effective_mode == DvsMode::Abs {
            f64::from(self.settings.lead_in_offset_secs())
        } else {
            0.0
        };
        if let Some(raw) = block
            .raw_position_seconds
            .filter(|seconds| seconds.is_finite())
        {
            let lead_in = f64::from(self.settings.lead_in_seconds());
            return Some((raw - lead_in - sticker).max(0.0));
        }
        block
            .position_seconds
            .filter(|seconds| seconds.is_finite())
            .map(|seconds| (seconds - sticker).max(0.0))
    }
}

/// Share of the way a one-pole filter moves in `frames` at `sample_rate`.
fn blend(frames: u32, seconds: f64, sample_rate: u32) -> f64 {
    1.0 - (-f64::from(frames) / (seconds * f64::from(sample_rate))).exp()
}

fn finite(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

fn normalize_rate(sample_rate: u32) -> u32 {
    if sample_rate == 0 {
        ENGINE_RATE
    } else {
        sample_rate
    }
}

/// Converts a frame count from one engine rate to another, keeping its duration in seconds.
fn scale_frames(frames: u32, from: u32, to: u32) -> u32 {
    if frames == 0 || from == 0 || from == to {
        return frames;
    }
    (f64::from(frames) * f64::from(to) / f64::from(from)).round() as u32
}

// ── Calibration ─────────────────────────────────────────────────────────────────────────────

/// Calibration runs for this many seconds at the calibrator's sample rate.
const CALIBRATION_SECONDS: u32 = 2;
const CALIBRATION_TIMEOUT_SECONDS: u32 = 5;
/// Per-channel RMS level that calibration aims for.
const CALIBRATION_LEVEL_DB: f32 = -12.0;
/// Distance from the calibrated level down to the signal threshold.
const CALIBRATION_MARGIN_DB: f32 = 30.0;
const CALIBRATION_MIN_LEVEL_DB: f32 = -70.0;

/// Progress of a calibration run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum DvsCalibrationState {
    #[default]
    Idle,
    Measuring {
        elapsed_frames: u32,
        target_frames: u32,
        /// Loudest level per channel in dBFS RMS.
        peak_l: f32,
        peak_r: f32,
        /// Sum of the phase error in radians, weighted by frames.
        phase_err_sum: f64,
        /// Frames that held a usable carrier.
        samples: u32,
    },
    Complete {
        recommended_gain_db: f32,
        recommended_threshold_db: f32,
        phase_error_deg: f32,
        /// Mean carrier confidence, `0.0..=1.0`.
        signal_quality: f32,
    },
    /// No steady timecode carrier was found.
    Failed,
}

/// Measures a playing timecode record and recommends input gain and threshold.
///
/// Like [`DvsMachine`], frame counts are engine-rate frames at this instance's `sample_rate`.
#[derive(Clone, Copy, Debug)]
pub struct DvsCalibrator {
    sample_rate: u32,
    state: DvsCalibrationState,
    applied_gain_db: f32,
    confidence_sum: f64,
    /// Frames since the last decoded block of a running measurement.
    silent_frames: u32,
}

impl Default for DvsCalibrator {
    fn default() -> Self {
        Self::with_sample_rate(ENGINE_RATE)
    }
}

impl DvsCalibrator {
    /// A calibrator at the default engine rate.
    pub fn new() -> Self {
        Self::default()
    }

    /// A calibrator for an engine at `sample_rate`.
    pub fn with_sample_rate(sample_rate: u32) -> Self {
        Self {
            sample_rate: normalize_rate(sample_rate),
            state: DvsCalibrationState::default(),
            applied_gain_db: 0.0,
            confidence_sum: 0.0,
            silent_frames: 0,
        }
    }

    /// Moves the calibrator to another engine rate, converting a running measurement's frame
    /// counters so its two-second duration stays the same in seconds.
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sample_rate = normalize_rate(sample_rate);
        if sample_rate == self.sample_rate {
            return;
        }
        if let DvsCalibrationState::Measuring {
            elapsed_frames,
            target_frames,
            phase_err_sum,
            samples,
            ..
        } = &mut self.state
        {
            let from = self.sample_rate;
            let scale = f64::from(sample_rate) / f64::from(from);
            *elapsed_frames = scale_frames(*elapsed_frames, from, sample_rate);
            *target_frames = scale_frames(*target_frames, from, sample_rate);
            *samples = scale_frames(*samples, from, sample_rate);
            // These two are sums weighted by frames, so scaling them keeps the same averages.
            *phase_err_sum *= scale;
            self.confidence_sum *= scale;
            self.silent_frames = scale_frames(self.silent_frames, from, sample_rate);
        }
        self.sample_rate = sample_rate;
    }

    pub fn state(&self) -> DvsCalibrationState {
        self.state
    }

    pub fn is_measuring(&self) -> bool {
        matches!(self.state, DvsCalibrationState::Measuring { .. })
    }

    /// Starts a two-second measurement of a decoder running at 0 dB input gain.
    pub fn start(&mut self) {
        self.start_with_gain(0.0);
    }

    /// Starts a measurement while the decoder already applies `gain_db`. Measured levels include
    /// that gain, so the recommendation is wrong without it.
    pub fn start_with_gain(&mut self, gain_db: f32) {
        self.applied_gain_db = if gain_db.is_finite() { gain_db } else { 0.0 };
        self.confidence_sum = 0.0;
        self.silent_frames = 0;
        self.state = DvsCalibrationState::Measuring {
            elapsed_frames: 0,
            target_frames: self.sample_rate.saturating_mul(CALIBRATION_SECONDS),
            peak_l: f32::NEG_INFINITY,
            peak_r: f32::NEG_INFINITY,
            phase_err_sum: 0.0,
            samples: 0,
        };
    }

    /// Abandons a running measurement. A finished result stays readable.
    pub fn cancel(&mut self) {
        if self.is_measuring() {
            self.state = DvsCalibrationState::Idle;
        }
    }

    /// Clears any measurement or result. Keeps the sample rate.
    pub fn reset(&mut self) {
        *self = Self::with_sample_rate(self.sample_rate);
    }

    /// Counts `frames` of output time that brought no decoded block. A running measurement fails
    /// after five seconds of them, so it cannot wait forever for a missing input.
    pub fn wait(&mut self, frames: u32) {
        if !self.is_measuring() {
            return;
        }
        self.silent_frames = self.silent_frames.saturating_add(frames);
        if self.silent_frames >= self.sample_rate.saturating_mul(CALIBRATION_TIMEOUT_SECONDS) {
            self.state = DvsCalibrationState::Failed;
        }
    }

    /// Adds one decoded block covering `frames`. Does nothing unless a measurement is running.
    pub fn feed(&mut self, block: &DvsBlock, frames: u32) {
        let DvsCalibrationState::Measuring {
            elapsed_frames,
            target_frames,
            peak_l,
            peak_r,
            phase_err_sum,
            samples,
        } = &mut self.state
        else {
            return;
        };
        self.silent_frames = 0;
        *elapsed_frames = elapsed_frames.saturating_add(frames);
        let [left, right] = block.level_db;
        let usable = block.confidence >= KEEP_CONFIDENCE
            && block.phase_error.is_finite()
            && left.is_finite()
            && right.is_finite();
        if usable {
            *peak_l = peak_l.max(left);
            *peak_r = peak_r.max(right);
            *phase_err_sum += f64::from(block.phase_error.abs()) * f64::from(frames);
            *samples = samples.saturating_add(frames);
            self.confidence_sum += f64::from(block.confidence.min(1.0)) * f64::from(frames);
        }
        if *elapsed_frames < *target_frames {
            return;
        }

        let level = peak_l.max(*peak_r);
        self.state = if *samples < *elapsed_frames / 2 || level < CALIBRATION_MIN_LEVEL_DB {
            DvsCalibrationState::Failed
        } else {
            let gain = (self.applied_gain_db + CALIBRATION_LEVEL_DB - level).clamp(-24.0, 48.0);
            let calibrated_level = level - self.applied_gain_db + gain;
            DvsCalibrationState::Complete {
                recommended_gain_db: gain,
                recommended_threshold_db: (calibrated_level - CALIBRATION_MARGIN_DB)
                    .clamp(-72.0, -12.0),
                phase_error_deg: (*phase_err_sum / f64::from(*samples)).to_degrees() as f32,
                signal_quality: (self.confidence_sum / f64::from(*elapsed_frames)) as f32,
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::deck::Deck;
    use crate::audio::dvs::{DvsDecoder, LfsrTable};
    use crate::audio::track::Track;
    use std::sync::Arc;

    const FRAMES: u32 = 256;
    const RATE: f64 = ENGINE_RATE as f64;

    fn settings(mode: DvsMode) -> DvsDeckSettings {
        DvsDeckSettings {
            mode,
            ..DvsDeckSettings::default()
        }
    }

    fn block(velocity: f64, seconds: Option<f64>) -> DvsBlock {
        DvsBlock {
            velocity,
            position_seconds: seconds,
            lock: LockState::Locked,
            confidence: 1.0,
            ..DvsBlock::default()
        }
    }

    /// A machine and a real deck wired together the way the engine does it.
    struct Rig {
        machine: DvsMachine,
        deck: Deck,
        track: Track,
        internal_rate: f32,
        rate: u32,
    }

    impl Rig {
        fn new(settings: DvsDeckSettings) -> Self {
            Self::with_rate(settings, ENGINE_RATE)
        }

        fn with_rate(settings: DvsDeckSettings, rate: u32) -> Self {
            let samples = vec![0.25; rate as usize * 60];
            Self {
                machine: DvsMachine::with_sample_rate(settings, rate),
                deck: Deck::with_sample_rate(rate),
                track: Track::from_pcm_at("dc", rate, rate, 2, &samples).unwrap(),
                internal_rate: 1.0,
                rate,
            }
        }

        fn step_frames(&mut self, block: Option<DvsBlock>, frames: u32) -> DvsDriveAction {
            let action = self.machine.step(&DvsStepInput {
                block,
                frames,
                playhead_frames: self.deck.position(),
                track_frames: self.track.frames(),
                internal_rate: self.internal_rate,
            });
            self.deck.set_drive(action.drive);
            if let Some(frame) = action.seek_to_frame {
                self.deck.seek_smoothed(frame);
            }
            for _ in 0..frames {
                let _ = self.deck.next_sample(&self.track);
            }
            action
        }

        fn step(&mut self, block: Option<DvsBlock>) -> DvsDriveAction {
            self.step_frames(block, FRAMES)
        }

        fn run(&mut self, block: DvsBlock, seconds: f64) -> DvsDriveAction {
            let mut action = DvsDriveAction::default();
            for _ in 0..(seconds * f64::from(self.rate) / f64::from(FRAMES)).ceil() as usize {
                action = self.step(Some(block));
            }
            action
        }
    }

    fn rate(action: DvsDriveAction) -> f64 {
        match action.drive {
            DeckDrive::Timecode { rate } => rate,
            DeckDrive::Internal => panic!("deck is on internal drive: {action:?}"),
        }
    }

    #[test]
    fn abs_rel_position_following() {
        {
            // Abs seeks once to the needle then corrects drift without seeking.
            for frames in [64, 256, 2_048] {
                let mut rig = Rig::new(settings(DvsMode::Abs));
                let armed = rig.step_frames(Some(block(1.0, None)), frames);
                assert_eq!(armed.state, DvsMachineState::Armed);
                assert_eq!(armed.drive, DeckDrive::Internal);

                // The record runs 0.2% fast against its own velocity reading, so it drifts.
                let mut needle = 5.0;
                let mut seeks = 0;
                for _ in 0..(10.0 * RATE) as u32 / frames {
                    let action = rig.step_frames(Some(block(1.0, Some(needle))), frames);
                    assert_eq!(action.state, DvsMachineState::Locked);
                    assert!((0.97..=1.03).contains(&rate(action)), "{action:?}");
                    seeks += u32::from(action.seek_to_frame.is_some());
                    needle += f64::from(frames) / RATE * 1.002;
                }
                assert_eq!(seeks, 1, "{frames}-frame blocks");
                let error = needle - rig.deck.position() / RATE;
                assert!(error.abs() < 0.005, "{frames}-frame blocks: {error}");
            }
        }
        {
            // Abs follows a needle drop but not a single bad position.
            let mut rig = Rig::new(settings(DvsMode::Abs));
            let mut needle = 5.0;
            let mut step = |rig: &mut Rig, offset: f64| {
                let action = rig.step(Some(block(1.0, Some(needle + offset))));
                needle += f64::from(FRAMES) / RATE;
                action
            };
            for _ in 0..200 {
                step(&mut rig, 0.0);
            }
            assert_eq!(step(&mut rig, 9.0).seek_to_frame, None);
            assert_eq!(step(&mut rig, 0.0).seek_to_frame, None);
            let seeks = (0..50)
                .filter(|_| step(&mut rig, 9.0).seek_to_frame.is_some())
                .count();
            assert_eq!(seeks, 1);
            assert!((rig.deck.position() / RATE - needle - 9.0).abs() < 0.01);

            // Lead-in holds the deck at the start. Beyond the end the seek stops at the track length.
            let mut rig = Rig::new(settings(DvsMode::Abs));
            rig.run(block(1.0, Some(0.0)), 2.0);
            assert!(rig.deck.position() < 0.01 * RATE, "{}", rig.deck.position());
            let mut rig = Rig::new(settings(DvsMode::Abs));
            let action = rig.step(Some(block(1.0, Some(500.0))));
            assert_eq!(action.seek_to_frame, Some(rig.track.frames()));
        }
        {
            // A jump in abs switches to rel until abs is chosen again.
            let mut rig = Rig::new(settings(DvsMode::Abs));
            rig.run(block(0.0, Some(5.0)), 0.2);
            rig.machine.on_transport_jump();
            rig.deck.set_position(20 * u64::from(ENGINE_RATE));
            for _ in 0..100 {
                rig.machine.configure(settings(DvsMode::Abs));
                let action = rig.step(Some(block(0.0, Some(5.0))));
                assert_eq!(action.effective_mode, DvsMode::Rel);
                assert_eq!(action.seek_to_frame, None);
            }
            assert!((rig.deck.position() / RATE - 20.0).abs() < 0.01);

            let mut picked = settings(DvsMode::Abs);
            picked.select_mode(DvsMode::Abs);
            rig.machine.configure(picked);
            let action = rig.step(Some(block(0.0, Some(5.0))));
            assert_eq!(action.state, DvsMachineState::Locked);
            assert_eq!(action.seek_to_frame, Some(5 * u64::from(ENGINE_RATE)));
        }
        {
            // Sticker lock anchors abs and leaves rel unaffected.
            // Raw record position 25 s with a 10 s Sticker Lock plays from 15 s.
            let mut rig = Rig::new(DvsDeckSettings {
                mode: DvsMode::Abs,
                lead_in_offset_secs: 10.0,
                ..DvsDeckSettings::default()
            });
            let action = rig.step(Some(block(0.0, Some(25.0))));
            assert_eq!(action.state, DvsMachineState::Locked);
            assert_eq!(action.seek_to_frame, Some(15 * u64::from(ENGINE_RATE)));

            // The raw position wins when the decoder supplies both raw and offset positions.
            let mut rig = Rig::new(DvsDeckSettings {
                mode: DvsMode::Abs,
                lead_in_offset_secs: 10.0,
                ..DvsDeckSettings::default()
            });
            let mut decoded = block(0.0, Some(5.0));
            decoded.raw_position_seconds = Some(25.0);
            let action = rig.step(Some(decoded));
            assert_eq!(action.seek_to_frame, Some(15 * u64::from(ENGINE_RATE)));

            // A needle behind the sticker resolves to the start of the track and pulls back to 0.
            let mut rig = Rig::new(DvsDeckSettings {
                mode: DvsMode::Abs,
                lead_in_offset_secs: 30.0,
                ..DvsDeckSettings::default()
            });
            rig.deck.set_position(5 * u64::from(ENGINE_RATE));
            let action = rig.step(Some(block(0.0, Some(12.0))));
            assert_eq!(action.seek_to_frame, Some(0));
            assert_eq!(rate(action), 0.0);

            // REL follows the same speed and never seeks because of the offset.
            let mut rig = Rig::new(DvsDeckSettings {
                mode: DvsMode::Rel,
                lead_in_offset_secs: 10.0,
                ..DvsDeckSettings::default()
            });
            let mut action = DvsDriveAction::default();
            for _ in 0..100 {
                action = rig.step(Some(block(1.0, Some(25.0))));
                assert_eq!(action.effective_mode, DvsMode::Rel);
                assert_eq!(action.state, DvsMachineState::Locked);
                assert_eq!(action.seek_to_frame, None);
            }
            assert!((rate(action) - 1.0).abs() < 0.01);
        }
        {
            // Thru and int ignore timecode.
            let mut rig = Rig::new(settings(DvsMode::Rel));
            rig.run(block(1.0, None), 0.2);
            rig.machine.set_mode(DvsMode::Thru);
            rig.step(Some(block(1.0, None)));
            rig.run(block(1.0, None), 0.1);
            let parked = rig.deck.position();
            let action = rig.run(block(1.0, None), 0.2);
            assert!(action.thru_active && action.state == DvsMachineState::Thru);
            assert_eq!(rig.deck.position(), parked);
            rig.machine.set_mode(DvsMode::Int);
            let action = rig.step(Some(block(1.0, None)));
            assert_eq!(action.drive, DeckDrive::Internal);
            assert_eq!(action.state, DvsMachineState::Idle);
        }
    }

    #[test]
    fn signal_loss_policies_and_hand_stops() {
        {
            // Each loss policy applies after the hold time and relocks.
            for (policy, state) in [
                (SignalLossPolicy::FallbackInt, DvsMachineState::FallbackInt),
                (SignalLossPolicy::Hold, DvsMachineState::Stopped),
                (SignalLossPolicy::Stop, DvsMachineState::Stopped),
            ] {
                for auto_relock in [true, false] {
                    let mut rig = Rig::new(DvsDeckSettings {
                        on_signal_loss: policy,
                        auto_relock,
                        ..settings(DvsMode::Rel)
                    });
                    rig.internal_rate = 1.08;
                    rig.run(block(0.9, None), 0.5);

                    let lost = DvsBlock::default();
                    let mut coasted = 0;
                    let mut last = rate(rig.step(Some(lost)));
                    assert_eq!(rig.machine.state(), DvsMachineState::Coasting);
                    let mut action = rig.step(Some(lost));
                    while action.state == DvsMachineState::Coasting {
                        assert!((rate(action) - 0.9).abs() < 0.001);
                        coasted += FRAMES;
                        action = rig.step(Some(lost));
                    }
                    let hold = ENGINE_RATE * 3 / 10;
                    assert!(coasted.abs_diff(hold) <= FRAMES * 2, "{coasted}");
                    assert_eq!(action.state, state);
                    assert_eq!(action.force_pause, policy == SignalLossPolicy::Stop);

                    if policy == SignalLossPolicy::FallbackInt {
                        while let DeckDrive::Timecode { rate } = action.drive {
                            assert!((rate - last).abs() < 0.01, "ramp step {last} to {rate}");
                            assert_eq!(action.fallback_rate, Some(rate as f32));
                            last = rate;
                            action = rig.step(Some(lost));
                        }
                        assert!((last - 1.08).abs() < 0.01);
                        assert_eq!(action.fallback_rate, Some(1.08));
                    } else {
                        assert_eq!(rate(action), 0.0);
                    }

                    let action = rig.run(block(0.9, None), 0.1);
                    let relocks = auto_relock || policy == SignalLossPolicy::Hold;
                    assert_eq!(action.state == DvsMachineState::Locked, relocks);
                    assert_eq!(
                        action.force_pause,
                        !relocks && action.fallback_rate.is_none()
                    );
                }
            }
        }
        {
            // Missing blocks are ridden out and then count as signal loss.
            let mut rig = Rig::new(settings(DvsMode::Rel));
            rig.run(block(1.0, None), 0.5);
            for _ in 0..4 {
                let action = rig.step(None);
                assert_eq!(action.state, DvsMachineState::Locked);
                assert!((rate(action) - 1.0).abs() < 0.001);
            }
            for _ in 0..10 {
                rig.step(None);
            }
            assert_eq!(rig.machine.state(), DvsMachineState::Coasting);
        }
        {
            // Runs the real decoder on a carrier whose level follows its speed, as a cartridge's does.
            let format = TimecodeId::SeratoVinylA.format();
            let table = LfsrTable::generate(&format);
            for frames in [64_usize, 256, 1_024] {
                for (lift, level) in [(true, 0.5), (false, 0.5), (false, 0.05)] {
                    let mut decoder = DvsDecoder::new(ENGINE_RATE, &format, Arc::clone(&table));
                    let mut rig = Rig::new(settings(DvsMode::Rel));
                    let mut phase = 0.0_f64;
                    let mut time = 0.0_f64;
                    let mut audio = vec![0.0_f32; frames * 2];
                    let mut coasted = false;
                    while time < 1.5 {
                        for frame in audio.as_chunks_mut::<2>().0 {
                            let speed = if time < 0.5 || lift {
                                1.0
                            } else {
                                // Stopped by hand in 60 ms.
                                (1.0 - (time - 0.5) / 0.06).max(0.0)
                            };
                            let gain = if lift && time > 0.5 {
                                0.0
                            } else {
                                level * speed
                            };
                            phase += std::f64::consts::TAU * 1_000.0 * speed / RATE;
                            *frame = [(phase.cos() * gain) as f32, (phase.sin() * gain) as f32];
                            time += 1.0 / RATE;
                        }
                        let decoded = decoder.process(&audio);
                        let action = rig.step_frames(Some(decoded), frames as u32);
                        if action.state == DvsMachineState::Coasting {
                            coasted = true;
                            assert!((rate(action) - 1.0).abs() < 0.06, "{action:?}");
                        }
                    }
                    let context = format!("lift {lift}, level {level}, {frames}-frame blocks");
                    assert_eq!(coasted, lift, "{context}");
                    let expected = if lift {
                        DvsMachineState::FallbackInt
                    } else {
                        DvsMachineState::Stopped
                    };
                    assert_eq!(rig.machine.state(), expected, "{context}");
                }
            }
        }
    }

    #[test]
    fn calibration_settings_and_crackle_are_bounded() {
        {
            // Calibration allows for gain already applied and rejects silence.
            let mut measured = block(1.0, None);
            measured.level_db = [-30.0, -31.0];
            measured.phase_error = 0.1;
            let mut calibrator = DvsCalibrator::new();
            for (gain, expected) in [(0.0, 18.0), (6.0, 24.0)] {
                calibrator.start_with_gain(gain);
                while calibrator.is_measuring() {
                    calibrator.feed(&measured, 512);
                }
                let DvsCalibrationState::Complete {
                    recommended_gain_db,
                    recommended_threshold_db,
                    phase_error_deg,
                    signal_quality,
                } = calibrator.state()
                else {
                    panic!("{:?}", calibrator.state());
                };
                assert!((recommended_gain_db - expected).abs() < 0.01);
                assert!((recommended_threshold_db + 42.0).abs() < 0.01);
                assert!((phase_error_deg - 5.73).abs() < 0.01);
                assert!((signal_quality - 1.0).abs() < 0.01);
            }

            calibrator.start();
            while calibrator.is_measuring() {
                calibrator.feed(&DvsBlock::default(), 512);
            }
            assert_eq!(calibrator.state(), DvsCalibrationState::Failed);
            // With no decoded block at all, the run fails instead of staying at 0%.
            calibrator.start();
            calibrator.wait(ENGINE_RATE * 4);
            assert!(calibrator.is_measuring());
            calibrator.wait(ENGINE_RATE);
            assert_eq!(calibrator.state(), DvsCalibrationState::Failed);
            calibrator.start();
            calibrator.cancel();
            assert_eq!(calibrator.state(), DvsCalibrationState::Idle);
        }
        {
            // Hand edited settings stay in range.
            let settings: DvsDeckSettings = serde_json::from_str(
            r#"{"mode":"thru","format":"traktor_mk2","riaa":"riaa","on_signal_loss":"fallback_int",
                "input_gain_tenths_db":32000,"threshold_tenths_db":0,"lead_in_tenths_sec":60000,
                "hold_ms":60000,"lead_in_offset_secs":9999.0}"#,
        )
        .unwrap();
            let config = settings.to_dvs_config();
            assert_eq!(config.input_gain_db, 48.0);
            assert_eq!(config.threshold_db, -12.0);
            assert_eq!(config.lead_in_seconds, 120.0);
            assert_eq!(config.lead_in_offset_secs, 3_600.0);
            assert_eq!(settings.hold_frames(ENGINE_RATE), ENGINE_RATE * 2);
            assert_eq!(settings.hold_frames(44_100), 88_200);
            assert_eq!(
                DvsDeckSettings::default().to_dvs_config(),
                DvsConfig::default()
            );

            // Sticker Lock offsets clamp cleanly: negative, NaN, infinite and oversized values.
            let mut offset = DvsDeckSettings::default();
            assert_eq!(offset.lead_in_offset_secs, 0.0);
            for (input, expected) in [
                (-12.0, 0.0),
                (f32::NAN, 0.0),
                (f32::INFINITY, 0.0),
                (f32::NEG_INFINITY, 0.0),
                (12.5, 12.5),
                (3_600.0, 3_600.0),
                (99_999.0, 3_600.0),
                (f32::MAX, 3_600.0),
            ] {
                offset.set_lead_in_offset_secs(input);
                assert_eq!(offset.lead_in_offset_secs, expected, "{input}");
                assert_eq!(offset.lead_in_offset_secs(), expected, "{input}");
                assert_eq!(offset.sanitized().lead_in_offset_secs, expected, "{input}");
                assert_eq!(
                    offset.to_dvs_config().lead_in_offset_secs,
                    expected,
                    "{input}"
                );
            }
            let hand_written = DvsDeckSettings {
                lead_in_offset_secs: f32::NAN,
                ..DvsDeckSettings::default()
            };
            assert_eq!(hand_written.sanitized().lead_in_offset_secs, 0.0);
            // Older settings files without the field load as zero.
            let legacy: DvsDeckSettings = serde_json::from_str(r#"{"mode":"abs"}"#).unwrap();
            assert_eq!(legacy.lead_in_offset_secs, 0.0);
        }
        {
            // Crackle is limited while a scratch is followed quickly.
            for frames in [64, 512] {
                let mut rig = Rig::new(settings(DvsMode::Rel));
                for _ in 0..200 {
                    rig.step_frames(Some(block(1.0, None)), frames);
                }
                for spike in [-3.0, 5.0] {
                    let action = rig.step_frames(Some(block(spike, None)), frames);
                    assert!((rate(action) - 1.0).abs() <= 0.16, "{action:?}");
                    for _ in 0..200 {
                        rig.step_frames(Some(block(1.0, None)), frames);
                    }
                }
                let mut elapsed = 0;
                while rate(rig.step_frames(Some(block(-3.0, None)), frames)) > -2.8 {
                    elapsed += frames;
                }
                assert!(elapsed <= ENGINE_RATE / 50, "{elapsed} frames to reverse");
            }
            // Broken input never escapes.
            let mut rig = Rig::new(settings(DvsMode::Abs));
            for value in [f64::NAN, f64::INFINITY, -1.0e30, 1.0e30] {
                for _ in 0..20 {
                    let action = rig.step(Some(block(value, Some(value))));
                    if let DeckDrive::Timecode { rate } = action.drive {
                        assert!(rate.abs() <= RATE_LIMIT * 1.01, "{rate}");
                    }
                    assert!(rig.deck.position().is_finite());
                }
            }
        }
    }

    #[test]
    fn timing_in_seconds_survives_rate_changes() {
        {
            // Timing in seconds is the same at both engine rates.
            const BLOCK: u32 = 16;
            let mut hold_times = Vec::new();
            let mut seek_times = Vec::new();
            let mut drift_trims = Vec::new();
            for engine_rate in [44_100u32, 48_000] {
                let rate_f64 = f64::from(engine_rate);

                // Hold time after the signal is lost.
                let mut rig = Rig::with_rate(
                    DvsDeckSettings {
                        mode: DvsMode::Rel,
                        on_signal_loss: SignalLossPolicy::Hold,
                        ..DvsDeckSettings::default()
                    },
                    engine_rate,
                );
                for _ in 0..30 {
                    rig.step_frames(Some(block(0.9, None)), BLOCK);
                }
                let lost = DvsBlock::default();
                let action = rig.step_frames(Some(lost), BLOCK);
                assert_eq!(action.state, DvsMachineState::Coasting);
                let mut coasted = 0u32;
                loop {
                    let action = rig.step_frames(Some(lost), BLOCK);
                    if action.state != DvsMachineState::Coasting {
                        assert_eq!(action.state, DvsMachineState::Stopped);
                        break;
                    }
                    coasted += BLOCK;
                    assert!(coasted < engine_rate * 2);
                }
                hold_times.push(f64::from(coasted) / rate_f64);

                // Time from a needle jump until the machine asks for a seek.
                let mut rig = Rig::with_rate(settings(DvsMode::Abs), engine_rate);
                let mut needle = 5.0;
                for _ in 0..((0.1 * rate_f64) as u32 / BLOCK + 2) {
                    rig.step_frames(Some(block(1.0, Some(needle))), BLOCK);
                    needle += f64::from(BLOCK) / rate_f64;
                }
                needle += 9.0;
                let mut waited = 0u32;
                loop {
                    let action = rig.step_frames(Some(block(1.0, Some(needle))), BLOCK);
                    needle += f64::from(BLOCK) / rate_f64;
                    if action.seek_to_frame.is_some() {
                        break;
                    }
                    waited += BLOCK;
                    assert!(
                        waited < engine_rate / 10,
                        "no seek after jump at {engine_rate}"
                    );
                }
                seek_times.push(f64::from(waited) / rate_f64);

                // Drift trim for the same 3 ms lag in seconds.
                let mut rig = Rig::with_rate(settings(DvsMode::Abs), engine_rate);
                let mut needle = 5.0;
                for _ in 0..((0.1 * rate_f64) as u32 / BLOCK + 2) {
                    rig.step_frames(Some(block(1.0, Some(needle))), BLOCK);
                    needle += f64::from(BLOCK) / rate_f64;
                }
                let behind = ((needle - 0.003) * rate_f64).round().max(0.0) as u64;
                rig.deck.set_position(behind);
                let action = rig.step_frames(Some(block(1.0, Some(needle))), BLOCK);
                drift_trims.push(rate(action) - 1.0);
            }

            for time in &hold_times {
                assert!((time - 0.3).abs() < 0.001, "hold time {time}");
            }
            assert!(
                (hold_times[0] - hold_times[1]).abs() < 0.001,
                "{hold_times:?}"
            );
            for time in &seek_times {
                assert!((time - 0.005).abs() < 0.001, "seek confirmation {time}");
            }
            assert!(
                (seek_times[0] - seek_times[1]).abs() < 0.001,
                "{seek_times:?}"
            );
            for trim in &drift_trims {
                assert!((trim - 0.006).abs() < 0.0005, "drift trim {trim}");
            }
            assert!(
                (drift_trims[0] - drift_trims[1]).abs() < 0.0005,
                "{drift_trims:?}"
            );
        }
        {
            // Set sample rate converts running frame counters.
            let mut machine = DvsMachine::with_sample_rate(
                DvsDeckSettings {
                    mode: DvsMode::Rel,
                    on_signal_loss: SignalLossPolicy::Hold,
                    ..DvsDeckSettings::default()
                },
                48_000,
            );
            let good = DvsStepInput {
                block: Some(block(0.9, None)),
                frames: 64,
                playhead_frames: 0.0,
                track_frames: 0,
                internal_rate: 1.0,
            };
            assert_eq!(machine.step(&good).state, DvsMachineState::Locked);
            let lost = DvsStepInput {
                block: Some(DvsBlock::default()),
                ..good
            };
            assert_eq!(machine.step(&lost).state, DvsMachineState::Coasting);
            // 113 blocks of 64 frames at 48 kHz: 150.67 ms into the 300 ms hold.
            for _ in 0..112 {
                assert_eq!(machine.step(&lost).state, DvsMachineState::Coasting);
            }
            let before = 113.0 * 64.0 / 48_000.0;
            machine.set_sample_rate(44_100);
            let mut coasted = 0u32;
            loop {
                let action = machine.step(&lost);
                if action.state != DvsMachineState::Coasting {
                    assert_eq!(action.state, DvsMachineState::Stopped);
                    break;
                }
                coasted += 64;
                assert!(coasted < 44_100);
            }
            let total = before + f64::from(coasted) / 44_100.0;
            assert!(
                (total - 0.3).abs() < 0.001,
                "hold after rate change {total}"
            );

            // A running calibration keeps its two-second duration too.
            let mut measured = block(1.0, None);
            measured.level_db = [-30.0, -31.0];
            measured.phase_error = 0.1;
            let mut calibrator = DvsCalibrator::with_sample_rate(48_000);
            calibrator.start();
            for _ in 0..40 {
                calibrator.feed(&measured, 480);
            }
            calibrator.set_sample_rate(44_100);
            let DvsCalibrationState::Measuring {
                elapsed_frames,
                target_frames,
                ..
            } = calibrator.state()
            else {
                panic!("{:?}", calibrator.state());
            };
            assert_eq!(target_frames, 88_200);
            assert_eq!(elapsed_frames, 17_640);
            for _ in 0..147 {
                calibrator.feed(&measured, 480);
            }
            assert!(matches!(
                calibrator.state(),
                DvsCalibrationState::Complete { .. }
            ));
        }
    }
}
