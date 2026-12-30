//! DVS decoding and hardware THRU for both decks.
//!
//! [`DvsDeckSlot`] lives inside the output callback. It drains a deck's raw [`DvsCapture`] ring,
//! runs the timecode decoder and, in THRU mode, renders the same samples for the deck's channel
//! strip through [`ThruProcessor`]. [`DvsBusControl`] is the control-side half.
//!
//! Everything that owns heap memory is built by the control side, arrives through a bounded
//! command ring and leaves through a bounded retire ring. The callback never locks, allocates or
//! frees.
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use slktr_core::audio::dvs::{
    DEFAULT_SCOPE_CAPACITY, DcBlocker, DvsBlock, DvsCalibrationState, DvsCalibrator, DvsConfig,
    DvsDeckSettings, DvsDecoder, DvsDriveAction, DvsMachine, DvsMachineState, DvsMode,
    DvsStepInput, DvsTelemetryBus, LfsrTable, RiaaEq, TimecodeFormat, TimecodeId,
    sanitize_lead_in_offset_secs, scope_ring,
};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use super::cpal_input::DvsCapture;
use super::track::ENGINE_RATE;

pub(crate) const DVS_DECKS: usize = 2;

const COMMAND_SLOTS: usize = 32;
/// One command replaces at most this many resources.
const MAX_RETIRED_PER_COMMAND: usize = 2;
/// Room for every queued command plus everything attached, so teardown can hand all of it back.
const RETIRE_SLOTS: usize = COMMAND_SLOTS * MAX_RETIRED_PER_COMMAND + 4;
/// Longer captures are processed in slices of this many frames.
const SCRATCH_FRAMES: usize = 4_096;
/// Time without any capture before the decoder is fed silence.
const STARVED_MS: usize = 150;
/// Level reported when nothing is attached.
const SILENCE_DB: f32 = -96.0;

/// Length of the fade that hides every jump in the THRU signal.
const FADE_FRAMES: u32 = 16;
const MIN_CUSHION_MS: usize = 2;
const MAX_CUSHION_MS: usize = 50;
const MAX_BURST_MS: usize = 100;
/// Backlog above the cushion that counts as wasted latency.
const EXCESS_MS: usize = 5;
/// How often wasted latency is measured.
const BACKLOG_WINDOW_MS: usize = 500;

/// Turns raw capture into engine-rate audio for a deck's channel strip.
///
/// Playback starts with no added latency. Each underrun fades out and adds just enough cushion to
/// ride out the same gap next time; backlog that never gets used is trimmed. There is no drift
/// servo, so an interface with its own clock causes a short dropout now and then.
///
/// Owns heap memory: build and drop it off the audio thread.
pub(crate) struct ThruProcessor {
    capture_rate: u32,
    /// Engine rate this processor resamples its capture input into.
    engine_rate: u32,
    /// Capture frames per engine frame.
    step: f64,
    swap: bool,
    gain: f32,
    dc: DcBlocker,
    riaa: RiaaEq,

    /// Raw frames waiting to be played.
    queue: Box<[[f32; 2]]>,
    head: usize,
    len: usize,
    /// Frames pushed since the last render.
    fresh: usize,

    streaming: bool,
    cushion: usize,
    lowest_backlog: usize,
    /// Engine frames rendered since the backlog window started.
    window_frames: usize,
    backlog_window: usize,

    /// Interpolation runs from `previous` to `next`; at 1.0 and above, more input is due.
    phase: f64,
    previous: [f32; 2],
    next: [f32; 2],

    last_out: [f32; 2],
    jump: [f32; 2],
    fade: u32,
    splice: bool,
}

impl ThruProcessor {
    /// Allocates and computes filter coefficients for the 48 kHz default engine rate. Call off
    /// the audio thread.
    pub(crate) fn new(capture_rate: u32, config: DvsConfig) -> Self {
        Self::with_engine_rate(capture_rate, ENGINE_RATE, config)
    }

    /// Allocates and computes filter coefficients for `engine_rate`. Call off the audio thread.
    pub(crate) fn with_engine_rate(capture_rate: u32, engine_rate: u32, config: DvsConfig) -> Self {
        let capture_rate = capture_rate.clamp(8_000, 768_000);
        let engine_rate = engine_rate.max(1);
        let mut thru = Self {
            capture_rate,
            engine_rate,
            step: f64::from(capture_rate) / f64::from(engine_rate),
            swap: false,
            gain: 1.0,
            dc: DcBlocker::new(capture_rate),
            riaa: RiaaEq::new(capture_rate),
            queue: vec![[0.0; 2]; capture_rate as usize / 2].into_boxed_slice(),
            head: 0,
            len: 0,
            fresh: 0,
            streaming: false,
            cushion: 0,
            lowest_backlog: usize::MAX,
            window_frames: 0,
            backlog_window: engine_rate as usize * BACKLOG_WINDOW_MS / 1_000,
            phase: 0.0,
            previous: [0.0; 2],
            next: [0.0; 2],
            last_out: [0.0; 2],
            jump: [0.0; 2],
            fade: 0,
            splice: false,
        };
        thru.set_config(config);
        thru
    }

    pub(crate) fn capture_rate(&self) -> u32 {
        self.capture_rate
    }

    #[allow(dead_code)]
    pub(crate) fn engine_rate(&self) -> u32 {
        self.engine_rate
    }

    /// Changes the engine rate the output is resampled to. Keeps learned latency and fades from
    /// the last output so replacing or reconfiguring the rate does not click.
    pub(crate) fn set_engine_rate(&mut self, engine_rate: u32) {
        let engine_rate = engine_rate.max(1);
        if engine_rate == self.engine_rate {
            return;
        }
        self.engine_rate = engine_rate;
        self.step = f64::from(self.capture_rate) / f64::from(engine_rate);
        self.backlog_window = engine_rate as usize * BACKLOG_WINDOW_MS / 1_000;
        self.clear_input();
        self.lowest_backlog = usize::MAX;
        self.window_frames = 0;
        self.phase = 0.0;
        self.splice = true;
    }

    /// Applies RIAA, gain and channel swap from the next rendered frame. Real-time safe.
    pub(crate) fn set_config(&mut self, config: DvsConfig) {
        let gain_db = if config.input_gain_db.is_finite() {
            config.input_gain_db.clamp(-24.0, 48.0)
        } else {
            0.0
        };
        self.gain = 10.0_f32.powf(gain_db / 20.0);
        self.swap = config.swap_channels;
        self.riaa.set_mode(config.phono_eq);
        self.splice = true;
    }

    /// Drops all buffered audio and learned latency. What was playing fades out.
    pub(crate) fn reset(&mut self) {
        self.clear_input();
        self.cushion = 0;
        self.splice = true;
    }

    /// Stops at once, for blocks in which nobody listens. The next render starts from live audio.
    fn park(&mut self) {
        self.clear_input();
        self.last_out = [0.0; 2];
        self.fade = 0;
        self.splice = false;
    }

    fn clear_input(&mut self) {
        self.len = 0;
        self.fresh = 0;
        self.streaming = false;
        self.dc.reset();
        self.riaa.reset();
    }

    /// Continues from where `old` stopped, so replacing a processor does not click.
    fn take_over(&mut self, old: &Self) {
        self.last_out = old.last_out;
        self.splice = true;
    }

    /// Adds `interleaved_capture` and fills `out`. Returns how many leading frames of `out` hold
    /// captured audio; the rest is silence, after a short fade.
    #[cfg(test)]
    pub(crate) fn process_block(
        &mut self,
        interleaved_capture: &[f32],
        out_engine_frames: &mut [[f32; 2]],
    ) -> usize {
        self.push(interleaved_capture);
        self.render(out_engine_frames)
    }

    fn push(&mut self, interleaved: &[f32]) {
        let capacity = self.queue.len();
        for frame in interleaved.as_chunks::<2>().0 {
            if self.len == capacity {
                self.skip(1);
                self.splice = true;
            }
            let tail = (self.head + self.len) % capacity;
            if let Some(entry) = self.queue.get_mut(tail) {
                *entry = *frame;
                self.len += 1;
            }
        }
        self.fresh += interleaved.len() / 2;
    }

    fn skip(&mut self, frames: usize) {
        let frames = frames.min(self.len);
        self.head = (self.head + frames) % self.queue.len();
        self.len -= frames;
    }

    fn render(&mut self, out: &mut [[f32; 2]]) -> usize {
        let fresh = std::mem::take(&mut self.fresh);
        if out.is_empty() {
            return 0;
        }
        if !self.streaming && !self.try_start(out.len(), fresh) {
            for frame in out {
                *frame = self.declick([0.0; 2]);
            }
            return 0;
        }

        let total = out.len();
        let mut frames = out.iter_mut();
        let mut played = 0;
        while played < total {
            let Some(target) = self.next_frame() else {
                let missing = self.input_needed(total - played);
                self.cushion = (self.cushion + missing.max(self.ms(MIN_CUSHION_MS)))
                    .min(self.ms(MAX_CUSHION_MS));
                self.streaming = false;
                self.splice = true;
                for frame in frames {
                    *frame = self.declick([0.0; 2]);
                }
                return played;
            };
            let sample = self.declick(target);
            if let Some(frame) = frames.next() {
                *frame = sample;
            }
            played += 1;
        }
        self.trim_backlog(total);
        played
    }

    /// Starts playback once this block and the cushion are covered, from the newest audio.
    fn try_start(&mut self, frames: usize, fresh: usize) -> bool {
        self.phase = 2.0; // The first frame needs both interpolation points.
        let wanted = (self.input_needed(frames) + self.cushion).min(self.queue.len());
        if self.len < wanted {
            return false;
        }
        // One large callback may be rendered in several blocks, so keep all of a normal burst.
        let keep = wanted.max(fresh.min(self.ms(MAX_BURST_MS)));
        self.skip(self.len.saturating_sub(keep));
        self.streaming = true;
        self.splice = true;
        self.lowest_backlog = usize::MAX;
        self.window_frames = 0;
        true
    }

    /// Backlog that stayed unused for a whole window is only latency, so drop it.
    fn trim_backlog(&mut self, rendered: usize) {
        self.lowest_backlog = self.lowest_backlog.min(self.len);
        self.window_frames += rendered;
        if self.window_frames < self.backlog_window {
            return;
        }
        let keep = self.cushion + self.ms(MIN_CUSHION_MS);
        if self.lowest_backlog > keep + self.ms(EXCESS_MS) {
            self.skip(self.lowest_backlog - keep);
            self.splice = true;
        }
        self.lowest_backlog = usize::MAX;
        self.window_frames = 0;
    }

    fn ms(&self, ms: usize) -> usize {
        self.capture_rate as usize * ms / 1_000
    }

    /// Capture frames that `frames` engine frames will consume.
    fn input_needed(&self, frames: usize) -> usize {
        if self.capture_rate == self.engine_rate {
            frames
        } else {
            (self.phase + self.step * frames.saturating_sub(1) as f64) as usize
        }
    }

    #[inline]
    fn next_frame(&mut self) -> Option<[f32; 2]> {
        if self.capture_rate == self.engine_rate {
            return self.next_input();
        }
        while self.phase >= 1.0 {
            self.previous = self.next;
            self.next = self.next_input()?;
            self.phase -= 1.0;
        }
        let mix = self.phase as f32;
        self.phase += self.step;
        Some(std::array::from_fn(|side| {
            self.previous[side] + (self.next[side] - self.previous[side]) * mix
        }))
    }

    /// Takes one raw frame through swap, DC blocker, RIAA and gain.
    #[inline]
    fn next_input(&mut self) -> Option<[f32; 2]> {
        if self.len == 0 {
            return None;
        }
        let [mut left, mut right] = *self.queue.get(self.head)?;
        self.skip(1);
        if self.swap {
            std::mem::swap(&mut left, &mut right);
        }
        let (left, right) = self.dc.process(left, right);
        let (left, right) = self.riaa.process(left, right);
        Some([left, right].map(|sample| {
            let sample = sample * self.gain;
            if sample.is_finite() {
                sample.clamp(-64.0, 64.0)
            } else {
                0.0
            }
        }))
    }

    /// After a splice, glides from the last output to the new signal.
    #[inline]
    fn declick(&mut self, target: [f32; 2]) -> [f32; 2] {
        if std::mem::take(&mut self.splice) {
            self.jump = std::array::from_fn(|side| self.last_out[side] - target[side]);
            self.fade = FADE_FRAMES;
        }
        self.last_out = if self.fade > 0 {
            let weight = self.fade as f32 / FADE_FRAMES as f32;
            self.fade -= 1;
            std::array::from_fn(|side| target[side] + self.jump[side] * weight)
        } else {
            target
        };
        self.last_out
    }
}

/// Calibration action sent from the control side to the audio thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DvsCalibrateCmd {
    Start { current_gain_db: f32 },
    Cancel,
    Reset,
}

/// Sequence-locked atomic status bus for one deck's DVS state machine and calibrator.
pub(crate) struct DvsSlotStatusBus {
    effective_mode: AtomicU8,
    machine_state: AtomicU8,
    /// Sticker Lock offset, stored as `f32` bits for lock-free reads.
    lead_in_offset_bits: AtomicU32,
    cal_seq: AtomicU64,
    cal_kind: AtomicU8,
    cal_a: AtomicU32,
    cal_b: AtomicU32,
    cal_c: AtomicU32,
    cal_d: AtomicU32,
}

impl DvsSlotStatusBus {
    fn new() -> Self {
        Self {
            effective_mode: AtomicU8::new(encode_mode(DvsMode::Int)),
            machine_state: AtomicU8::new(encode_machine_state(DvsMachineState::Idle)),
            lead_in_offset_bits: AtomicU32::new(0.0_f32.to_bits()),
            cal_seq: AtomicU64::new(0),
            cal_kind: AtomicU8::new(0),
            cal_a: AtomicU32::new(0),
            cal_b: AtomicU32::new(0),
            cal_c: AtomicU32::new(0),
            cal_d: AtomicU32::new(0),
        }
    }

    fn publish_machine(&self, effective_mode: DvsMode, state: DvsMachineState) {
        self.effective_mode
            .store(encode_mode(effective_mode), Ordering::Release);
        self.machine_state
            .store(encode_machine_state(state), Ordering::Release);
    }

    fn publish_lead_in_offset(&self, seconds: f32) {
        let seconds = sanitize_lead_in_offset_secs(seconds);
        self.lead_in_offset_bits
            .store(seconds.to_bits(), Ordering::Release);
    }

    #[allow(dead_code)]
    pub(crate) fn lead_in_offset_secs(&self) -> f32 {
        let seconds = f32::from_bits(self.lead_in_offset_bits.load(Ordering::Acquire));
        if seconds.is_finite() { seconds } else { 0.0 }
    }

    fn publish_calibration(&self, state: DvsCalibrationState) {
        let cur = self.cal_seq.load(Ordering::Relaxed);
        self.cal_seq.store(cur.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        match state {
            DvsCalibrationState::Idle => {
                self.cal_kind.store(0, Ordering::Relaxed);
            }
            DvsCalibrationState::Measuring {
                elapsed_frames,
                target_frames,
                ..
            } => {
                self.cal_kind.store(1, Ordering::Relaxed);
                self.cal_a.store(elapsed_frames, Ordering::Relaxed);
                self.cal_b.store(target_frames, Ordering::Relaxed);
            }
            DvsCalibrationState::Complete {
                recommended_gain_db,
                recommended_threshold_db,
                phase_error_deg,
                signal_quality,
            } => {
                self.cal_kind.store(2, Ordering::Relaxed);
                self.cal_a
                    .store(recommended_gain_db.to_bits(), Ordering::Relaxed);
                self.cal_b
                    .store(recommended_threshold_db.to_bits(), Ordering::Relaxed);
                self.cal_c
                    .store(phase_error_deg.to_bits(), Ordering::Relaxed);
                self.cal_d
                    .store(signal_quality.to_bits(), Ordering::Relaxed);
            }
            DvsCalibrationState::Failed => {
                self.cal_kind.store(3, Ordering::Relaxed);
            }
        }
        self.cal_seq.store(cur.wrapping_add(2), Ordering::Release);
    }

    pub(crate) fn effective_mode(&self) -> DvsMode {
        decode_mode(self.effective_mode.load(Ordering::Acquire))
    }

    #[allow(dead_code)]
    pub(crate) fn machine_state(&self) -> DvsMachineState {
        decode_machine_state(self.machine_state.load(Ordering::Acquire))
    }

    pub(crate) fn calibration(&self) -> DvsCalibrationState {
        for _ in 0..64 {
            let s1 = self.cal_seq.load(Ordering::Acquire);
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let kind = self.cal_kind.load(Ordering::Relaxed);
            let a = self.cal_a.load(Ordering::Relaxed);
            let b = self.cal_b.load(Ordering::Relaxed);
            let c = self.cal_c.load(Ordering::Relaxed);
            let d = self.cal_d.load(Ordering::Relaxed);
            fence(Ordering::Acquire);
            if s1 == self.cal_seq.load(Ordering::Relaxed) {
                return match kind {
                    1 => DvsCalibrationState::Measuring {
                        elapsed_frames: a,
                        target_frames: b,
                        peak_l: -96.0,
                        peak_r: -96.0,
                        phase_err_sum: 0.0,
                        samples: 0,
                    },
                    2 => DvsCalibrationState::Complete {
                        recommended_gain_db: f32::from_bits(a),
                        recommended_threshold_db: f32::from_bits(b),
                        phase_error_deg: f32::from_bits(c),
                        signal_quality: f32::from_bits(d),
                    },
                    3 => DvsCalibrationState::Failed,
                    _ => DvsCalibrationState::Idle,
                };
            }
        }
        DvsCalibrationState::Idle
    }
}

const fn encode_mode(mode: DvsMode) -> u8 {
    match mode {
        DvsMode::Int => 0,
        DvsMode::Abs => 1,
        DvsMode::Rel => 2,
        DvsMode::Thru => 3,
    }
}

const fn decode_mode(raw: u8) -> DvsMode {
    match raw {
        1 => DvsMode::Abs,
        2 => DvsMode::Rel,
        3 => DvsMode::Thru,
        _ => DvsMode::Int,
    }
}

const fn encode_machine_state(state: DvsMachineState) -> u8 {
    match state {
        DvsMachineState::Idle => 0,
        DvsMachineState::Armed => 1,
        DvsMachineState::Locked => 2,
        DvsMachineState::Coasting => 3,
        DvsMachineState::FallbackInt => 4,
        DvsMachineState::Stopped => 5,
        DvsMachineState::Thru => 6,
    }
}

#[allow(dead_code)]
const fn decode_machine_state(raw: u8) -> DvsMachineState {
    match raw {
        1 => DvsMachineState::Armed,
        2 => DvsMachineState::Locked,
        3 => DvsMachineState::Coasting,
        4 => DvsMachineState::FallbackInt,
        5 => DvsMachineState::Stopped,
        6 => DvsMachineState::Thru,
        _ => DvsMachineState::Idle,
    }
}

/// Cloneable lock-free read handles shared with IPC connection threads (never touches audio locks).
#[derive(Clone)]
pub(crate) struct DvsReadHandles {
    pub telemetry: [Arc<DvsTelemetryBus>; DVS_DECKS],
    pub scope: [DvsScopeReader; DVS_DECKS],
    pub status: [Arc<DvsSlotStatusBus>; DVS_DECKS],
}

/// Sent from the control side to one deck's slot in the output callback.
#[allow(clippy::large_enum_variant)] // Boxing would only add another allocation to retire.
pub(crate) enum DvsAudioCommand {
    /// Follows a new capture ring. `thru` must be built for the ring's sample rate.
    AttachCapture {
        capture: DvsCapture,
        thru: ThruProcessor,
    },
    DetachCapture,
    /// Installs a decoder and a THRU processor built for the same sample rate.
    SetDecoder {
        decoder: Box<DvsDecoder>,
        thru: ThruProcessor,
    },
    UpdateConfig(DvsConfig),
    #[allow(dead_code)]
    SetScopeProducer(Option<Producer<[f32; 2]>>),
    ResetDecoder,
    /// Updates the deck's DVS state machine and DSP config together.
    ConfigureMachine(DvsDeckSettings),
    /// Notifies the state machine of a user cue, hot cue, beat jump, or loop trigger.
    TransportJump,
    /// Controls the per-deck calibrator.
    Calibrate(DvsCalibrateCmd),
}

/// A resource on its way back to the control side, to be freed there.
#[allow(clippy::large_enum_variant, dead_code)]
pub(crate) enum RetiredDvsResource {
    Capture(DvsCapture),
    Decoder(Box<DvsDecoder>),
    Thru(ThruProcessor),
    Scope(Producer<[f32; 2]>),
}

/// Everything the output callback owns for one deck.
pub(crate) struct DvsDeckSlot {
    capture: Option<DvsCapture>,
    decoder: Option<Box<DvsDecoder>>,
    thru: Option<ThruProcessor>,
    scope: Option<Producer<[f32; 2]>>,
    telemetry: Arc<DvsTelemetryBus>,
    status: Arc<DvsSlotStatusBus>,
    machine: DvsMachine,
    calibrator: DvsCalibrator,
    /// Engine rate the state machine, calibrator and THRU output run at.
    engine_rate: u32,
    scratch: Box<[f32]>,
    /// Part of the capture's own drop count that telemetry already includes.
    seen_dropped: u64,
    starved_frames: usize,
    commands: Consumer<DvsAudioCommand>,
    retired: Producer<RetiredDvsResource>,
}

impl DvsDeckSlot {
    /// Update the engine rate on the audio side. The decoder keeps running at the capture rate
    /// and keeps its lock state; the state machine, calibrator and THRU processor scale to the
    /// new engine rate. Call off the audio thread.
    pub(crate) fn set_sample_rate(&mut self, rate: u32) {
        let old_rate = self.engine_rate;
        if rate == 0 || rate == old_rate {
            return;
        }
        self.engine_rate = rate;
        self.starved_frames = self.starved_frames.saturating_mul(rate as usize) / old_rate as usize;
        self.machine.set_sample_rate(rate);
        self.calibrator.set_sample_rate(rate);
        if let Some(thru) = &mut self.thru {
            thru.set_engine_rate(rate);
        }
        self.status
            .publish_machine(self.machine.effective_mode(), self.machine.state());
        self.status.publish_calibration(self.calibrator.state());
    }

    /// Applies waiting commands. Call once per output callback, before `process_block`.
    pub(crate) fn drain_commands(&mut self) {
        for _ in 0..COMMAND_SLOTS {
            // Without room for what a command may retire, it waits.
            if self.retired.slots() < MAX_RETIRED_PER_COMMAND {
                return;
            }
            let Ok(command) = self.commands.pop() else {
                return;
            };
            self.apply(command);
        }
    }

    fn apply(&mut self, command: DvsAudioCommand) {
        match command {
            DvsAudioCommand::AttachCapture { capture, thru } => {
                self.seen_dropped = capture.dropped_frames();
                self.starved_frames = 0;
                if let Some(decoder) = &mut self.decoder {
                    decoder.reset();
                }
                let old = self.capture.replace(capture);
                self.retire(old.map(RetiredDvsResource::Capture));
                self.replace_thru(thru);
            }
            DvsAudioCommand::DetachCapture => {
                let old = self.capture.take();
                self.retire(old.map(RetiredDvsResource::Capture));
                if let Some(decoder) = &mut self.decoder {
                    decoder.reset();
                }
                // Without this, readers would see the last speed and lock forever.
                self.telemetry.publish(&DvsBlock {
                    level_db: [SILENCE_DB; 2],
                    ..DvsBlock::default()
                });
            }
            DvsAudioCommand::SetDecoder { decoder, thru } => {
                let old = self.decoder.replace(decoder);
                self.retire(old.map(RetiredDvsResource::Decoder));
                self.replace_thru(thru);
            }
            DvsAudioCommand::UpdateConfig(config) => {
                if let Some(decoder) = &mut self.decoder {
                    decoder.set_config(config);
                }
                if let Some(thru) = &mut self.thru {
                    thru.set_config(config);
                }
            }
            DvsAudioCommand::SetScopeProducer(scope) => {
                let old = std::mem::replace(&mut self.scope, scope);
                self.retire(old.map(RetiredDvsResource::Scope));
            }
            DvsAudioCommand::ResetDecoder => {
                if let Some(decoder) = &mut self.decoder {
                    decoder.reset();
                }
                if let Some(thru) = &mut self.thru {
                    thru.reset();
                }
            }
            DvsAudioCommand::ConfigureMachine(settings) => {
                let sanitized = settings.sanitized();
                // INT stops listening to the turntable, so a running measurement ends with it.
                if sanitized.mode == DvsMode::Int && self.machine.settings().mode != DvsMode::Int {
                    self.calibrator.cancel();
                    self.status.publish_calibration(self.calibrator.state());
                }
                self.machine.configure(sanitized);
                let config = sanitized.to_dvs_config();
                if let Some(decoder) = &mut self.decoder {
                    decoder.set_config(config);
                }
                if let Some(thru) = &mut self.thru {
                    thru.set_config(config);
                }
                self.status
                    .publish_machine(self.machine.effective_mode(), self.machine.state());
                self.status
                    .publish_lead_in_offset(sanitized.lead_in_offset_secs());
            }
            DvsAudioCommand::TransportJump => {
                self.machine.on_transport_jump();
                self.status
                    .publish_machine(self.machine.effective_mode(), self.machine.state());
            }
            DvsAudioCommand::Calibrate(cmd) => {
                match cmd {
                    DvsCalibrateCmd::Start { current_gain_db } => {
                        self.calibrator.start_with_gain(current_gain_db);
                    }
                    DvsCalibrateCmd::Cancel => self.calibrator.cancel(),
                    DvsCalibrateCmd::Reset => self.calibrator.reset(),
                }
                self.status.publish_calibration(self.calibrator.state());
            }
        }
    }

    fn replace_thru(&mut self, mut thru: ThruProcessor) {
        if let Some(old) = &self.thru {
            thru.take_over(old);
        }
        let old = self.thru.replace(thru);
        self.retire(old.map(RetiredDvsResource::Thru));
    }

    /// Runs decoding, calibration, THRU rendering, and the DVS transport state machine for one
    /// output callback block. Allocation-free and lock-free.
    ///
    /// `thru_audible` says that a fade out of THRU is still running. THRU audio is then rendered
    /// after the mode has changed, so the fade does not repeat an old block.
    pub(crate) fn step_block(
        &mut self,
        engine_frames: usize,
        playhead_frames: f64,
        track_frames: u64,
        internal_rate: f32,
        thru_audible: bool,
        thru_out: &mut [[f32; 2]],
    ) -> DvsDriveAction {
        let want_thru = thru_audible || self.machine.effective_mode() == DvsMode::Thru;
        let block = self.process_block(engine_frames, want_thru.then_some(thru_out));
        if self.calibrator.is_measuring() {
            match &block {
                Some(block) => self.calibrator.feed(block, engine_frames as u32),
                None => self.calibrator.wait(engine_frames as u32),
            }
            self.status.publish_calibration(self.calibrator.state());
        }
        let action = self.machine.step(&DvsStepInput {
            block,
            frames: engine_frames as u32,
            playhead_frames,
            track_frames,
            internal_rate,
        });
        self.status
            .publish_machine(action.effective_mode, action.state);
        action
    }

    /// Callers have already made sure there is room.
    fn retire(&mut self, resource: Option<RetiredDvsResource>) {
        if let Some(resource) = resource {
            let _ = self.retired.push(resource);
        }
    }

    /// Decodes everything captured since the last call. In THRU mode, also fills the first
    /// `engine_frames` of `thru_out` with the same audio at the engine rate.
    ///
    /// Returns `None` without both a capture ring and a decoder of the same sample rate; THRU
    /// needs only the ring.
    pub(crate) fn process_block(
        &mut self,
        engine_frames: usize,
        thru_out: Option<&mut [[f32; 2]]>,
    ) -> Option<DvsBlock> {
        let rate = self.capture.as_ref().map(DvsCapture::sample_rate);
        let mut decoder = self
            .decoder
            .as_deref_mut()
            .filter(|decoder| Some(decoder.sample_rate()) == rate);
        // A processor built for another rate gets no input, so it fades to silence.
        let mut thru_input = self
            .thru
            .as_mut()
            .filter(|thru| thru_out.is_some() && Some(thru.capture_rate()) == rate);
        let mut result: Option<DvsBlock> = None;

        if let Some(capture) = &mut self.capture {
            let dropped = capture.dropped_frames();
            let lost = dropped.saturating_sub(self.seen_dropped);
            self.seen_dropped = dropped;
            if lost > 0 {
                self.telemetry.record_dropped_frames(lost);
            }
            if capture.take_discontinuity()
                && let Some(decoder) = &mut decoder
            {
                decoder.notify_discontinuity();
            }

            // Counting once keeps the work bounded while the capture side keeps writing.
            let mut waiting = capture.available_frames();
            let starved_limit = self.engine_rate as usize * STARVED_MS / 1_000;
            if waiting > 0 {
                self.starved_frames = 0;
            } else {
                let before = self.starved_frames;
                self.starved_frames = before.saturating_add(engine_frames);
                if self.starved_frames > starved_limit
                    && let Some(decoder) = &mut decoder
                {
                    // A stalled device must read as a lost signal, not as a record still turning.
                    if before <= starved_limit {
                        decoder.notify_discontinuity();
                    }
                    let gap = engine_frames.saturating_mul(capture.sample_rate() as usize)
                        / self.engine_rate as usize;
                    let silence = &mut self.scratch[..gap.min(SCRATCH_FRAMES) * 2];
                    silence.fill(0.0);
                    result = Some(decoder.process_stereo_block_with_telemetry(
                        silence,
                        Some(&self.telemetry),
                        self.scope.as_mut(),
                    ));
                }
            }

            while waiting > 0 {
                let block = &mut self.scratch[..waiting.min(SCRATCH_FRAMES) * 2];
                let frames = capture.read(block);
                if frames == 0 {
                    break;
                }
                waiting -= frames;
                let samples = &block[..frames * 2];
                if let Some(decoder) = &mut decoder {
                    let mut decoded = decoder.process_stereo_block_with_telemetry(
                        samples,
                        Some(&self.telemetry),
                        self.scope.as_mut(),
                    );
                    decoded.discontinuity |= result.is_some_and(|earlier| earlier.discontinuity);
                    result = Some(decoded);
                }
                if let Some(thru) = &mut thru_input {
                    thru.push(samples);
                }
            }

            // Capture arrives in bursts. Between them, the last state still stands.
            if result.is_none()
                && let Some(decoder) = decoder
            {
                result = Some(decoder.process_stereo_block_with_telemetry(
                    &[],
                    Some(&self.telemetry),
                    None,
                ));
            }
        }

        match (thru_out, &mut self.thru) {
            (Some(out), Some(thru)) => {
                let (live, rest) = out.split_at_mut(engine_frames.min(out.len()));
                thru.render(live);
                rest.fill([0.0; 2]);
            }
            (Some(out), None) => out.fill([0.0; 2]),
            (None, Some(thru)) => thru.park(),
            (None, None) => {}
        }
        result
    }
}

impl Drop for DvsDeckSlot {
    /// The backend may drop its callback on an audio thread, so hand everything back first.
    fn drop(&mut self) {
        let attached = [
            self.capture.take().map(RetiredDvsResource::Capture),
            self.decoder.take().map(RetiredDvsResource::Decoder),
            self.thru.take().map(RetiredDvsResource::Thru),
            self.scope.take().map(RetiredDvsResource::Scope),
        ];
        for resource in attached {
            self.retire(resource);
        }
        while let Ok(command) = self.commands.pop() {
            match command {
                DvsAudioCommand::AttachCapture { capture, thru } => {
                    self.retire(Some(RetiredDvsResource::Capture(capture)));
                    self.retire(Some(RetiredDvsResource::Thru(thru)));
                }
                DvsAudioCommand::SetDecoder { decoder, thru } => {
                    self.retire(Some(RetiredDvsResource::Decoder(decoder)));
                    self.retire(Some(RetiredDvsResource::Thru(thru)));
                }
                DvsAudioCommand::SetScopeProducer(scope) => {
                    self.retire(scope.map(RetiredDvsResource::Scope));
                }
                DvsAudioCommand::DetachCapture
                | DvsAudioCommand::UpdateConfig(_)
                | DvsAudioCommand::ResetDecoder
                | DvsAudioCommand::ConfigureMachine(_)
                | DvsAudioCommand::TransportJump
                | DvsAudioCommand::Calibrate(_) => {}
            }
        }
    }
}

/// Recent Lissajous points of one deck.
struct ScopeCache {
    consumer: Option<Consumer<[f32; 2]>>,
    recent: VecDeque<[f32; 2]>,
}

impl ScopeCache {
    fn refresh(&mut self) {
        let Some(consumer) = &mut self.consumer else {
            return;
        };
        for _ in 0..consumer.slots() {
            let Ok(point) = consumer.pop() else {
                return;
            };
            if self.recent.len() == DEFAULT_SCOPE_CAPACITY {
                self.recent.pop_front();
            }
            self.recent.push_back(point);
        }
    }
}

/// Shared reader for one deck's scope points. Only UI, IPC and control threads take its lock.
#[derive(Clone)]
pub(crate) struct DvsScopeReader(Arc<Mutex<ScopeCache>>);

impl DvsScopeReader {
    fn new(consumer: Consumer<[f32; 2]>) -> Self {
        Self(Arc::new(Mutex::new(ScopeCache {
            consumer: Some(consumer),
            recent: VecDeque::with_capacity(DEFAULT_SCOPE_CAPACITY),
        })))
    }

    fn lock(&self) -> MutexGuard<'_, ScopeCache> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The newest points, oldest first. Readers do not take points away from each other.
    pub(crate) fn read_points(&self, max_points: usize) -> Vec<[f32; 2]> {
        let mut cache = self.lock();
        cache.refresh();
        let skipped = cache.recent.len().saturating_sub(max_points);
        cache.recent.iter().skip(skipped).copied().collect()
    }
}

struct DeckControl {
    commands: Producer<DvsAudioCommand>,
    retired: Consumer<RetiredDvsResource>,
    telemetry: Arc<DvsTelemetryBus>,
    status: Arc<DvsSlotStatusBus>,
    scope: DvsScopeReader,
    /// Applied to every THRU processor built for this deck.
    config: DvsConfig,
    /// Sample rate of the currently installed capture / decoder, if known.
    capture_rate: Option<u32>,
    /// Format of the currently installed decoder, if any.
    decoder_format: Option<TimecodeId>,
}

/// Control-side half of the bus. Decks are 0 (A) and 1 (B); any other index panics.
///
/// Commands that do not fit in the ring come back as the error, so nothing is lost.
pub(crate) struct DvsBusControl {
    decks: [DeckControl; DVS_DECKS],
    /// Engine rate used when building a THRU resampler for a capture.
    engine_rate: u32,
}

/// Builds both decks, with nothing attached and the scopes running.
pub(crate) fn dvs_bus() -> ([DvsDeckSlot; DVS_DECKS], DvsBusControl) {
    let (slot_a, control_a) = deck_pair();
    let (slot_b, control_b) = deck_pair();
    (
        [slot_a, slot_b],
        DvsBusControl {
            decks: [control_a, control_b],
            engine_rate: ENGINE_RATE,
        },
    )
}

fn deck_pair() -> (DvsDeckSlot, DeckControl) {
    let (command_tx, command_rx) = RingBuffer::new(COMMAND_SLOTS);
    let (retire_tx, retire_rx) = RingBuffer::new(RETIRE_SLOTS);
    let (scope_tx, scope_rx) = scope_ring();
    let telemetry = Arc::new(DvsTelemetryBus::new());
    let status = Arc::new(DvsSlotStatusBus::new());
    (
        DvsDeckSlot {
            capture: None,
            decoder: None,
            thru: None,
            scope: Some(scope_tx),
            telemetry: telemetry.clone(),
            status: status.clone(),
            machine: DvsMachine::new(DvsDeckSettings::default()),
            calibrator: DvsCalibrator::new(),
            engine_rate: ENGINE_RATE,
            scratch: vec![0.0; SCRATCH_FRAMES * 2].into_boxed_slice(),
            seen_dropped: 0,
            starved_frames: 0,
            commands: command_rx,
            retired: retire_tx,
        },
        DeckControl {
            commands: command_tx,
            retired: retire_rx,
            telemetry,
            status,
            scope: DvsScopeReader::new(scope_rx),
            config: DvsConfig::default(),
            capture_rate: None,
            decoder_format: None,
        },
    )
}

#[allow(clippy::result_large_err)] // The caller must get the capture ring or decoder back.
impl DvsBusControl {
    /// Sets the engine rate used when building a THRU resampler for a capture. Keeps every
    /// existing deck setting and attachment untouched; the engine side updates running slots
    /// through [`DvsDeckSlot::set_sample_rate`].
    pub(crate) fn set_engine_rate(&mut self, rate: u32) {
        if rate > 0 {
            self.engine_rate = rate;
        }
    }

    #[allow(dead_code)]
    pub(crate) fn engine_rate(&self) -> u32 {
        self.engine_rate
    }

    /// Queues a command. A full ring hands it back instead of waiting.
    pub(crate) fn send(
        &mut self,
        deck: usize,
        command: DvsAudioCommand,
    ) -> Result<(), DvsAudioCommand> {
        self.decks[deck]
            .commands
            .push(command)
            .map_err(|PushError::Full(command)| command)
    }

    /// Follows `capture`, with a THRU processor built here for its sample rate and this
    /// control's engine rate.
    pub(crate) fn attach_capture(
        &mut self,
        deck: usize,
        capture: DvsCapture,
    ) -> Result<(), DvsAudioCommand> {
        let rate = capture.sample_rate();
        let thru = ThruProcessor::with_engine_rate(rate, self.engine_rate, self.decks[deck].config);
        self.send(deck, DvsAudioCommand::AttachCapture { capture, thru })?;
        self.decks[deck].capture_rate = Some(rate);
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn detach_capture(&mut self, deck: usize) -> Result<(), DvsAudioCommand> {
        self.send(deck, DvsAudioCommand::DetachCapture)?;
        self.decks[deck].capture_rate = None;
        Ok(())
    }

    /// Installs what [`Self::prepare_decoder`] built, resampling THRU to this control's engine
    /// rate.
    pub(crate) fn set_decoder(
        &mut self,
        deck: usize,
        decoder: Box<DvsDecoder>,
        mut thru: ThruProcessor,
    ) -> Result<(), DvsAudioCommand> {
        thru.set_engine_rate(self.engine_rate);
        let config = decoder.config();
        let format = decoder.format().id;
        self.send(deck, DvsAudioCommand::SetDecoder { decoder, thru })?;
        self.decks[deck].config = config;
        self.decks[deck].decoder_format = Some(format);
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn update_config(
        &mut self,
        deck: usize,
        config: DvsConfig,
    ) -> Result<(), DvsAudioCommand> {
        self.send(deck, DvsAudioCommand::UpdateConfig(config))?;
        self.decks[deck].config = config;
        Ok(())
    }

    pub(crate) fn configure_machine(
        &mut self,
        deck: usize,
        settings: DvsDeckSettings,
    ) -> Result<(), DvsAudioCommand> {
        let sanitized = settings.sanitized();
        self.send(deck, DvsAudioCommand::ConfigureMachine(sanitized))?;
        self.decks[deck].config = sanitized.to_dvs_config();
        Ok(())
    }

    pub(crate) fn transport_jump(&mut self, deck: usize) -> Result<(), DvsAudioCommand> {
        self.send(deck, DvsAudioCommand::TransportJump)
    }

    pub(crate) fn calibrate(
        &mut self,
        deck: usize,
        cmd: DvsCalibrateCmd,
    ) -> Result<(), DvsAudioCommand> {
        self.send(deck, DvsAudioCommand::Calibrate(cmd))
    }

    pub(crate) fn capture_rate(&self, deck: usize) -> Option<u32> {
        self.decks[deck].capture_rate
    }

    pub(crate) fn decoder_format(&self, deck: usize) -> Option<TimecodeId> {
        self.decks[deck].decoder_format
    }

    pub(crate) fn read_handles(&self) -> DvsReadHandles {
        DvsReadHandles {
            telemetry: [
                self.decks[0].telemetry.clone(),
                self.decks[1].telemetry.clone(),
            ],
            scope: [self.decks[0].scope.clone(), self.decks[1].scope.clone()],
            status: [self.decks[0].status.clone(), self.decks[1].status.clone()],
        }
    }

    #[allow(dead_code)]
    pub(crate) fn reset_decoder(&mut self, deck: usize) -> Result<(), DvsAudioCommand> {
        self.send(deck, DvsAudioCommand::ResetDecoder)
    }

    /// Starts a fresh scope or stops it. Existing readers follow the change.
    #[allow(dead_code)]
    pub(crate) fn set_scope_enabled(
        &mut self,
        deck: usize,
        enabled: bool,
    ) -> Result<(), DvsAudioCommand> {
        let (producer, consumer) = enabled.then(scope_ring).unzip();
        self.send(deck, DvsAudioCommand::SetScopeProducer(producer))?;
        let mut cache = self.decks[deck].scope.lock();
        cache.consumer = consumer;
        cache.recent.clear();
        Ok(())
    }

    /// Collects everything the callback let go of; dropping the result frees it on this thread.
    ///
    /// Call this on every control tick. It also keeps the scope current: a full scope ring drops
    /// new points, so an unread one would hold old ones.
    pub(crate) fn drain_retired(&mut self) -> Vec<RetiredDvsResource> {
        let mut resources = Vec::new();
        for deck in &mut self.decks {
            deck.scope.lock().refresh();
            while let Ok(resource) = deck.retired.pop() {
                resources.push(resource);
            }
        }
        resources
    }

    /// Lock-free telemetry that any thread may keep and read.
    #[allow(dead_code)]
    pub(crate) fn telemetry(&self, deck: usize) -> Arc<DvsTelemetryBus> {
        self.decks[deck].telemetry.clone()
    }

    /// A scope reader that UI and IPC threads can keep.
    #[allow(dead_code)]
    pub(crate) fn scope_reader(&self, deck: usize) -> DvsScopeReader {
        self.decks[deck].scope.clone()
    }

    #[allow(dead_code)]
    pub(crate) fn read_scope_points(&self, deck: usize, max_points: usize) -> Vec<[f32; 2]> {
        self.decks[deck].scope.read_points(max_points)
    }

    /// Builds a decoder and its THRU processor. Can take several milliseconds.
    pub(crate) fn prepare_decoder(
        sample_rate: u32,
        format: &TimecodeFormat,
        config: DvsConfig,
    ) -> (Box<DvsDecoder>, ThruProcessor) {
        let decoder = DvsDecoder::with_config(sample_rate, format, lfsr_table(format), config);
        (Box::new(decoder), ThruProcessor::new(sample_rate, config))
    }
}

/// Tables take megabytes, so decoders share them and the last one to go frees its table.
fn lfsr_table(format: &TimecodeFormat) -> Arc<LfsrTable> {
    static TABLES: Mutex<Vec<(TimecodeId, Weak<LfsrTable>)>> = Mutex::new(Vec::new());
    let mut tables = TABLES.lock().unwrap_or_else(PoisonError::into_inner);
    let cached = tables
        .iter()
        .find(|(id, _)| *id == format.id)
        .and_then(|(_, table)| table.upgrade())
        .filter(|table| table.format() == *format);
    cached.unwrap_or_else(|| {
        let table = LfsrTable::generate(format);
        tables.retain(|(id, _)| *id != format.id);
        tables.push((format.id, Arc::downgrade(&table)));
        table
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::cpal_input::{
        CaptureCommand, CaptureControl, CaptureFormat, CaptureProcessor, CaptureSink, dvs_ring,
        process_capture_block,
    };
    use slktr_core::audio::dvs::PhonoEq;
    use slktr_core::audio::routing::ChannelPair;
    use std::f32::consts::TAU;

    /// Interleaved quadrature sine: the left channel leads by 90 degrees.
    fn tone(rate: u32, hz: f32, level: f32, frames: std::ops::Range<usize>) -> Vec<f32> {
        frames
            .flat_map(|n| {
                let cycles = (n as f64 * f64::from(hz) / f64::from(rate)).fract() as f32;
                let (sin, cos) = (cycles * TAU).sin_cos();
                [cos * level, sin * level]
            })
            .collect()
    }

    fn rms(frames: &[[f32; 2]], side: usize) -> f32 {
        let sum: f32 = frames.iter().map(|frame| frame[side].powi(2)).sum();
        (sum / frames.len() as f32).sqrt()
    }

    /// One second through `thru` in 256-frame blocks; checks that nothing drops out.
    fn play(thru: &mut ThruProcessor, hz: f32, level: f32) -> Vec<[f32; 2]> {
        let rate = thru.capture_rate();
        let per_block = 256 * rate as usize / ENGINE_RATE as usize;
        let mut heard = Vec::new();
        for block in 0..188 {
            let input = tone(rate, hz, level, block * per_block..(block + 1) * per_block);
            let mut out = [[9.0; 2]; 256];
            assert_eq!(thru.process_block(&input, &mut out), 256, "block {block}");
            heard.extend(out);
        }
        heard
    }

    fn largest_step(frames: &[[f32; 2]]) -> f32 {
        frames
            .windows(2)
            .map(|pair| (pair[1][0] - pair[0][0]).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn thru_signal_path_follows_riaa_and_survives_hostile_input() {
        // Thru is clean and riaa follows the curve at every ratio.
        {
            for rate in [48_000, 96_000] {
                for (eq, hz, expected_db) in [
                    (PhonoEq::Line, 1_000.0, 0.0),
                    (PhonoEq::Line, 100.0, 0.0),
                    (PhonoEq::Riaa, 100.0, 13.09),
                    (PhonoEq::Riaa, 1_000.0, 0.0),
                    (PhonoEq::Riaa, 10_000.0, -13.73),
                ] {
                    let mut thru = ThruProcessor::new(rate, DvsConfig::default());
                    thru.set_config(DvsConfig {
                        phono_eq: eq,
                        ..DvsConfig::default()
                    });
                    let heard = play(&mut thru, hz, 0.1);
                    for side in 0..2 {
                        let db =
                            20.0 * (rms(&heard[24_000..], side) / (0.1 / 2.0_f32.sqrt())).log10();
                        assert!(
                            (db - expected_db).abs() < 0.15,
                            "{rate} Hz, {eq:?}, {hz} Hz: {db} dB"
                        );
                    }
                }
            }

            // Line at 1:1 adds no latency: frames line up with the input.
            let mut thru = ThruProcessor::new(48_000, DvsConfig::default());
            let heard = play(&mut thru, 1_000.0, 0.5);
            let input = tone(48_000, 1_000.0, 0.5, 0..heard.len());
            for (out, raw) in heard.iter().zip(input.as_chunks::<2>().0).skip(24_000) {
                assert!((out[0] - raw[0]).abs() < 0.01 && (out[1] - raw[1]).abs() < 0.01);
            }
        }

        // Thru swaps scales and silences bad samples.
        {
            let mut thru = ThruProcessor::new(
                48_000,
                DvsConfig {
                    swap_channels: true,
                    input_gain_db: 20.0,
                    ..DvsConfig::default()
                },
            );
            let input: Vec<f32> = tone(48_000, 1_000.0, 0.05, 0..4_800)
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|frame| [frame[0], frame[1] * 0.5])
                .collect();
            let mut out = vec![[0.0; 2]; 4_800];
            assert_eq!(thru.process_block(&input, &mut out), 4_800);
            let peak = 1.0 / 2.0_f32.sqrt();
            assert!((rms(&out[960..], 0) / (0.25 * peak) - 1.0).abs() < 0.02);
            assert!((rms(&out[960..], 1) / (0.5 * peak) - 1.0).abs() < 0.02);

            let mut thru = ThruProcessor::new(
                48_000,
                DvsConfig {
                    input_gain_db: f32::NAN,
                    ..DvsConfig::default()
                },
            );
            let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN].repeat(64);
            let mut out = [[1.0; 2]; 128];
            assert_eq!(thru.process_block(&bad, &mut out), 128);
            assert_eq!(out, [[0.0; 2]; 128]);
        }

        // Thru survives hostile samples odd lengths and empty blocks.
        {
            let hostile = [
                f32::NAN,
                f32::INFINITY,
                f32::MAX,
                f32::MIN,
                f32::from_bits(1),
            ];
            for rate in [44_100, 48_000, 96_000] {
                let config = DvsConfig {
                    phono_eq: PhonoEq::Riaa,
                    input_gain_db: 48.0,
                    ..DvsConfig::default()
                };
                let mut thru = ThruProcessor::new(rate, config);
                for length in [0, 1, 2, 3, 127, 1_024] {
                    let input: Vec<f32> = (0..length).map(|n| hostile[n % hostile.len()]).collect();
                    assert_eq!(thru.process_block(&input, &mut []), 0);
                    let mut out = [[9.0; 2]; 33];
                    thru.process_block(&input, &mut out);
                    assert!(out.iter().flatten().all(|sample| sample.abs() <= 256.0));
                }

                // Silence settles to exact zero, with no subnormal values on the way.
                let mut out = [[9.0; 2]; 256];
                let silence = vec![0.0; 256 * rate as usize / ENGINE_RATE as usize * 2 + 2];
                for _ in 0..1_000 {
                    thru.process_block(&silence, &mut out);
                    assert!(out.iter().flatten().all(|sample| !sample.is_subnormal()));
                }
                assert_eq!(out, [[0.0; 2]; 256], "{rate} Hz");
            }
        }
    }

    #[test]
    fn thru_timing_survives_underruns_backlog_and_resampling() {
        // Thru fades through underruns and then rides out the same jitter.
        {
            let mut thru = ThruProcessor::new(48_000, DvsConfig::default());
            let mut heard = Vec::new();
            let mut late_dropouts = 0;
            // Capture packets of 480 frames against output blocks of 256.
            let (mut sent, mut rendered) = (0, 0);
            for block in 0..1_000 {
                let mut input = Vec::new();
                while sent + 480 <= rendered + 256 {
                    input.extend(tone(48_000, 200.0, 0.5, sent..sent + 480));
                    sent += 480;
                }
                let mut out = [[0.0; 2]; 256];
                let live = thru.process_block(&input, &mut out);
                rendered += 256;
                late_dropouts += usize::from(block > 50 && live < 256);
                heard.extend(out);
            }
            assert_eq!(late_dropouts, 0);
            assert!(rms(&heard[200_000..], 0) > 0.34);

            // The device goes away: a fade, then exact silence.
            let mut out = [[9.0; 2]; 256];
            for _ in 0..20 {
                thru.process_block(&[], &mut out);
                heard.extend(out);
            }
            assert_eq!(out, [[0.0; 2]; 256]);
            assert!(largest_step(&heard) < 0.08, "{}", largest_step(&heard));
        }

        // Thru does not keep old backlog as latency.
        {
            let mut thru = ThruProcessor::new(48_000, DvsConfig::default());
            let mut sent = 12_000;
            let mut out = [[0.0; 2]; 256];
            thru.process_block(&tone(48_000, 200.0, 0.5, 0..sent), &mut out);
            let mut heard = Vec::new();
            for _ in 0..200 {
                let input = tone(48_000, 200.0, 0.5, sent..sent + 256);
                sent += 256;
                assert_eq!(thru.process_block(&input, &mut out), 256);
                heard.extend(out);
            }
            assert!(
                thru.len <= 48 * (MIN_CUSHION_MS + EXCESS_MS),
                "{}",
                thru.len
            );
            assert!(largest_step(&heard) < 0.08);

            // More than the whole queue at once keeps the newest audio and stays in bounds.
            let flood = tone(48_000, 200.0, 0.5, 0..60_000);
            assert_eq!(thru.process_block(&flood, &mut out), 256);
        }

        // Thru resamples to both engine rates and starvation is time based.
        {
            for (capture_rate, engine_rate) in [
                (44_100, 44_100),
                (44_100, 48_000),
                (48_000, 44_100),
                (48_000, 48_000),
                (96_000, 44_100),
                (96_000, 48_000),
            ] {
                let measured = thru_tone_hz(capture_rate, engine_rate, 1_000.0);
                assert!(
                    (measured - 1_000.0).abs() < 1.0,
                    "{capture_rate} -> {engine_rate}: tone {measured} Hz"
                );
            }
            let starved_44 = starvation_reported_ms(44_100);
            let starved_48 = starvation_reported_ms(48_000);
            assert!(
                (starved_44 - 160.0).abs() < 1.0,
                "44.1 kHz starvation at {starved_44} ms"
            );
            assert!(
                (starved_48 - 160.0).abs() < 1.0,
                "48 kHz starvation at {starved_48} ms"
            );
        }
    }

    struct Rig {
        processor: CaptureProcessor,
        control: CaptureControl,
        frame: usize,
    }

    impl Rig {
        fn new(rate: u32) -> (Self, DvsCapture) {
            let (processor, mut control) = CaptureProcessor::new(CaptureFormat {
                sample_rate: rate,
                channels: 2,
            });
            let (feed, capture) = dvs_ring(rate);
            let attach = CaptureCommand::Attach {
                slot: 0,
                pair: ChannelPair::CH_1_2,
                sink: CaptureSink::Dvs(feed),
            };
            assert!(control.send(attach).is_ok());
            let rig = Self {
                processor,
                control,
                frame: 0,
            };
            (rig, capture)
        }

        fn feed(&mut self, frames: usize) {
            let rate = self.processor_rate();
            let input = tone(rate, 1_000.0, 0.5, self.frame..self.frame + frames);
            self.frame += frames;
            process_capture_block(&mut self.processor, &input);
        }

        fn processor_rate(&self) -> u32 {
            self.control.format.sample_rate
        }
    }

    fn sent(result: Result<(), DvsAudioCommand>) {
        assert!(result.is_ok(), "the command ring is full");
    }

    #[test]
    fn deck_decodes_and_returns_replaced_resources() {
        // A deck decodes passes through and notices lost audio.
        {
            let ([mut slot, mut other], mut control) = dvs_bus();
            let (mut rig, capture) = Rig::new(96_000);
            let format = TimecodeId::SeratoVinylA.format();
            assert!(slot.process_block(256, None).is_none());

            // THRU needs no decoder.
            sent(control.attach_capture(0, capture));
            slot.drain_commands();
            let mut out = vec![[9.0; 2]; 300];
            rig.feed(512);
            assert!(slot.process_block(256, Some(&mut out)).is_none());
            assert!(rms(&out[32..256], 0) > 0.3);
            assert!(out[256..].iter().all(|frame| *frame == [0.0; 2]));

            let (decoder, thru) =
                DvsBusControl::prepare_decoder(96_000, &format, DvsConfig::default());
            sent(control.set_decoder(0, decoder, thru));
            slot.drain_commands();
            let mut block = DvsBlock::default();
            for index in 0..200 {
                rig.feed(512);
                let thru_out = (index >= 100).then_some(&mut out[..]);
                block = slot.process_block(256, thru_out).expect("active");
            }
            assert!((block.velocity.abs() - 1.0).abs() < 0.01, "{block:?}");
            assert!(rms(&out[..256], 0) > 0.3);
            let telemetry = control.telemetry(0);
            assert_eq!(telemetry.snapshot().velocity, block.velocity);
            let sequence = telemetry.snapshot().sequence;

            // Reading does not use the points up, and other readers see the same ones.
            control.drain_retired();
            let points = control.read_scope_points(0, 128);
            assert_eq!(points.len(), 128);
            assert_eq!(control.scope_reader(0).read_points(128), points);
            assert!(points.iter().any(|point| point[0].hypot(point[1]) > 0.5));
            assert!(control.read_scope_points(1, 128).is_empty());

            // A full ring loses audio, which reaches both the block and telemetry. The surviving
            // audio is longer than one scratch slice.
            for _ in 0..60 {
                rig.feed(512);
            }
            let block = slot.process_block(256, None).expect("active");
            assert!(block.discontinuity);
            assert!(telemetry.snapshot().dropped_frames > 0);
            assert!(telemetry.snapshot().sequence > sequence);

            // A stalled device must not look like a record that keeps turning.
            let mut block = block;
            for _ in 0..400 {
                block = slot.process_block(256, None).expect("active");
            }
            assert!(
                block.confidence < 0.1 && block.velocity.abs() < 0.1,
                "{block:?}"
            );
            assert!(other.process_block(256, None).is_none());
        }

        // Replaced resources always return to the control side.
        {
            let ([mut slot, other], mut control) = dvs_bus();
            // No other test may share this table, because its references are counted.
            let format = TimecodeId::SeratoVinylB.format();
            let config = DvsConfig::default();
            let table = lfsr_table(&format);
            let kinds = |control: &mut DvsBusControl| -> String {
                control
                    .drain_retired()
                    .iter()
                    .map(|resource| match resource {
                        RetiredDvsResource::Capture(_) => 'c',
                        RetiredDvsResource::Decoder(_) => 'd',
                        RetiredDvsResource::Thru(_) => 't',
                        RetiredDvsResource::Scope(_) => 's',
                    })
                    .collect()
            };

            let decoders = Arc::strong_count(&table);
            for _ in 0..2 {
                let (decoder, thru) = DvsBusControl::prepare_decoder(48_000, &format, config);
                sent(control.set_decoder(0, decoder, thru));
                sent(control.attach_capture(0, dvs_ring(48_000).1));
            }
            assert_eq!(Arc::strong_count(&table), decoders + 2, "one shared table");
            sent(control.set_scope_enabled(0, true));
            slot.drain_commands();
            assert_eq!(Arc::strong_count(&table), decoders + 2, "nothing freed yet");
            assert_eq!(kinds(&mut control), "tdtcts");
            assert_eq!(Arc::strong_count(&table), decoders + 1);

            sent(control.detach_capture(0));
            slot.drain_commands();
            assert!(slot.process_block(64, None).is_none());
            assert_eq!(kinds(&mut control), "c");

            // With no room to retire, commands wait. A full command ring hands the command back.
            for _ in 0..2 {
                for _ in 0..COMMAND_SLOTS {
                    sent(control.attach_capture(0, dvs_ring(8_000).1));
                }
                slot.drain_commands();
            }
            assert!(!slot.commands.is_empty());
            while control.reset_decoder(0).is_ok() {}
            assert!(
                control
                    .attach_capture(0, dvs_ring(8_000).1)
                    .is_err_and(|command| matches!(command, DvsAudioCommand::AttachCapture { .. }))
            );
            control.drain_retired();
            slot.drain_commands();
            control.drain_retired();

            // Teardown returns what is attached and what never got installed.
            let (decoder, thru) = DvsBusControl::prepare_decoder(48_000, &format, config);
            sent(control.set_decoder(0, decoder, thru));
            drop(slot);
            drop(other);
            assert_eq!(kinds(&mut control), "cdtsdts");
            assert_eq!(Arc::strong_count(&table), decoders);
        }
    }

    fn thru_tone_hz(capture_rate: u32, engine_rate: u32, hz: f32) -> f32 {
        let mut thru =
            ThruProcessor::with_engine_rate(capture_rate, engine_rate, DvsConfig::default());
        let engine_block = engine_rate as usize / 100; // 10 ms
        let capture_block = capture_rate as usize / 100; // 10 ms
        let mut previous = 0.0f32;
        let mut crossings = 0usize;
        let mut measured_frames = 0usize;
        let mut peak = 0.0f32;
        for block in 0..150 {
            let input = tone(
                capture_rate,
                hz,
                0.3,
                block * capture_block..(block + 1) * capture_block,
            );
            let mut out = [[9.0f32; 2]; 480];
            let out = &mut out[..engine_block];
            let live = thru.process_block(&input, out);
            if block >= 20 {
                assert_eq!(
                    live, engine_block,
                    "{capture_rate} -> {engine_rate}: block {block} stopped early"
                );
                for frame in out.iter() {
                    peak = peak.max(frame[0].abs());
                    if (previous < 0.0 && frame[0] >= 0.0) || (previous > 0.0 && frame[0] <= 0.0) {
                        crossings += 1;
                    }
                    previous = frame[0];
                    measured_frames += 1;
                }
            }
        }
        assert!(peak > 0.1, "{capture_rate} -> {engine_rate}: peak {peak}");
        let duration = measured_frames as f32 / engine_rate as f32;
        crossings as f32 / (2.0 * duration)
    }

    fn starvation_reported_ms(engine_rate: u32) -> f32 {
        let ([mut slot, _other], mut control) = dvs_bus();
        control.set_engine_rate(engine_rate);
        slot.set_sample_rate(engine_rate);
        let format = TimecodeId::SeratoVinylA.format();
        let (decoder, thru) = DvsBusControl::prepare_decoder(96_000, &format, DvsConfig::default());
        sent(control.set_decoder(0, decoder, thru));
        let (feed, capture) = dvs_ring(96_000);
        sent(control.attach_capture(0, capture));
        slot.drain_commands();
        let _keep_feed = feed;
        let block = engine_rate as usize / 100; // 10 ms
        for count in 1..=100 {
            let result = slot.process_block(block, None).expect("decoder active");
            if result.discontinuity {
                return count as f32 * 1000.0 / 100.0;
            }
        }
        panic!("starvation never reported at {engine_rate} Hz");
    }
}
