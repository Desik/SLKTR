//! The real-time dub engine: four-way isolator, per-band echo/reverb sends, tape echo, reverb,
//! resonant filter, siren, master inserts and a limiter.
//!
//! Control values cross the UI/audio boundary through atomics; only the immutable track is
//! swapped with `arc-swap`. The render callback never allocates.
#![forbid(unsafe_code)]

use super::asio_guard;
use super::backspin::{BackspinCell, BackspinOrder};
use super::biquad::{Biquad, LinkwitzRiley, Smoothed};
use super::capture::{CaptureHost, CaptureState};
use super::clock::{ClockBus, ClockFrame, DeckClockInput, MasterClock};
use super::deck::{Deck, DeckDrive};
use super::deck_load::{DeckLoad, DeckLoadSlot, LandedDeckLoad};
use super::demo;
use super::devices::{DeviceLister, DeviceScan};
use super::dvs_bus::{
    DVS_DECKS, DvsBusControl, DvsCalibrateCmd, DvsDeckSlot, DvsReadHandles, dvs_bus,
};
use super::filter::{DubFilter, FilterLfo, FilterMode, LfoWave, SendBandpass, lfo_synced_hz};
use super::fx_rack::SoundSystemFxRack;
use super::input::{
    CAPTURE_MIC, DEFAULT_LIVE_BUFFER_MS, DEFAULT_LIVE_HPF_HZ, DEFAULT_LIVE_WIDTH_PCT,
    DEFAULT_MIC_BUFFER_MS, InputBus, InputDeviceInfo, LiveInputController, clamp_live_buffer_ms,
    clamp_live_hpf_hz, clamp_live_width_pct,
};
use super::inserts::Inserts;
use super::keylock::{KeylockAdapter, KeylockConfig};
use super::master::{LookaheadLimiter, MasterDcBlocker};
use super::meter::{MeterBus, MeterFrame};
use super::mic::MicChannel;
use super::output::OutputController;
use super::sampler::{PAD_COUNT, PadPlayMode, SampleBank, Sampler};
use super::siren::{Siren, SirenLfoShape, SirenWaveform};
use super::tape_echo::division_seconds;
use super::track::{ENGINE_RATE, ENGINE_RATES, PlaybackDecodeGuard, Track};
use super::transport::{AtomicDeckTransport, DeckTransportSnapshot, beat_jump_target_for_analysis};
use crate::params::{GAIN_MIN_DB, ParamId, ParamStore};
use crate::preset::PhonesOutput;
use crate::track_meta::TrackAnalysis;
use arc_swap::{ArcSwap, ArcSwapOption};
use rtrb::{Consumer, Producer, RingBuffer};
use slktr_core::audio::dvs::{
    DvsCalibrationState, DvsDeckSettings, DvsDriveAction, DvsMachineState, DvsMode,
    DvsTelemetrySnapshot,
};
use slktr_core::audio::output_matrix::BUS_CHANNELS;
use slktr_core::audio::routing::{AudioRoutingConfig, DeviceCapabilities, InputMode};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const BAND_COUNT: usize = 4;
pub const DECK_COUNT: usize = 2;
pub(crate) const RECORD_MAX_SECONDS: usize = 180;
const KILL_SMOOTH_COEFF: f32 = 0.035; // ~4 ms to 99.9% at 48 kHz
const PUNCH_SMOOTH_COEFF: f32 = 0.02; // ~4 ms de-click ramp at 48 kHz
const AUX_PUNCH_RAMP_SECONDS: f32 = 0.008;

/// Allocation-free raised-cosine gate for the Aux Punch input. Only the punched input is
/// faded, so echo and reverb tails ring out after release.
struct PunchEnvelope {
    phase: f32,
    target: f32,
    step: f32,
}

impl PunchEnvelope {
    fn new(sample_rate: f32) -> Self {
        let mut envelope = Self {
            phase: 0.0,
            target: 0.0,
            step: 0.0,
        };
        envelope.set_sample_rate(sample_rate);
        envelope
    }

    fn set_active(&mut self, active: bool) {
        self.target = if active { 1.0 } else { 0.0 };
    }

    fn set_sample_rate(&mut self, sample_rate: f32) {
        self.step = 1.0 / (AUX_PUNCH_RAMP_SECONDS * sample_rate.max(8_000.0)).max(1.0);
    }

    #[inline]
    fn next(&mut self) -> f32 {
        if self.phase < self.target {
            self.phase = (self.phase + self.step).min(self.target);
        } else if self.phase > self.target {
            self.phase = (self.phase - self.step).max(self.target);
        }
        if self.phase <= 0.0 {
            0.0
        } else if self.phase >= 1.0 {
            1.0
        } else {
            0.5 - 0.5 * (std::f32::consts::PI * self.phase).cos()
        }
    }
}
/// Headphone monitor ceiling, 0.5 dB below full scale.
pub(crate) const CUE_PROTECT_CEILING: f32 = 0.944;
const ORDER: Ordering = Ordering::Relaxed;
/// How often to look for a missing output device.
const OUTPUT_SCAN_INTERVAL: Duration = Duration::from_secs(2);
/// How often a waiting turntable input asks for a device scan, and after half a minute.
const INPUT_SCAN_INTERVAL: Duration = Duration::from_secs(2);
const INPUT_SCAN_SLOW_AFTER: Duration = Duration::from_secs(30);
const INPUT_SCAN_SLOW_INTERVAL: Duration = Duration::from_secs(5);

// Transfer a retirement reference *before* publication, while the producer is
// still a loader/control thread. Even a last voice released mid-block can then
// only decrement a count. No send, allocation or queue-full path in render.
//
// Budget: 16 resident pads + 16 in-flight/retired sample edits + 2 deck tracks
// and their retirements, plus retired SampleBank snapshots.
const PCM_SLOTS: usize = PAD_COUNT * 2 + DECK_COUNT * 2 + 8 + 64;

enum RetiredAsset {
    Track(Arc<Track>),
    Bank(Arc<SampleBank>),
    Analysis(Arc<TrackAnalysis>),
}

impl RetiredAsset {
    fn is_shared(&mut self) -> bool {
        match self {
            Self::Track(track) => Arc::strong_count(track) > 1,
            Self::Bank(bank) => Arc::strong_count(bank) > 1,
            Self::Analysis(analysis) => Arc::strong_count(analysis) > 1,
        }
    }

    #[cfg(test)]
    fn strong_count(&self) -> usize {
        match self {
            Self::Track(track) => Arc::strong_count(track),
            Self::Bank(bank) => Arc::strong_count(bank),
            Self::Analysis(analysis) => Arc::strong_count(analysis),
        }
    }

    fn same_ptr(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Track(a), Self::Track(b)) => Arc::ptr_eq(a, b),
            (Self::Bank(a), Self::Bank(b)) => Arc::ptr_eq(a, b),
            (Self::Analysis(a), Self::Analysis(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// Bounded retirement of assets published through `ArcSwap`/`ArcSwapOption`.
///
/// Producers reserve retirement pins *before* publication. A pin is extra ownership of the
/// asset itself, so the last render guard released on the audio thread can only decrement a
/// reference count; it can never run the asset destructor. Only off-thread `drain`/saturated
/// `protect_batch` calls reclaim pins after every guard and voice has released them.
struct PcmRetirement {
    retired: Mutex<Vec<RetiredAsset>>,
}

impl PcmRetirement {
    fn new() -> Self {
        Self {
            retired: Mutex::new(Vec::with_capacity(PCM_SLOTS)),
        }
    }

    fn protect_batch(&self, assets: Vec<RetiredAsset>) -> Result<(), String> {
        enum Outcome {
            Reserved,
            Retry,
            Full,
        }
        let mut remaining = Vec::with_capacity(assets.len());
        for asset in assets {
            if !remaining
                .iter()
                .any(|live: &RetiredAsset| live.same_ptr(&asset))
            {
                remaining.push(asset);
            }
        }
        loop {
            let mut released = Vec::new();
            let outcome = {
                let mut retired = self.retired.lock().unwrap_or_else(|e| e.into_inner());
                remaining.retain(|asset| !retired.iter().any(|live| live.same_ptr(asset)));
                if remaining.is_empty() {
                    Outcome::Reserved
                } else {
                    let mut index = 0;
                    while index < retired.len() {
                        if retired[index].is_shared() {
                            index += 1;
                        } else {
                            released.push(retired.swap_remove(index));
                        }
                    }
                    if retired.len() + remaining.len() <= PCM_SLOTS {
                        retired.extend(remaining.drain(..));
                        Outcome::Reserved
                    } else if released.is_empty() {
                        Outcome::Full
                    } else {
                        // Releasing a retired bank can drop the last references to its
                        // tracks. Drop outside the lock, then prune again for more capacity.
                        Outcome::Retry
                    }
                }
            };
            drop(released);
            match outcome {
                Outcome::Reserved => return Ok(()),
                Outcome::Retry => continue,
                Outcome::Full => {
                    return Err("audio retirement queue full; retry loading".into());
                }
            }
        }
    }

    fn protect_keylock(&self, adapter: Box<KeylockAdapter>) -> Result<(), String> {
        // The key-lock mutex is held while replacing, so no render guard exists for the old
        // adapter. It is dropped here on the control/loader thread, never on the audio thread.
        drop(adapter);
        Ok(())
    }

    fn drain(&self) {
        loop {
            let released = {
                let mut retired = self.retired.lock().unwrap_or_else(|e| e.into_inner());
                let mut released = Vec::new();
                let mut index = 0;
                while index < retired.len() {
                    if retired[index].is_shared() {
                        index += 1;
                    } else {
                        released.push(retired.swap_remove(index));
                    }
                }
                released
            };
            if released.is_empty() {
                break;
            }
            // Destructors run outside the retirement lock; releasing a bank may expose its
            // tracks as unshared on the next pass.
            drop(released);
        }
    }

    #[cfg(test)]
    fn pinned_len(&self) -> usize {
        self.retired.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    #[cfg(test)]
    fn pinned_strong_counts(&self) -> Vec<usize> {
        self.retired
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(RetiredAsset::strong_count)
            .collect()
    }
}

/// Cue transport selected by the output controller.
pub(crate) const CUE_ROUTE_OFF: u8 = 0;
pub(crate) const CUE_ROUTE_MAIN_CH34: u8 = 1;
pub(crate) const CUE_ROUTE_SEPARATE: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossfaderCurve {
    Blend,
    Cut,
    Linear,
}

impl CrossfaderCurve {
    pub fn from_choice(choice: usize) -> Self {
        match choice {
            1 => Self::Cut,
            2 => Self::Linear,
            _ => Self::Blend,
        }
    }
}

/// Equal-power blend at center; a sharp edge drop for cut.
///
/// At the last 0.1% of travel the far deck is snapped to a hard zero rather than trusting
/// the curve's floating-point endpoint (Blend's `cos(PI/2)` is ~6e-8, not zero). This is what
/// turns "almost muted" into a true full mute once the crossfader is parked at an edge.
#[inline]
pub(crate) fn crossfader_gains(position: f32, curve: CrossfaderCurve) -> [f32; 2] {
    let position = position.clamp(-1.0, 1.0);
    let mut gains = match curve {
        CrossfaderCurve::Linear => [(1.0 - position) * 0.5, (1.0 + position) * 0.5],
        CrossfaderCurve::Blend => {
            let angle = (position + 1.0) * std::f32::consts::FRAC_PI_4;
            [angle.cos(), angle.sin()]
        }
        CrossfaderCurve::Cut => {
            let sharp = |value: f32| value.clamp(0.0, 1.0).powi(4);
            let a = if position <= 0.0 {
                1.0
            } else {
                sharp(1.0 - position)
            };
            let b = if position >= 0.0 {
                1.0
            } else {
                sharp(1.0 + position)
            };
            [a, b]
        }
    };
    if position >= 0.999 {
        gains[0] = 0.0;
    } else if position <= -0.999 {
        gains[1] = 0.0;
    }
    gains
}

/// Applies symmetric edge cut-in lag (`0.0..=25.0` percent of total travel on each side) before
/// evaluating [`crossfader_gains`]. Zero cut-in reproduces [`crossfader_gains`] exactly.
#[inline]
pub(crate) fn crossfader_gains_with_cut_in(
    position: f32,
    curve: CrossfaderCurve,
    cut_in_pct: f32,
) -> [f32; 2] {
    let position = position.clamp(-1.0, 1.0);
    let dead = (cut_in_pct.clamp(0.0, 25.0) * 0.01) * 2.0;
    let effective = if dead <= 0.0 {
        position
    } else {
        let edge = 1.0 - dead;
        if position >= edge {
            1.0
        } else if position <= -edge {
            -1.0
        } else {
            position / edge
        }
    };
    crossfader_gains(effective, curve)
}

/// A smooth, monotonic headphone safety ceiling. Quiet signals pass untouched; the top of the
/// monitor range compresses into `CUE_PROTECT_CEILING` instead of hard clipping.
#[inline]
pub(crate) fn protect_cue(sample: f32) -> f32 {
    let ceiling = CUE_PROTECT_CEILING;
    let knee = ceiling * 0.7;
    let magnitude = sample.abs();
    if magnitude <= knee {
        return sample;
    }
    let over = (magnitude - knee) / (ceiling - knee);
    let soft = 1.0 - (-over).exp();
    sample.signum() * (knee + (ceiling - knee) * soft)
}

type SaveResult = Result<std::path::PathBuf, String>;

// push, frames and full run in render, so they must be bounded and allocation
// free. Only the export worker or shutdown path may touch the filesystem.
trait CaptureStore: Send + Sync + 'static {
    fn push(&mut self, stereo: [f32; 2]);
    fn frames(&self) -> usize;
    fn full(&self) -> bool;
    fn sample_rate(&self) -> u32;
    fn export(&self, path: &std::path::Path) -> Result<(), String>;
}

struct RamTake {
    samples: Vec<f32>,
    limit: usize,
    sample_rate: u32,
}

impl RamTake {
    #[cfg(test)]
    fn reserve(frames: usize) -> Result<Self, String> {
        Self::reserve_at(frames, ENGINE_RATE)
    }

    fn reserve_at(frames: usize, sample_rate: u32) -> Result<Self, String> {
        let limit = frames.checked_mul(2).ok_or("recording too large")?;
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(limit)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            samples,
            limit,
            sample_rate,
        })
    }
}

impl CaptureStore for RamTake {
    fn push(&mut self, stereo: [f32; 2]) {
        if !self.full() {
            self.samples.extend_from_slice(&stereo);
        }
    }

    fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    fn full(&self) -> bool {
        self.samples.len() == self.limit
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn export(&self, path: &std::path::Path) -> Result<(), String> {
        Engine::save_recording_at(path, &self.samples, self.sample_rate)
    }
}

enum TakeState<S> {
    Idle,
    Capturing(S),
    PendingSave(S),
    Writing(Arc<S>, std::thread::JoinHandle<SaveResult>),
}

pub(crate) struct TakeInfo {
    pub id: u64,
    pub seconds: f64,
    pub full: bool,
}

struct Recording<S = RamTake> {
    id: u64,
    state: TakeState<S>,
}

impl<S: CaptureStore> Recording<S> {
    fn new() -> Self {
        Self {
            id: 0,
            state: TakeState::Idle,
        }
    }

    fn start(&mut self, store: S) -> Result<(), String> {
        if !matches!(self.state, TakeState::Idle) {
            return Err("previous recording is still pending".into());
        }
        self.id += 1;
        self.state = TakeState::Capturing(store);
        Ok(())
    }

    fn stop(&mut self) -> Option<TakeInfo> {
        self.state = match std::mem::replace(&mut self.state, TakeState::Idle) {
            TakeState::Capturing(store) if store.frames() == 0 => TakeState::Idle,
            TakeState::Capturing(store) => TakeState::PendingSave(store),
            other => other,
        };
        let TakeState::PendingSave(store) = &self.state else {
            return None;
        };
        Some(TakeInfo {
            id: self.id,
            seconds: store.frames() as f64 / f64::from(store.sample_rate()),
            full: store.full(),
        })
    }

    fn discard(&mut self, id: u64) -> Option<S> {
        if id != self.id || !matches!(self.state, TakeState::PendingSave(_)) {
            return None;
        }
        let TakeState::PendingSave(store) = std::mem::replace(&mut self.state, TakeState::Idle)
        else {
            unreachable!()
        };
        Some(store)
    }

    fn write(&mut self, id: u64, path: std::path::PathBuf) -> Result<(), String> {
        if id != self.id || !matches!(self.state, TakeState::PendingSave(_)) {
            return Err("recording is no longer pending".into());
        }
        let TakeState::PendingSave(store) = std::mem::replace(&mut self.state, TakeState::Idle)
        else {
            unreachable!()
        };
        let take = Arc::new(store);
        let worker = take.clone();
        match std::thread::Builder::new()
            .name("wav-export".into())
            .spawn(move || {
                worker.export(&path)?;
                Ok(path)
            }) {
            Ok(job) => {
                self.state = TakeState::Writing(take, job);
                Ok(())
            }
            Err(error) => {
                self.state =
                    TakeState::PendingSave(Arc::into_inner(take).expect("worker did not start"));
                Err(error.to_string())
            }
        }
    }

    fn finish_write(&mut self, wait: bool) -> Option<SaveResult> {
        let TakeState::Writing(_, job) = &self.state else {
            return None;
        };
        if !wait && !job.is_finished() {
            return None;
        }
        let TakeState::Writing(take, job) = std::mem::replace(&mut self.state, TakeState::Idle)
        else {
            unreachable!()
        };
        let result = job
            .join()
            .unwrap_or_else(|_| Err("WAV writer stopped unexpectedly".into()));
        if result.is_err() {
            self.state = TakeState::PendingSave(Arc::into_inner(take).expect("writer joined"));
        }
        Some(result)
    }

    fn recover(&mut self, dir: &std::path::Path) -> Option<SaveResult> {
        self.finish_write(true);
        self.stop()?;
        let TakeState::PendingSave(store) = &self.state else {
            return None;
        };
        let result = write_recovery_wav(store, dir);
        if result.is_ok() {
            self.state = TakeState::Idle;
        }
        Some(result)
    }
}

/// One seek request packed into a word: kind (2 bits), wrapping sequence (14) and frame (48).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SeekRequest(u64);

#[derive(Clone, Copy)]
enum SeekKind {
    /// Lands directly.
    Hard = 1,
    /// Uses `Deck::seek_smoothed` while playing and lands directly while paused.
    Smoothed = 2,
}

impl SeekRequest {
    const EMPTY: Self = Self(u64::MAX);
    const FRAME_BITS: u32 = 48;
    const FRAME_MASK: u64 = (1 << Self::FRAME_BITS) - 1;

    fn new(kind: SeekKind, sequence: u32, frame: u64) -> Self {
        let sequence = u64::from(sequence & 0x3fff) << Self::FRAME_BITS;
        Self((kind as u64) << 62 | sequence | frame.min(Self::FRAME_MASK))
    }

    fn frame(self) -> Option<u64> {
        (self != Self::EMPTY).then_some(self.0 & Self::FRAME_MASK)
    }

    fn is_smoothed(self) -> bool {
        self.0 >> 62 == SeekKind::Smoothed as u64
    }
}

/// Latest-wins seek mailbox. It keeps a request until the audio thread has landed it, so control
/// code can always tell where the playhead is going. Audio stores the landed playhead before
/// releasing `EMPTY`; control acquires the cell first, so it never pairs `EMPTY` with an older
/// playhead.
struct SeekMailbox {
    cell: AtomicU64,
    sequence: AtomicU32,
}

impl SeekMailbox {
    fn new() -> Self {
        Self {
            cell: AtomicU64::new(SeekRequest::EMPTY.0),
            sequence: AtomicU32::new(0),
        }
    }

    fn load(&self) -> SeekRequest {
        SeekRequest(self.cell.load(Ordering::Acquire))
    }

    fn request(&self, kind: SeekKind, frame: u64) -> SeekRequest {
        SeekRequest::new(kind, self.sequence.fetch_add(1, ORDER), frame)
    }

    fn post(&self, kind: SeekKind, frame: u64) {
        self.cell
            .store(self.request(kind, frame).0, Ordering::Release);
    }

    /// Posts only if `seen` is still current, else returns the newer value.
    fn replace(&self, seen: SeekRequest, kind: SeekKind, frame: u64) -> Result<(), SeekRequest> {
        self.cell
            .compare_exchange(
                seen.0,
                self.request(kind, frame).0,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map(drop)
            .map_err(SeekRequest)
    }

    #[cfg(test)]
    fn clear(&self) {
        self.cell.store(SeekRequest::EMPTY.0, Ordering::Release);
    }

    /// Audio side: empties the cell unless a newer request replaced `landed`.
    fn consume(&self, landed: SeekRequest) {
        let _ = self.cell.compare_exchange(
            landed.0,
            SeekRequest::EMPTY.0,
            Ordering::Release,
            Ordering::Relaxed,
        );
    }
}

struct DeckShared {
    playing: AtomicBool,
    track_ended: AtomicBool,
    position: AtomicU64,
    /// Pending seek or jump. Play/pause state is never changed by it.
    seek: SeekMailbox,
    track: ArcSwapOption<Track>,
    /// Latest tag/audio analysis for the clock. Published by the UI/worker, never mutated here.
    analysis: ArcSwapOption<TrackAnalysis>,
    analysis_write: Mutex<()>,
    load_generation: AtomicU64,
    /// Load in progress plus outcomes the UI has not taken. Never locked by the audio thread.
    load: Mutex<DeckLoadSlot>,
    backspin: BackspinCell,
    /// Lock-free transport snapshot written only by the audio thread after each block.
    transport: Arc<AtomicDeckTransport>,
    /// One-shot Instant Doubles requests consumed by the audio thread at the next block.
    micro_fade_in: AtomicBool,
    snap_pitch: AtomicBool,
}

impl DeckShared {
    fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            track_ended: AtomicBool::new(false),
            position: AtomicU64::new(0),
            seek: SeekMailbox::new(),
            track: ArcSwapOption::empty(),
            analysis: ArcSwapOption::empty(),
            analysis_write: Mutex::new(()),
            load_generation: AtomicU64::new(0),
            load: Mutex::new(DeckLoadSlot::default()),
            backspin: BackspinCell::default(),
            transport: Arc::new(AtomicDeckTransport::new()),
            micro_fade_in: AtomicBool::new(false),
            snap_pitch: AtomicBool::new(false),
        }
    }

    /// Where the playhead is, or is about to be: a queued or unlanded seek, else the published
    /// position.
    fn effective_position(&self) -> u64 {
        // The mailbox must be read first; see `SeekMailbox`.
        self.seek
            .load()
            .frame()
            .unwrap_or_else(|| self.position.load(ORDER))
    }

    /// The rate that this deck's frame positions count: the loaded track's own.
    fn track_rate(&self) -> u32 {
        self.track
            .load()
            .as_ref()
            .map_or(ENGINE_RATE, |track| track.sample_rate())
    }

    fn frame_at(&self, seconds: f64) -> u64 {
        (seconds * f64::from(self.track_rate())).round() as u64
    }

    fn load_slot(&self) -> MutexGuard<'_, DeckLoadSlot> {
        self.load.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Shared {
    /// The rate this engine renders at. It changes only while no stream is running.
    sample_rate: AtomicU32,
    rendered_frames: AtomicU64,
    fader_muted: [AtomicBool; DECK_COUNT],
    // Transient deck-local wash targets, independent of the shared music and master filters.
    wash_hz: [AtomicU32; DECK_COUNT],
    // Which deck (0 = A, 1 = B) is locked audible when `ParamId::SINGLE_DECK_MODE` is true.
    single_deck_side: AtomicU8,
    pub params: Arc<ParamStore>,
    decks: [DeckShared; DECK_COUNT],
    /// Runtime-only momentary FX paddles. Never serialized and never a `ParamId`.
    fx_hold: [AtomicBool; DECK_COUNT],
    /// Runtime-only momentary Push-to-Talk state. Never serialized and never a `ParamId`.
    mic_ptt_hold: AtomicBool,
    /// Runtime-only Mic jitter-buffer target in ms (default 15 ms for low-latency voice).
    mic_buf_ms: AtomicU32,
    pub(crate) meters: MeterBus,
    clock: ClockBus,
    /// Lazily built key-lock adapters. The audio callback takes a non-blocking `try_lock` once
    /// per block; replacement happens on the control/worker thread and old adapters retire there.
    keylock: [Mutex<Option<Box<KeylockAdapter>>>; DECK_COUNT],
    keylock_generation: [AtomicU64; DECK_COUNT],
    /// Serializes sampler-bank snapshots so concurrent pad commits merge without losing edits.
    samples_write: Mutex<()>,
    samples: ArcSwap<SampleBank>,
    pcm: PcmRetirement,
    triggers: [AtomicU64; PAD_COUNT],
    sampler_stop_all: AtomicU64,
    sampler_cue_cmd: AtomicU64,
    sampler_cue_gen: AtomicU64,
    sampler_cue_active: AtomicU8,
    sampler_loop_mask: AtomicU16,
    sampler_selected_pad: AtomicU8,
    sampler_playhead: AtomicU32,
    /// Runtime-only per-deck LIVE conditioning: buffer target ms, HPF cutoff Hz (0 = OFF) and
    /// stereo width percent. Never serialized and never a `ParamId`.
    live_buf_ms: [AtomicU32; DECK_COUNT],
    live_hpf_hz: [AtomicU32; DECK_COUNT],
    live_width_pct: [AtomicU32; DECK_COUNT],
    /// Runtime-only software phono correction per LIVE deck.
    live_riaa: [AtomicBool; DECK_COUNT],
    /// Incremented by Global Stop so the render callback flushes echo/reverb tails.
    fx_tail_clear: AtomicU64,
    recording: Mutex<Recording>,
    // Read progress without taking the callback's recording lock.
    recorded_frames: AtomicU64,
}

impl Shared {
    pub(crate) fn new(params: Arc<ParamStore>) -> Self {
        Self {
            params,
            sample_rate: AtomicU32::new(ENGINE_RATE),
            decks: std::array::from_fn(|_| DeckShared::new()),
            fx_hold: std::array::from_fn(|_| AtomicBool::new(false)),
            mic_ptt_hold: AtomicBool::new(false),
            mic_buf_ms: AtomicU32::new(DEFAULT_MIC_BUFFER_MS.to_bits()),
            meters: MeterBus::new(),
            clock: ClockBus::new(),
            keylock: std::array::from_fn(|_| Mutex::new(None)),
            keylock_generation: std::array::from_fn(|_| AtomicU64::new(0)),
            samples_write: Mutex::new(()),
            samples: ArcSwap::from_pointee(SampleBank::empty()),
            pcm: PcmRetirement::new(),
            triggers: std::array::from_fn(|_| AtomicU64::new(0)),
            sampler_stop_all: AtomicU64::new(0),
            sampler_cue_cmd: AtomicU64::new(0),
            sampler_cue_gen: AtomicU64::new(0),
            sampler_cue_active: AtomicU8::new(u8::MAX),
            sampler_loop_mask: AtomicU16::new(0),
            sampler_selected_pad: AtomicU8::new(0),
            sampler_playhead: AtomicU32::new((-1.0f32).to_bits()),
            live_buf_ms: std::array::from_fn(|_| AtomicU32::new(DEFAULT_LIVE_BUFFER_MS.to_bits())),
            live_hpf_hz: std::array::from_fn(|_| AtomicU32::new(DEFAULT_LIVE_HPF_HZ.to_bits())),
            live_width_pct: std::array::from_fn(|_| {
                AtomicU32::new(DEFAULT_LIVE_WIDTH_PCT.to_bits())
            }),
            live_riaa: Default::default(),
            fx_tail_clear: AtomicU64::new(0),
            recording: Mutex::new(Recording::new()),
            rendered_frames: AtomicU64::new(0),
            fader_muted: Default::default(),
            wash_hz: Default::default(),
            single_deck_side: AtomicU8::new(0),
            recorded_frames: AtomicU64::new(0),
        }
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate.load(ORDER)
    }

    /// Publishes the mixer's new rate. The output controller calls it with [`Dsp::set_sample_rate`]
    /// while no stream renders. Returns true when the rate changed.
    pub(crate) fn publish_sample_rate(&self, rate: u32) -> bool {
        let old = self.sample_rate.swap(rate, ORDER);
        if old == rate {
            return false;
        }
        // Rendered time must not jump, and a running take cannot mix two rates.
        let rendered = self.rendered_frames.load(ORDER) as f64 * f64::from(rate) / f64::from(old);
        self.rendered_frames.store(rendered as u64, ORDER);
        self.recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stop();
        true
    }

    /// Sets one deck's runtime FX-hold paddle. The gate is `FX enabled XOR held`, so holding
    /// punches wet when FX is off and the clean dry bypass when FX is on.
    pub(crate) fn set_deck_fx_hold(&self, deck: usize, held: bool) {
        if let Some(state) = self.fx_hold.get(deck) {
            state.store(held, ORDER);
        }
    }

    /// Sets the runtime-only Push-to-Talk hold state for the Mic channel.
    pub(crate) fn set_mic_ptt_hold(&self, held: bool) {
        self.mic_ptt_hold.store(held, ORDER);
    }

    #[allow(dead_code)]
    pub(crate) fn mic_ptt_held(&self) -> bool {
        self.mic_ptt_hold.load(ORDER)
    }

    #[cfg(test)]
    pub(crate) fn set_deck_track(&self, deck: usize, track: Track) {
        self.decks[deck].track.store(Some(Arc::new(track)));
        self.decks[deck].position.store(0, ORDER);
        self.decks[deck].seek.clear();
    }

    #[cfg(test)]
    pub(crate) fn set_track(&self, track: Track) {
        self.set_deck_track(0, track);
    }

    #[cfg(test)]
    pub(crate) fn set_deck_playing(&self, deck: usize, playing: bool) {
        self.decks[deck].playing.store(playing, ORDER);
    }

    #[cfg(test)]
    pub(crate) fn set_playing(&self, playing: bool) {
        self.set_deck_playing(0, playing);
    }

    #[cfg(test)]
    pub(crate) fn deck_position_frames(&self, deck: usize) -> u64 {
        self.decks[deck].position.load(ORDER)
    }

    #[cfg(test)]
    pub(crate) fn deck_position_seconds(&self, deck: usize) -> f64 {
        self.deck_position_frames(deck) as f64 / f64::from(self.decks[deck].track_rate())
    }

    #[cfg(test)]
    pub(crate) fn position_frames(&self) -> u64 {
        self.deck_position_frames(0)
    }

    #[cfg(test)]
    pub(crate) fn meter_values(&self) -> MeterFrame {
        self.meters.take()
    }

    #[cfg(test)]
    pub(crate) fn set_sample(&self, slot: usize, track: Track) {
        if slot >= PAD_COUNT {
            return;
        }
        self.replace_sample(slot, Some(track)).unwrap();
    }

    fn replace_sample(&self, slot: usize, track: Option<Track>) -> Result<(), String> {
        if slot >= PAD_COUNT {
            return Err(format!("sample slot {slot} is out of range"));
        }
        let replacement = track.map(Arc::new);
        let _write = self.samples_write.lock().unwrap_or_else(|e| e.into_inner());
        let current = self.samples.load_full();
        let mut slots = current.slots.clone();
        slots[slot] = replacement.clone();
        let new_bank = Arc::new(SampleBank { slots });
        // Reserve every retirement pin before publishing the new bank. The old bank is pinned
        // too (deduplicated if it already is), so a render guard releasing after the swap can
        // never run destructors on the audio thread.
        let mut pins = Vec::with_capacity(3);
        pins.push(RetiredAsset::Bank(current));
        pins.push(RetiredAsset::Bank(new_bank.clone()));
        if let Some(track) = &replacement {
            pins.push(RetiredAsset::Track(track.clone()));
        }
        self.pcm.protect_batch(pins)?;
        self.samples.store(new_bank);
        Ok(())
    }

    fn publish_deck_analysis(&self, deck: usize, analysis: Option<Arc<TrackAnalysis>>) -> bool {
        let Some(state) = self.decks.get(deck) else {
            return false;
        };
        let _write = state
            .analysis_write
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let current = state.analysis.load_full();
        let mut pins = Vec::with_capacity(2);
        if let Some(old) = current {
            pins.push(RetiredAsset::Analysis(old));
        }
        if let Some(new) = &analysis {
            pins.push(RetiredAsset::Analysis(new.clone()));
        }
        if !pins.is_empty() && self.pcm.protect_batch(pins).is_err() {
            // Never publish an unpinned analysis: keep the previous value so reader guards
            // can never become the last owner.
            return false;
        }
        state.analysis.store(analysis);
        true
    }

    fn deck_transport_snapshot(&self, deck: usize) -> DeckTransportSnapshot {
        self.decks
            .get(deck)
            .map_or_else(DeckTransportSnapshot::default, |state| {
                state.transport.snapshot()
            })
    }

    /// Clones the source deck's shared decoded track, analysis, pitch/keylock and live playhead
    /// onto the other deck without re-decoding. See [`Engine::instant_double`].
    fn instant_double(&self, source_deck: usize) -> Result<TrackSummary, String> {
        if source_deck >= DECK_COUNT {
            return Err(format!("deck {source_deck} is out of range"));
        }
        let target_deck = 1 - source_deck;
        let source = &self.decks[source_deck];
        let track = source
            .track
            .load_full()
            .ok_or_else(|| "No track loaded on source deck".to_owned())?;
        let snapshot = self.deck_transport_snapshot(source_deck);
        let playhead = source.effective_position();
        let pitch_percent = self.params.get(ParamId::DECK_PITCHES[source_deck]);
        self.params
            .set(ParamId::DECK_PITCHES[target_deck], pitch_percent);
        let key_lock = self.params.get_bool(ParamId::DECK_KEY_LOCKS[source_deck]);
        self.params
            .set_bool(ParamId::DECK_KEY_LOCKS[target_deck], key_lock);
        let keylock = if key_lock {
            Engine::prepare_keylock(
                target_deck,
                &track,
                playhead,
                (1.0 + pitch_percent / 100.0).clamp(0.5, 2.0),
                self.sample_rate(),
            )
        } else {
            None
        };

        let target = &self.decks[target_deck];
        let summary = TrackSummary::from_track(&track);
        {
            // Serialize publication with any in-flight decode on the target deck and supersede
            // its request so a stale worker cannot overwrite the clone.
            let mut load = target.load_slot();
            let current_track = target.track.load_full();
            let mut pins = Vec::with_capacity(2);
            pins.push(RetiredAsset::Track(track.clone()));
            if let Some(old) = current_track {
                pins.push(RetiredAsset::Track(old));
            }
            self.pcm.protect_batch(pins)?;
            load.supersede();
            {
                let mut slot = self.keylock[target_deck]
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let old = std::mem::replace(&mut *slot, keylock);
                if let Some(old) = old {
                    let _ = self.pcm.protect_keylock(old);
                }
                self.keylock_generation[target_deck].fetch_add(1, ORDER);
            }
            self.wash_hz[target_deck].store(0, ORDER);
            target.position.store(playhead, ORDER);
            target.seek.post(SeekKind::Hard, playhead);
            target.track_ended.store(false, ORDER);
            target.track.store(Some(track));
            target.load_generation.fetch_add(1, ORDER);
            target.backspin.reset();
            target.snap_pitch.store(true, ORDER);
            target.micro_fade_in.store(true, ORDER);
            target.playing.store(snapshot.is_playing, ORDER);
        }

        let analysis = source.analysis.load_full();
        let _ = self.publish_deck_analysis(target_deck, analysis);
        Ok(summary)
    }

    /// Moves a deck's playhead by `beats` using the analysis BPM or `fallback_bpm`. Playing decks
    /// use the anti-click smoothed seek; paused decks land directly on the next block.
    fn beat_jump_deck(&self, deck: usize, beats: i32, fallback_bpm: Option<f64>) -> bool {
        let Some(state) = self.decks.get(deck) else {
            return false;
        };
        let Some(track) = state.track.load_full() else {
            return false;
        };
        let analysis = state.analysis.load_full();
        // Build on a queued or unlanded jump; recompute if another request wins the race.
        let mut seen = state.seek.load();
        loop {
            let current = seen.frame().unwrap_or_else(|| state.position.load(ORDER));
            let Some(target) = beat_jump_target_for_analysis(
                current,
                track.frames(),
                beats,
                analysis.as_deref(),
                fallback_bpm,
                track.sample_rate(),
            ) else {
                return false;
            };
            state.track_ended.store(false, ORDER);
            match state.seek.replace(seen, SeekKind::Smoothed, target) {
                Ok(()) => return true,
                Err(newer) => seen = newer,
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn trigger_sample_now(&self, slot: usize) {
        if slot < PAD_COUNT {
            self.triggers[slot].fetch_add(1, ORDER);
        }
    }

    #[cfg(test)]
    pub(crate) fn set_deck_live(&self, deck: usize, live: bool) {
        if deck < DECK_COUNT {
            self.params
                .set(ParamId::DECK_SOURCES[deck], if live { 1.0 } else { 0.0 });
        }
    }

    #[cfg(test)]
    pub(crate) fn set_deck_position(&self, deck: usize, frame: u64) {
        if deck < DECK_COUNT {
            self.decks[deck].position.store(frame, ORDER);
            self.decks[deck].seek.post(SeekKind::Hard, frame);
        }
    }

    #[cfg(test)]
    pub(crate) fn set_deck_cue_seconds(&self, deck: usize, seconds: f32) {
        if deck < DECK_COUNT {
            self.params
                .set(ParamId::DECK_CUE_POINTS[deck], seconds.max(0.0));
        }
    }

    /// Starts a backspin on the next block. False when one is already under way.
    pub(crate) fn request_backspin(&self, deck: usize) -> bool {
        let state = &self.decks[deck];
        let accepted = state.backspin.request();
        if accepted {
            state.playing.store(false, ORDER);
            state.track_ended.store(false, ORDER);
        }
        accepted
    }

    /// PLAY ends a backspin and hands back to forward playback.
    pub(crate) fn play_out_of_backspin(&self, deck: usize) {
        self.decks[deck].backspin.cancel();
        self.decks[deck].playing.store(true, ORDER);
    }

    pub(crate) fn is_backspinning(&self, deck: usize) -> bool {
        self.decks
            .get(deck)
            .is_some_and(|state| state.backspin.is_active())
    }

    #[cfg(test)]
    pub(crate) fn deck_is_playing(&self, deck: usize) -> bool {
        self.decks
            .get(deck)
            .is_some_and(|state| state.playing.load(ORDER))
    }
}

#[derive(Clone, Debug)]
pub struct TrackSummary {
    pub name: String,
    pub duration: f64,
}

impl TrackSummary {
    pub fn from_track(track: &Track) -> Self {
        Self {
            name: track.name().to_owned(),
            duration: track.duration(),
        }
    }
}

pub struct OutputSelection {
    pub device: Option<String>,
    pub phones_output: PhonesOutput,
    pub note: String,
    pub phones_note: String,
}

pub struct Engine {
    shared: Arc<Shared>,
    writing: AtomicBool,
    output: Mutex<OutputController>,
    input: Arc<Mutex<LiveInputController>>,
    dvs: Mutex<DvsBusControl>,
    dvs_handles: DvsReadHandles,
    /// Background enumeration shared by every UI list, modal and IPC snapshot.
    device_scan: Mutex<DeviceScan>,
    /// When the capture controller last asked for a background scan while an input waits.
    input_scan_at: Mutex<Option<Instant>>,
    /// Input list handed to the capture controller without touching `cpal` on the UI thread.
    input_device_cache: Arc<Mutex<Vec<InputDeviceInfo>>>,
    /// Set while a finished cache is being delivered to the audio modal, so that refresh does
    /// not start another scan from inside the poll handler.
    defer_next_device_refresh: AtomicBool,
    output_scan: Mutex<OutputScan>,
    /// Present while a saved ASIO driver is still starting after launch.
    asio_start: Mutex<Option<asio_guard::StartGuard>>,
    /// The driver that was skipped at launch, until the UI has told the user.
    skipped_asio: Mutex<Option<String>>,
    /// Lets the driver load at launch again after the user applied an output.
    skip_reset: Mutex<asio_guard::SkipReset>,
    /// The rate the inputs and key-lock were set up for.
    input_rate: AtomicU32,
}

type ListOutputs = fn() -> Vec<DeviceCapabilities>;

/// Lists output devices on a worker thread, because that can take long enough to stall the UI.
struct OutputScan {
    /// `None` where no device can come back: headless runs and tests.
    list: Option<ListOutputs>,
    running: Option<mpsc::Receiver<Vec<DeviceCapabilities>>>,
    started: Option<Instant>,
}

impl OutputScan {
    fn new(list: Option<ListOutputs>) -> Self {
        Self {
            list,
            running: None,
            started: None,
        }
    }

    /// Returns a finished list once. Otherwise starts the next scan when one is due, or `now`.
    fn poll(&mut self, now: bool) -> Option<Vec<DeviceCapabilities>> {
        if let Some(running) = &self.running {
            let result = running.try_recv();
            if !matches!(result, Err(mpsc::TryRecvError::Empty)) {
                self.running = None;
            }
            return result.ok();
        }
        let list = self.list?;
        let waiting = self
            .started
            .is_some_and(|started| started.elapsed() < OUTPUT_SCAN_INTERVAL);
        if now || !waiting {
            self.started = Some(Instant::now());
            let (send, receive) = mpsc::channel();
            self.running = std::thread::Builder::new()
                .name("slktr-output-scan".into())
                .spawn(move || {
                    let _ = send.send(list());
                })
                .is_ok()
                .then_some(receive);
        }
        None
    }
}

// The direct host helpers stay available for diagnostics and tests. UI paths read the cache.
const _: fn() -> Vec<super::output::OutputDevice> = super::output::output_devices;
const _: fn(Option<&str>) -> Vec<super::output::OutputDevice> =
    super::output::phones_output_devices;
const _: fn(Option<&str>, bool) -> bool = super::output::supports_main_ch34;

fn is_asio(device: &DeviceCapabilities) -> bool {
    slktr_core::asio_detect::AudioBackend::from_host(&device.host).is_asio()
}

fn output_devices_from(devices: &[DeviceCapabilities]) -> Vec<super::output::OutputDevice> {
    devices
        .iter()
        // ASIO drivers are chosen in the audio settings, which check them before use.
        .filter(|device| device.output_channels > 0 && !is_asio(device))
        .map(|device| super::output::OutputDevice {
            id: (!device.id.is_empty()).then(|| device.id.clone()),
            name: device.name.clone(),
            is_default: device.default_output,
            channels: device.output_channels,
        })
        .collect()
}

fn phones_output_devices_from(
    main_device: Option<&str>,
    devices: &[DeviceCapabilities],
) -> Vec<super::output::OutputDevice> {
    let excluded = main_device.map(str::to_owned).or_else(|| {
        devices
            .iter()
            .find(|device| device.default_output)
            .map(|device| device.name.clone())
    });
    let mut outputs = output_devices_from(devices);
    if let Some(excluded) = excluded {
        outputs.retain(|device| device.name != excluded);
    }
    outputs
}

fn main_supports_ch34_from(
    device_name: Option<&str>,
    headless: bool,
    devices: &[DeviceCapabilities],
) -> bool {
    if headless {
        return false;
    }
    let endpoint = match device_name {
        Some(name) => devices
            .iter()
            .find(|device| device.output_channels > 0 && device.name == name),
        None => devices
            .iter()
            .find(|device| device.output_channels > 0 && device.default_output),
    };
    endpoint.is_some_and(|device| {
        device.output_channels >= 4
            && ENGINE_RATES
                .iter()
                .any(|rate| device.sample_rates.contains(rate))
    })
}

fn output_catalog_from(
    selected: Option<&str>,
    endpoint_name: Option<&str>,
    headless: bool,
    devices: &[DeviceCapabilities],
) -> (
    Vec<super::output::OutputDevice>,
    Vec<super::output::OutputDevice>,
    bool,
) {
    let outputs = output_devices_from(devices);
    let excluded = selected.or(endpoint_name);
    let phones = outputs
        .iter()
        .filter(|device| excluded.is_none_or(|name| device.name != name))
        .cloned()
        .collect();
    let main_has_four = match selected {
        Some(name) => outputs
            .iter()
            .find(|device| device.name == name)
            .is_some_and(|device| device.channels >= 4),
        None => outputs
            .iter()
            .find(|device| device.is_default)
            .is_some_and(|device| device.channels >= 4),
    };
    let main_ch34 = main_has_four && main_supports_ch34_from(selected, headless, devices);
    (outputs, phones, main_ch34)
}

/// Derives the capture controller's list from the same enumeration as the audio matrix.
fn input_devices_from(devices: &[DeviceCapabilities]) -> Vec<InputDeviceInfo> {
    devices
        .iter()
        .filter(|device| device.input_channels > 0)
        .map(|device| InputDeviceInfo {
            name: device.name.clone(),
            is_default: device.default_input,
            id: (!device.id.is_empty()).then(|| device.id.clone()),
            channels: device.input_channels.min(32),
            sample_rate: if device.sample_rates.contains(&ENGINE_RATE) {
                ENGINE_RATE
            } else {
                device.sample_rates.first().copied().unwrap_or(ENGINE_RATE)
            },
        })
        .collect()
}

#[cfg(test)]
fn test_device_capabilities() -> DeviceCapabilities {
    DeviceCapabilities {
        id: "test-default".to_owned(),
        name: "Test Audio Device".to_owned(),
        host: "test".to_owned(),
        input_channels: 4,
        output_channels: 6,
        default_input: true,
        default_output: true,
        sample_rates: vec![44_100, 48_000],
        buffer_frames_min: Some(64),
        buffer_frames_max: Some(4096),
    }
}

/// The capture mode that gives a deck what its DVS mode needs.
pub(crate) fn input_mode_for(mode: DvsMode) -> InputMode {
    match mode {
        DvsMode::Int => InputMode::Live,
        DvsMode::Abs | DvsMode::Rel => InputMode::Dvs,
        DvsMode::Thru => InputMode::Thru,
    }
}

impl Engine {
    pub fn new(params: Arc<ParamStore>) -> Self {
        let (engine, _) = Self::new_with_output(params, AudioRoutingConfig::default(), false);
        let _ = engine.load_demo();
        engine
    }

    /// Boots the engine directly on the saved output routing so startup opens
    /// the audio stream once instead of opening System Default and immediately reopening.
    pub fn new_with_output(
        params: Arc<ParamStore>,
        routing: AudioRoutingConfig,
        headless: bool,
    ) -> (Self, OutputSelection) {
        let shared = Arc::new(Shared::new(params));
        let (producer_a, consumer_a) = super::input::input_ring();
        let (producer_b, consumer_b) = super::input::input_ring();
        let (producer_mic, consumer_mic) = super::input::input_ring();
        let stats_a = Arc::new(super::input::InputStats::default());
        let stats_b = Arc::new(super::input::InputStats::default());
        let stats_mic = Arc::new(super::input::InputStats::default());
        // The controller reads its device list from a cache after the first boot read. Later
        // scans replace the cache on the background worker and refresh the controller without
        // asking `cpal` again on a UI or poll path.
        let mut capture_host = CaptureHost::system();
        let initial_inputs = (capture_host.list)();
        let input_device_cache = Arc::new(Mutex::new(initial_inputs));
        {
            let cache = input_device_cache.clone();
            capture_host.list = Box::new(move || {
                cache
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone()
            });
        }
        let input = Arc::new(Mutex::new(LiveInputController::new(
            [producer_a, producer_b, producer_mic],
            [stats_a.clone(), stats_b.clone(), stats_mic.clone()],
            capture_host,
        )));
        let (dvs_slots, dvs_control) = dvs_bus();
        let dvs_handles = dvs_control.read_handles();
        let dsp = Dsp::new_with_dvs(
            [
                InputBus::new(consumer_a, stats_a),
                InputBus::new(consumer_b, stats_b),
            ],
            InputBus::new(consumer_mic, stats_mic),
            dvs_slots,
        );
        let mut controller = OutputController::new(shared.clone(), dsp, headless);
        // A saved ASIO driver loads into this process. If it ended an earlier launch, skip it.
        let guard_dir = (!headless && !cfg!(test)).then(crate::preset::config_dir);
        let mut asio_start = None;
        let mut skipped_asio = None;
        if let Some(dir) = &guard_dir
            && let Some(device) = &routing.master.device
            && super::devices::backend_of(device).is_asio()
        {
            match asio_guard::begin(dir, device) {
                asio_guard::Launch::Start(guard) => asio_start = guard,
                asio_guard::Launch::Skip => skipped_asio = Some(device.name.clone()),
            }
        }
        controller.open_saved(shared.clone(), routing, skipped_asio.is_some());
        if !controller.plays_asio() {
            // It was refused without a crash, so there is nothing left to guard.
            asio_start = None;
        }
        let selection = Self::output_selection(&controller);
        let output = Mutex::new(controller);

        #[cfg(test)]
        let device_scan = DeviceScan::seeded(vec![test_device_capabilities()]);
        #[cfg(not(test))]
        let device_scan = {
            let list: DeviceLister =
                Arc::new(|| super::devices::enumerate(super::devices::Scope::All));
            DeviceScan::new(Some(list))
        };

        let engine = Self {
            asio_start: Mutex::new(asio_start),
            skipped_asio: Mutex::new(skipped_asio),
            skip_reset: Mutex::new(asio_guard::SkipReset::new(guard_dir)),
            input_rate: AtomicU32::new(ENGINE_RATE),
            shared,
            writing: AtomicBool::new(false),
            output,
            input,
            dvs: Mutex::new(dvs_control),
            dvs_handles,
            device_scan: Mutex::new(device_scan),
            input_scan_at: Mutex::new(None),
            input_device_cache,
            defer_next_device_refresh: AtomicBool::new(false),
            output_scan: Mutex::new(OutputScan::new(
                (!headless && !cfg!(test))
                    .then_some(|| super::devices::enumerate(super::devices::Scope::Outputs)),
            )),
        };
        // Kick off the initial catalog scan so the first menu or modal open already has a
        // cache and never waits for a host enumeration on the UI thread.
        engine.request_device_scan();
        engine.follow_output_rate();
        // The caller decides whether optional demo synthesis is needed after the persisted
        // session has been inspected, so a real library can skip it during startup.
        eprintln!("slktr audio: {}", engine.output_note());
        (engine, selection)
    }

    fn output_note(&self) -> String {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .note()
    }

    /// Puts a track on the deck directly, outside the load queue.
    fn publish_track(
        shared: &Shared,
        deck: usize,
        track: Track,
        autoplay: bool,
        prepare_keylock: bool,
    ) -> Result<TrackSummary, String> {
        let track = Arc::new(track);
        let keylock = prepare_keylock
            .then(|| Self::prepare_keylock(deck, &track, 0, 1.0, shared.sample_rate()))
            .flatten();
        let _load = shared.decks[deck].load_slot();
        Self::replace_track(shared, deck, track, keylock, autoplay)
    }

    /// Lands a decoded track if `request` is still the deck's current load. Its identity becomes
    /// available to the UI in the same step.
    fn land_requested_track(
        shared: &Shared,
        deck: usize,
        track: Track,
        prepare_keylock: bool,
        request: u64,
    ) -> Result<TrackSummary, String> {
        let track = Arc::new(track);
        // Decoding and key-lock preparation stay outside the guard.
        let keylock = prepare_keylock
            .then(|| Self::prepare_keylock(deck, &track, 0, 1.0, shared.sample_rate()))
            .flatten();
        let mut load = shared.decks[deck].load_slot();
        // Read here, not at request time: Global Stop may have cancelled it meanwhile.
        let autoplay = load
            .current(request)
            .ok_or_else(|| "Superseded deck load".to_owned())?
            .autoplay
            // A LIVE deck never plays its file, so it cannot start by itself back in FILE.
            && !shared.params.get_bool(ParamId::DECK_SOURCES[deck]);
        let summary = Self::replace_track(shared, deck, track, keylock, autoplay)?;
        load.land(request, summary.clone());
        Ok(summary)
    }

    fn prepare_keylock(
        deck: usize,
        track: &Arc<Track>,
        initial_position: u64,
        initial_rate: f32,
        engine_rate: u32,
    ) -> Option<Box<KeylockAdapter>> {
        match KeylockAdapter::new(
            track.clone(),
            KeylockConfig {
                source_frames: track.frames(),
                initial_position,
                initial_rate,
                initially_enabled: false,
                output_sample_rate: engine_rate,
            },
        ) {
            Ok(adapter) => {
                eprintln!(
                    "slktr audio: deck {} key-lock prepared ({} frame latency, {} frame seek re-prime)",
                    if deck == 0 { "A" } else { "B" },
                    adapter.latency_frames(),
                    adapter.reprime_frames()
                );
                Some(Box::new(adapter))
            }
            Err(error) => {
                eprintln!("slktr audio: key-lock prepare failed: {error}");
                None
            }
        }
    }

    /// The caller holds the deck's load slot, which serializes publication. The audio callback
    /// never takes that lock.
    fn replace_track(
        shared: &Shared,
        deck: usize,
        track: Arc<Track>,
        keylock: Option<Box<KeylockAdapter>>,
        autoplay: bool,
    ) -> Result<TrackSummary, String> {
        let summary = TrackSummary::from_track(&track);
        let state = &shared.decks[deck];
        let current_track = state.track.load_full();
        let mut pins = Vec::with_capacity(2);
        pins.push(RetiredAsset::Track(track.clone()));
        if let Some(old) = current_track {
            pins.push(RetiredAsset::Track(old));
        }
        shared.pcm.protect_batch(pins)?;
        // The clock must never follow the new track with the old one's beat grid.
        if !shared.publish_deck_analysis(deck, None) {
            return Err("could not retire the previous track analysis".into());
        }
        {
            let mut slot = shared.keylock[deck]
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let old = std::mem::replace(&mut *slot, keylock);
            if let Some(old) = old {
                let _ = shared.pcm.protect_keylock(old);
            }
            shared.keylock_generation[deck].fetch_add(1, ORDER);
        }
        shared.wash_hz[deck].store(0, ORDER);
        state.position.store(0, ORDER);
        state.seek.post(SeekKind::Hard, 0);
        state.playing.store(autoplay, ORDER);
        state.track_ended.store(false, ORDER);
        state.track.store(Some(track));
        state.load_generation.fetch_add(1, ORDER);
        state.backspin.reset();
        Ok(summary)
    }

    pub fn load_demo(&self) -> Result<TrackSummary, String> {
        self.load_demo_deck(0)
    }

    pub fn load_demo_deck(&self, deck: usize) -> Result<TrackSummary, String> {
        if deck >= DECK_COUNT {
            return Err(format!("deck {deck} is out of range"));
        }
        let track = demo::make_at(self.sample_rate())?;
        Self::publish_track(&self.shared, deck, track, false, false)
    }

    pub fn load_track(&self, path: impl AsRef<std::path::Path>) -> Result<TrackSummary, String> {
        self.load_track_deck(0, path)
    }

    pub fn load_track_deck(
        &self,
        deck: usize,
        path: impl AsRef<std::path::Path>,
    ) -> Result<TrackSummary, String> {
        if deck >= DECK_COUNT {
            return Err(format!("deck {deck} is out of range"));
        }
        let track = {
            let _decode_guard = PlaybackDecodeGuard::enter();
            Track::decode_file_at(path, self.sample_rate(), || false)?.track
        };
        Self::publish_track(&self.shared, deck, track, true, true)
    }

    /// Decodes a file on a worker thread and lands it on the deck. Returns the request id. A
    /// background load is refused while another is in progress; a refusal changes nothing.
    pub(crate) fn request_deck_load(&self, deck: usize, load: DeckLoad) -> Result<u64, String> {
        Self::request_deck_load_shared(&self.shared, deck, load)
    }

    fn request_deck_load_shared(
        shared: &Arc<Shared>,
        deck: usize,
        load: DeckLoad,
    ) -> Result<u64, String> {
        let Some(state) = shared.decks.get(deck) else {
            return Err(format!("deck {deck} is out of range"));
        };
        let (request, start_worker) = state.load_slot().begin(load)?;
        if start_worker {
            let worker_shared = shared.clone();
            if let Err(error) = std::thread::Builder::new()
                .name(format!("deck-{deck}-decode"))
                .spawn(move || Self::run_deck_decode_worker(worker_shared, deck))
            {
                state.load_slot().worker_failed_to_start();
                return Err(error.to_string());
            }
        }
        Ok(request)
    }

    fn run_deck_decode_worker(shared: Arc<Shared>, deck: usize) {
        let state = &shared.decks[deck];
        loop {
            let Some((request, path)) = state.load_slot().next_job() else {
                return;
            };
            let started = Instant::now();
            let mut file_decode_ms = 0.0;
            let mut lock_or_ipc_ms = 0.0;
            let result = {
                let _decode_guard = PlaybackDecodeGuard::enter();
                let decode_started = Instant::now();
                Track::decode_file_at(&path, shared.sample_rate(), || {
                    state.load_slot().current(request).is_none()
                })
                .and_then(|decoded| {
                    file_decode_ms = decode_started.elapsed().as_secs_f64() * 1000.0;
                    let details = (
                        decoded.source_frames,
                        decoded.source_rate,
                        decoded.source_channels,
                        decoded.track.frames(),
                        decoded.track.overview_arc().len(),
                    );
                    let land_started = Instant::now();
                    let landed =
                        Self::land_requested_track(&shared, deck, decoded.track, true, request);
                    lock_or_ipc_ms = land_started.elapsed().as_secs_f64() * 1000.0;
                    landed.map(|summary| (summary, details))
                })
            };
            let label = if deck == 0 { "A" } else { "B" };
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            match result {
                Ok((summary, (frames, rate, channels, output, buckets))) => eprintln!(
                    "slktr audio: deck {label} loaded '{}' in {ms:.1} ms (file_decode_ms={file_decode_ms:.1}, lock_or_ipc_ms={lock_or_ipc_ms:.1}, {frames} source frames @ {rate} Hz x{channels} -> {output} output frames, {buckets} overview buckets)",
                    summary.name
                ),
                // A superseded load is not reported; the next pass picks up its successor.
                Err(error) => {
                    if state.load_slot().fail(request, error.clone()) {
                        eprintln!(
                            "slktr audio: deck {label} failed to load '{}' after {ms:.1} ms: {error}",
                            path.display()
                        );
                    }
                }
            }
        }
    }

    /// Global Stop: a load in progress still lands, but paused.
    pub fn cancel_load_autoplay(&self, deck: usize) {
        if let Some(state) = self.shared.decks.get(deck) {
            state.load_slot().cancel_autoplay();
        }
    }

    /// The identity of a track that landed since the last call.
    pub(crate) fn take_landed_deck_load(&self, deck: usize) -> Option<LandedDeckLoad> {
        self.shared.decks.get(deck)?.load_slot().take_landed()
    }

    /// True while the deck holds a track whose identity has not been taken yet.
    pub fn deck_load_landed(&self, deck: usize) -> bool {
        self.shared
            .decks
            .get(deck)
            .is_some_and(|state| state.load_slot().has_landed())
    }

    /// The newest load whose outcome has not been taken yet.
    pub fn unsettled_deck_load(&self, deck: usize) -> Option<u64> {
        self.shared.decks.get(deck)?.load_slot().unsettled_request()
    }

    /// Reads the load in progress, if any, under the slot's lock.
    pub(crate) fn with_loading_deck<T>(
        &self,
        deck: usize,
        read: impl FnOnce(&DeckLoad) -> T,
    ) -> Option<T> {
        self.shared.decks.get(deck)?.load_slot().loading().map(read)
    }

    /// Files that will become the deck's track, before the UI has adopted them.
    pub fn incoming_deck_paths(&self, deck: usize) -> Vec<std::path::PathBuf> {
        self.shared.decks.get(deck).map_or_else(Vec::new, |state| {
            let slot = state.load_slot();
            slot.incoming_paths().map(Into::into).collect()
        })
    }

    pub fn deck_loading(&self, deck: usize) -> bool {
        self.shared
            .decks
            .get(deck)
            .is_some_and(|state| state.load_slot().loading().is_some())
    }

    pub fn is_loading(&self) -> bool {
        self.deck_loading(0)
    }

    pub fn deck_load_generation(&self, deck: usize) -> u64 {
        self.shared
            .decks
            .get(deck)
            .map_or(0, |state| state.load_generation.load(ORDER))
    }

    pub fn load_generation(&self) -> u64 {
        self.deck_load_generation(0)
    }

    /// Read-only handle to a deck's lock-free transport cell (audio thread is the sole writer).
    pub fn deck_transport(&self, deck: usize) -> Option<Arc<AtomicDeckTransport>> {
        self.shared
            .decks
            .get(deck)
            .map(|state| state.transport.clone())
    }

    /// Consistent snapshot of a deck's transport; defaults when `deck` is out of range.
    pub fn deck_transport_snapshot(&self, deck: usize) -> DeckTransportSnapshot {
        self.shared.deck_transport_snapshot(deck)
    }

    /// Instant Doubles: clones the source deck's decoded track, analysis, pitch/keylock and live
    /// playhead onto the other deck without re-decoding, then arms a snapped pitch and a 4 ms
    /// click-free fade-in for its next render block.
    pub fn instant_double(&self, source_deck: usize) -> Result<TrackSummary, String> {
        self.shared.instant_double(source_deck)
    }

    /// Beat Jump: moves a deck's playhead by `beats` using its analysis BPM (or `fallback_bpm`),
    /// with the anti-click seek ramp while playing. Returns false when the deck is invalid, has
    /// no track, or no BPM is available.
    pub fn beat_jump_deck(&self, deck: usize, beats: i32, fallback_bpm: Option<f64>) -> bool {
        let jumped = self.shared.beat_jump_deck(deck, beats, fallback_bpm);
        if jumped && deck < DECK_COUNT {
            self.notify_dvs_transport_jump(deck);
        }
        jumped
    }

    pub fn take_deck_load_error(&self, deck: usize) -> Option<String> {
        self.shared.decks.get(deck)?.load_slot().take_error()
    }

    pub(crate) fn take_deck_load_failure(&self, deck: usize) -> Option<(u64, String)> {
        self.shared.decks.get(deck)?.load_slot().take_failed()
    }

    pub fn take_load_error(&self) -> Option<String> {
        self.take_deck_load_error(0)
    }

    pub fn seek_deck_seconds(&self, deck: usize, seconds: f64) {
        let duration = self.duration_deck_seconds(deck);
        if duration <= 0.0 || deck >= DECK_COUNT {
            return;
        }
        let seconds = seconds.clamp(0.0, duration);
        let frame = self.shared.decks[deck].frame_at(seconds);
        self.shared.decks[deck].track_ended.store(false, ORDER);
        self.shared.decks[deck].seek.post(SeekKind::Hard, frame);
        self.notify_dvs_transport_jump(deck);
    }

    /// Jumps to a cue position without changing the play/pause state. Playing decks use the
    /// anti-click `Deck::seek_smoothed` ramp; paused decks land directly because no samples are
    /// rendered until PLAY. Returns false for an invalid deck or missing/non-finite position.
    pub fn seek_deck_smoothed(&self, deck: usize, seconds: f64) -> bool {
        if deck >= DECK_COUNT || !seconds.is_finite() {
            return false;
        }
        let duration = self.duration_deck_seconds(deck);
        if duration <= 0.0 {
            return false;
        }
        let seconds = seconds.clamp(0.0, duration);
        let frame = self.shared.decks[deck].frame_at(seconds);
        let state = &self.shared.decks[deck];
        state.track_ended.store(false, ORDER);
        state.seek.post(SeekKind::Smoothed, frame);
        self.notify_dvs_transport_jump(deck);
        true
    }

    pub fn seek_seconds(&self, seconds: f64) {
        self.seek_deck_seconds(0, seconds);
    }

    pub fn set_deck_cue(&self, deck: usize) {
        if deck < DECK_COUNT {
            let seconds = self.position_deck_seconds(deck) as f32;
            self.shared
                .params
                .set(ParamId::DECK_CUE_POINTS[deck], seconds);
        }
    }

    pub fn jump_deck_cue(&self, deck: usize) {
        if deck < DECK_COUNT {
            let cue = f64::from(self.shared.params.get(ParamId::DECK_CUE_POINTS[deck]));
            self.seek_deck_seconds(deck, cue);
        }
    }

    /// Cached output endpoints for menus. Returns at once and schedules a background refresh.
    pub fn output_devices(&self) -> Vec<super::output::OutputDevice> {
        let mut scan = self
            .device_scan
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        scan.request();
        output_devices_from(scan.devices())
    }

    /// Cached headphone endpoints for menus. Returns at once and schedules a background refresh.
    pub fn phones_output_devices(&self) -> Vec<super::output::OutputDevice> {
        let main = self
            .output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .endpoint_name()
            .map(str::to_owned);
        let mut scan = self
            .device_scan
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        scan.request();
        phones_output_devices_from(main.as_deref(), scan.devices())
    }

    /// Whether the active main OUT can supply channels 3/4 on the same clock. Uses the cached
    /// device list, so opening a menu never queries the host.
    pub fn main_supports_ch34(&self) -> bool {
        let (selected, headless) = {
            let output = self
                .output
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (output.selected().map(str::to_owned), output.headless())
        };
        let mut scan = self
            .device_scan
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        scan.request();
        main_supports_ch34_from(selected.as_deref(), headless, scan.devices())
    }

    /// The open main stream's channel count.
    pub fn main_output_channels(&self) -> u16 {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .main_channels()
    }

    pub fn output_device(&self) -> Option<String> {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .selected()
            .map(str::to_owned)
    }

    pub fn phones_output(&self) -> PhonesOutput {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .phones_output()
    }

    pub fn phones_note(&self) -> String {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .phones_note()
    }

    fn output_selection(output: &super::output::OutputController) -> OutputSelection {
        OutputSelection {
            device: output.selected().map(str::to_owned),
            phones_output: output.phones_output(),
            note: output.status(),
            phones_note: output.phones_note(),
        }
    }

    /// Rebuilds the output stream on the existing `Shared` and `Dsp` state.
    ///
    /// A missing or failed named device falls back to System Default; the returned note explains
    /// the fallback for the footer. The current dedicated phone route is re-applied when possible.
    pub fn switch_output_device(&self, device: Option<String>) -> OutputSelection {
        let mut output = self
            .output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let phones = output.phones_output();
        output.allow_asio();
        output.reopen(self.shared.clone(), device, phones);
        let selection = Self::output_selection(&output);
        drop(output);
        self.follow_output_rate();
        self.output_applied();
        selection
    }

    /// Selects the dedicated headphone route.
    ///
    /// `Off` and a second device can be swapped without touching the main stream. Entering or
    /// leaving `MainCh34` rebuilds the main stream because its channel count changes. A phone
    /// device that fails to open leaves the main stream running and falls back to `Off`.
    pub fn switch_phones_output(&self, phones: PhonesOutput) -> OutputSelection {
        let main_ch34_supported = phones != PhonesOutput::MainCh34 || self.main_supports_ch34();
        let mut output = self
            .output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if output.phones_output() == phones && phones != PhonesOutput::Off {
            return Self::output_selection(&output);
        }
        if phones == PhonesOutput::MainCh34 && !main_ch34_supported {
            output.fall_back_phones(
                "PHONES OUT MAIN CH 3/4 unavailable (main OUT has fewer than 4 channels); using OFF / SPLIT"
                    .to_owned(),
            );
            return Self::output_selection(&output);
        }
        let rebuild_main =
            output.phones_output() == PhonesOutput::MainCh34 || phones == PhonesOutput::MainCh34;
        if rebuild_main {
            let device = output.selected().map(str::to_owned);
            output.reopen(self.shared.clone(), device, phones);
        } else {
            output.set_phones(phones);
        }
        let selection = Self::output_selection(&output);
        drop(output);
        self.follow_output_rate();
        selection
    }

    /// Cached output catalog for boot: derives the outputs, phones list and Main Ch 3/4
    /// availability from the background snapshot. Never enumerates on the caller thread.
    pub fn output_catalog(
        &self,
    ) -> (
        Vec<super::output::OutputDevice>,
        Vec<super::output::OutputDevice>,
        bool,
    ) {
        let (selected, endpoint_name, headless) = self.output_route_names();
        let mut scan = self
            .device_scan
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        scan.request();
        output_catalog_from(
            selected.as_deref(),
            endpoint_name.as_deref(),
            headless,
            scan.devices(),
        )
    }

    /// The same catalog as [`Self::output_catalog`], without scheduling a new scan.
    pub(crate) fn cached_output_catalog(
        &self,
    ) -> (
        Vec<super::output::OutputDevice>,
        Vec<super::output::OutputDevice>,
        bool,
    ) {
        let (selected, endpoint_name, headless) = self.output_route_names();
        let scan = self
            .device_scan
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        output_catalog_from(
            selected.as_deref(),
            endpoint_name.as_deref(),
            headless,
            scan.devices(),
        )
    }

    fn output_route_names(&self) -> (Option<String>, Option<String>, bool) {
        let output = self
            .output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            output.selected().map(str::to_owned),
            output.endpoint_name().map(str::to_owned),
            output.headless(),
        )
    }

    /// Returns the cached host audio devices (inputs, outputs and full-duplex capabilities).
    /// `refresh` schedules a background scan; the call returns immediately and never waits.
    pub fn audio_devices_capabilities(&self, refresh: bool) -> (u64, Vec<DeviceCapabilities>) {
        let mut scan = self
            .device_scan
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if refresh && !self.defer_next_device_refresh.swap(false, Ordering::AcqRel) {
            scan.request();
        }
        let mut devices = scan.devices().to_vec();
        super::devices::fill_known_asio(&mut devices);
        (scan.generation(), devices)
    }

    /// Brings the inputs, timecode and key-lock to the mixer's rate after the output was opened.
    ///
    /// Tracks and pads stay loaded: they keep their own rate and play at the right speed.
    fn follow_output_rate(&self) {
        let rate = self.sample_rate();
        if self.input_rate.swap(rate, ORDER) == rate {
            return;
        }
        self.lock_dvs().set_engine_rate(rate);
        self.lock_input().set_engine_rate(rate);
        for deck in 0..DECK_COUNT {
            let old = self.shared.keylock[deck]
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            let had_keylock = old.is_some();
            if let Some(old) = old {
                let _ = self.shared.pcm.protect_keylock(old);
            }
            self.shared.keylock_generation[deck].fetch_add(1, ORDER);
            if had_keylock {
                self.rebuild_keylock(deck, rate);
            }
        }
    }

    /// Prepares key-lock for the loaded track again on a worker. The deck plays without it until
    /// then.
    fn rebuild_keylock(&self, deck: usize, rate: u32) {
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new()
            .name(format!("deck-{deck}-keylock"))
            .spawn(move || {
                let state = &shared.decks[deck];
                let Some(track) = state.track.load_full() else {
                    return;
                };
                let position = state.effective_position();
                let Some(adapter) = Self::prepare_keylock(deck, &track, position, 1.0, rate) else {
                    return;
                };
                // The load slot serializes this with a track that lands meanwhile.
                let _load = state.load_slot();
                let current = state.track.load_full();
                if shared.sample_rate() != rate
                    || !current.is_some_and(|current| Arc::ptr_eq(&current, &track))
                {
                    return;
                }
                let mut slot = shared.keylock[deck]
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if slot.is_none() {
                    *slot = Some(adapter);
                    shared.keylock_generation[deck].fetch_add(1, ORDER);
                }
            });
    }

    /// Ends the launch guard, and an applied retry, once the ASIO driver has really played. Call it on every UI tick.
    pub(crate) fn settle_asio_start(&self) {
        let mut guard = self
            .asio_start
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_some() && self.rendered_seconds() >= asio_guard::PROVEN_AFTER.as_secs_f64() {
            *guard = None;
        }
        drop(guard);
        self.settle_skip_reset();
    }

    /// The user chose an output, and opening it did not end SLKTR.
    fn output_applied(&self) {
        self.skip_reset
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .applied(self.rendered_seconds());
        self.settle_skip_reset();
    }

    fn settle_skip_reset(&self) {
        let mut reset = self
            .skip_reset
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if reset.is_pending() {
            let plays_asio = self
                .output
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .plays_asio();
            reset.settle(plays_asio, self.rendered_seconds());
        }
    }

    /// Whether the saved ASIO driver is left alone until the user applies an output.
    pub(crate) fn skips_asio(&self) -> bool {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .skips_asio()
    }

    /// The message about an ASIO driver that was skipped at launch, once.
    pub(crate) fn take_skipped_asio_notice(&self) -> Option<String> {
        self.skipped_asio
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
            .map(|driver| asio_guard::skipped_notice(&driver))
    }

    /// Starts a background catalog scan when idle. True while a scan is running.
    pub fn request_device_scan(&self) -> bool {
        let mut scan = self
            .device_scan
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        scan.request();
        scan.is_running()
    }

    /// Checks for a finished background scan without blocking. New devices also update the
    /// capture controller's list so a device picked from a menu resolves on the next sync.
    pub fn poll_device_scan(&self) -> bool {
        let devices = {
            let mut scan = self
                .device_scan
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !scan.poll() {
                return false;
            }
            scan.devices().to_vec()
        };
        *self
            .input_device_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = input_devices_from(&devices);
        self.lock_input().refresh_devices();
        true
    }

    /// Lets the next explicit refresh return the finished cache without starting another scan.
    pub(crate) fn serve_cached_device_refresh(&self) {
        self.defer_next_device_refresh
            .store(true, Ordering::Release);
    }

    pub fn audio_device_generation(&self) -> u64 {
        self.device_scan
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .generation()
    }

    /// Applies a full multi-channel audio routing configuration to outputs and capture slots.
    pub fn apply_audio_routing(
        &self,
        routing: AudioRoutingConfig,
    ) -> Result<OutputSelection, String> {
        routing.validate()?;
        let selection = {
            let mut output = self
                .output
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            output.apply_routing(self.shared.clone(), routing.clone())?;
            Self::output_selection(&output)
        };
        self.follow_output_rate();
        self.output_applied();
        {
            let mut input = self.lock_input();
            input.set_assignment(0, routing.decks[0].clone());
            input.set_assignment(1, routing.decks[1].clone());
            input.set_assignment(CAPTURE_MIC, routing.mic.clone());
            input.sync();
        }
        Ok(selection)
    }

    pub fn set_booth_gain_db(&self, db: f32) {
        let mut output = self
            .output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        output.set_booth_gain_db(db);
    }

    pub fn audio_wanted_routing(&self) -> AudioRoutingConfig {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .wanted()
            .clone()
    }

    pub(crate) fn audio_active_outputs(&self) -> super::output::ActiveOutputs {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .active()
    }

    pub fn audio_hotplug_state(&self) -> slktr_core::audio::routing::HotplugState {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .hotplug()
    }

    pub fn audio_xrun_count(&self) -> u64 {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .xrun_count()
    }

    pub fn audio_realtime_denied(&self) -> bool {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .realtime_denied()
    }

    pub fn take_audio_device_changed(&self) -> bool {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take_device_changed()
    }

    /// Returns to the wanted outputs once they are connected again. Call it on every control
    /// tick: while something is missing it lists the devices every two seconds in the background,
    /// or at once when `devices_changed`. Returns the new routing when streams were reopened.
    pub fn restore_output_if_needed(&self, devices_changed: bool) -> Option<OutputSelection> {
        let needs_restore = {
            let output = self
                .output
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            output.hotplug() != slktr_core::audio::routing::HotplugState::Ready
        };
        let mut scan = self
            .output_scan
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !needs_restore {
            // The next loss must not wait, nor act on a list made before it.
            scan.running = None;
            scan.started = None;
            return None;
        }
        let devices = scan.poll(devices_changed)?;
        drop(scan);
        let mut output = self
            .output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !output.restore(self.shared.clone(), &devices) {
            return None;
        }
        let selection = Self::output_selection(&output);
        drop(output);
        self.follow_output_rate();
        Some(selection)
    }

    /// Skips ASIO as after a crashed launch, with its record in `dir`. Returns the record.
    #[cfg(test)]
    pub(crate) fn skip_asio_for_test(&self, dir: &std::path::Path) -> std::path::PathBuf {
        *self.skip_reset.lock().unwrap() = asio_guard::SkipReset::new(Some(dir.to_path_buf()));
        asio_guard::skip_for_test(dir)
    }

    #[cfg(test)]
    pub(crate) fn list_outputs_with(&self, list: fn() -> Vec<DeviceCapabilities>) {
        *self.output_scan.lock().unwrap() = OutputScan::new(Some(list));
    }

    /// Replaces the background device scanner and clears both caches, for deterministic tests.
    #[cfg(test)]
    pub(crate) fn set_device_scan_for_test(&self, list: DeviceLister) {
        *self.device_scan.lock().unwrap() = DeviceScan::new(Some(list));
        self.defer_next_device_refresh
            .store(false, Ordering::Release);
        self.input_device_cache.lock().unwrap().clear();
        self.lock_input().refresh_devices();
    }

    #[cfg(test)]
    pub(crate) fn use_capture_host(&self, host: CaptureHost) {
        self.lock_input().use_host(host);
    }

    /// Stops the output and renders one block on the calling thread instead.
    #[cfg(test)]
    pub(crate) fn render_stopped(&self, output: &mut [f32]) {
        let mut controller = self.output.lock().unwrap();
        controller.stop();
        controller.render_stopped(&self.shared, output);
    }

    /// Whether [`Self::apply_audio_routing`] would cut sound on any output for `routing`.
    pub(crate) fn routing_interrupts_output(&self, routing: &AudioRoutingConfig) -> bool {
        self.output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .interrupts_output(routing)
    }

    /// Whether a deck is sounding or about to: playing its file, driven by a moving record, or
    /// passing its input through.
    pub(crate) fn deck_in_use(&self, deck: usize) -> bool {
        let deck = deck.min(DECK_COUNT - 1);
        if self.is_playing_deck(deck) || self.deck_source_live(deck) {
            return true;
        }
        match self.dvs_effective_mode(deck) {
            DvsMode::Int => false,
            // The record moves the deck without PLAY.
            DvsMode::Abs | DvsMode::Rel => self.shared.decks[deck].transport.snapshot().is_playing,
            DvsMode::Thru => true,
        }
    }

    pub fn set_input_assignment(
        &self,
        slot: usize,
        assignment: slktr_core::audio::routing::InputAssignment,
    ) -> Result<(), CaptureState> {
        let mut input = self.lock_input();
        input.set_assignment(slot, assignment);
        input.sync();
        let state = input.state(slot);
        if state.is_failure() {
            return Err(state.clone());
        }
        Ok(())
    }

    pub(crate) fn take_dvs_capture(&self, slot: usize) -> Option<super::cpal_input::DvsCapture> {
        self.lock_input().take_dvs_capture(slot)
    }

    /// Returns lock-free handles for IPC connection threads to answer `dvs.telemetry` directly.
    pub(crate) fn dvs_read_handles(&self) -> DvsReadHandles {
        self.dvs_handles.clone()
    }

    fn lock_dvs(&self) -> MutexGuard<'_, DvsBusControl> {
        self.dvs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Applies updated DVS settings for one deck. Opens or closes its capture stream to match the
    /// mode, whether the deck is on FILE or LIVE, and prepares a decoder off the audio thread
    /// when the timecode format or the capture stream changed.
    pub(crate) fn configure_dvs_deck(&self, deck: usize, settings: DvsDeckSettings) {
        let deck = deck.min(DECK_COUNT - 1);
        let settings = settings.sanitized();

        let capture = {
            let mut input = self.lock_input();
            input.set_mode(deck, input_mode_for(settings.mode));
            input.sync();
            input.take_dvs_capture(deck)
        };
        if let Some(capture) = capture {
            self.attach_dvs_capture(deck, capture, settings);
        } else {
            let (format, rate) = {
                let dvs = self.lock_dvs();
                (dvs.decoder_format(deck), dvs.capture_rate(deck))
            };
            if settings.mode != DvsMode::Int && format != Some(settings.format) {
                self.install_dvs_decoder(deck, rate.unwrap_or(ENGINE_RATE), settings);
            }
        }

        let mut dvs = self.lock_dvs();
        let _ = dvs.configure_machine(deck, settings);
    }

    /// Hands a new capture ring to the audio thread, with a decoder for that ring's sample rate.
    fn attach_dvs_capture(
        &self,
        deck: usize,
        capture: super::cpal_input::DvsCapture,
        settings: DvsDeckSettings,
    ) {
        let rate = capture.sample_rate();
        let _ = self.lock_dvs().attach_capture(deck, capture);
        self.install_dvs_decoder(deck, rate, settings);
    }

    fn install_dvs_decoder(&self, deck: usize, rate: u32, settings: DvsDeckSettings) {
        let (decoder, thru) = DvsBusControl::prepare_decoder(
            rate,
            &settings.format.format(),
            settings.to_dvs_config(),
        );
        let _ = self.lock_dvs().set_decoder(deck, decoder, thru);
    }

    /// Notifies the DVS state machine of a user cue, hot cue, beat jump, or loop trigger so ABS
    /// mode automatically switches to REL.
    pub(crate) fn notify_dvs_transport_jump(&self, deck: usize) {
        let deck = deck.min(DECK_COUNT - 1);
        let _ = self.lock_dvs().transport_jump(deck);
    }

    /// Sends a calibration command (`Start`, `Cancel`, `Reset`) to one deck's audio-thread
    /// calibrator.
    pub(crate) fn calibrate_dvs_deck(&self, deck: usize, cmd: DvsCalibrateCmd) {
        let deck = deck.min(DECK_COUNT - 1);
        let _ = self.lock_dvs().calibrate(deck, cmd);
    }

    /// Frees retired DVS resources off the audio thread and attaches any newly opened capture ring.
    pub(crate) fn poll_dvs_bus(&self, settings: &[DvsDeckSettings; DECK_COUNT]) {
        for (deck, deck_settings) in settings.iter().enumerate() {
            if let Some(capture) = self.take_dvs_capture(deck) {
                self.attach_dvs_capture(deck, capture, deck_settings.sanitized());
            }
        }
        let _ = self.lock_dvs().drain_retired();
    }

    pub(crate) fn dvs_effective_mode(&self, deck: usize) -> DvsMode {
        self.dvs_handles.status[deck.min(DECK_COUNT - 1)].effective_mode()
    }

    pub(crate) fn dvs_calibration_state(&self, deck: usize) -> DvsCalibrationState {
        self.dvs_handles.status[deck.min(DECK_COUNT - 1)].calibration()
    }

    pub(crate) fn dvs_telemetry_snapshot(&self, deck: usize) -> DvsTelemetrySnapshot {
        self.dvs_handles.telemetry[deck.min(DECK_COUNT - 1)].snapshot()
    }

    pub fn cached_live_input_devices(&self) -> Vec<InputDeviceInfo> {
        let input = self
            .input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        input.devices()
    }

    /// Cached input endpoints for menus. Returns at once and schedules a background refresh.
    pub fn live_input_devices(&self) -> Vec<InputDeviceInfo> {
        self.request_device_scan();
        self.cached_live_input_devices()
    }

    pub fn set_deck_input_device(
        &self,
        deck: usize,
        name: Option<String>,
    ) -> Result<(), CaptureState> {
        if deck >= DECK_COUNT {
            return Err(CaptureState::NoDevice);
        }
        let mut input = self.lock_input();
        input.set_device(deck, name);
        input.sync();
        let state = input.state(deck);
        if state.is_failure() {
            return Err(state.clone());
        }
        Ok(())
    }

    fn lock_input(&self) -> MutexGuard<'_, LiveInputController> {
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn deck_input_device(&self, deck: usize) -> Option<String> {
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .device(deck)
            .map(str::to_owned)
    }

    /// Switches one deck between FILE and LIVE and opens/releases its capture stream. A deck
    /// whose stream does not open stays in FILE.
    pub fn set_deck_source(&self, deck: usize, live: bool) -> Result<(), CaptureState> {
        if deck >= DECK_COUNT {
            return Err(CaptureState::NoDevice);
        }
        self.shared
            .params
            .set_bool(ParamId::DECK_SOURCES[deck], live);
        match self.sync_deck_sources()[deck].take() {
            Some(failure) => Err(failure),
            None => Ok(()),
        }
    }

    pub fn deck_source_live(&self, deck: usize) -> bool {
        self.shared
            .params
            .get_bool(ParamId::DECK_SOURCES[deck.min(DECK_COUNT - 1)])
    }

    /// Runtime-only per-deck FX HOLD paddle. Does not touch `ParamStore` or any preset.
    pub fn set_deck_fx_hold(&self, deck: usize, held: bool) {
        self.shared.set_deck_fx_hold(deck, held);
    }

    /// Runtime-only Mic Push-to-Talk hold state. Never serialized.
    #[allow(dead_code)]
    pub fn set_mic_ptt_hold(&self, held: bool) {
        self.shared.set_mic_ptt_hold(held);
    }

    #[allow(dead_code)]
    pub fn mic_ptt_held(&self) -> bool {
        self.shared.mic_ptt_held()
    }

    /// Selects the capture device for the dedicated Mic slot without disturbing Deck A or B.
    #[allow(dead_code)]
    pub fn set_mic_input_device(&self, name: Option<String>) -> Result<(), CaptureState> {
        let mut input = self.lock_input();
        input.set_device(CAPTURE_MIC, name);
        input.sync();
        let state = input.state(CAPTURE_MIC);
        if state.is_failure() {
            return Err(state.clone());
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn mic_input_device(&self) -> Option<String> {
        self.lock_input().device(CAPTURE_MIC).map(str::to_owned)
    }

    /// Enables or disables the Mic channel and opens/closes its dedicated capture stream.
    /// If opening fails, `MIC_ENABLED` returns to `false` without touching Deck A or B.
    #[allow(dead_code)]
    pub fn set_mic_enabled(&self, enabled: bool) -> Result<(), CaptureState> {
        self.shared.params.set_bool(ParamId::MIC_ENABLED, enabled);
        match self.sync_mic_source() {
            Some(failure) => Err(failure),
            None => Ok(()),
        }
    }

    #[allow(dead_code)]
    pub fn sync_mic_source(&self) -> Option<CaptureState> {
        let mut input = self.lock_input();
        self.follow_mic_source(&mut input)
    }

    fn follow_mic_source(&self, input: &mut LiveInputController) -> Option<CaptureState> {
        let enabled = self.shared.params.get_bool(ParamId::MIC_ENABLED);
        input.set_live(CAPTURE_MIC, enabled);
        input.sync();
        let state = input.state(CAPTURE_MIC);
        if state.is_failure() {
            let failure = state.clone();
            self.shared.params.set_bool(ParamId::MIC_ENABLED, false);
            input.set_live(CAPTURE_MIC, false);
            input.sync();
            Some(failure)
        } else {
            None
        }
    }

    #[allow(dead_code)]
    pub fn mic_input_state(&self) -> CaptureState {
        self.lock_input().state(CAPTURE_MIC).clone()
    }

    #[allow(dead_code)]
    pub fn mic_input_stats(&self) -> (u64, u64) {
        self.lock_input()
            .stats(CAPTURE_MIC)
            .map_or((0, 0), |stats| (stats.underruns(), stats.overruns()))
    }

    #[allow(dead_code)]
    pub fn mic_input_stream_info(&self) -> Option<(u32, u16)> {
        self.lock_input().stream_format(CAPTURE_MIC)
    }

    #[allow(dead_code)]
    pub fn mic_input_buffer_ms(&self) -> f32 {
        self.lock_input()
            .stats(CAPTURE_MIC)
            .map_or(0.0, |stats| stats.buffer_ms())
    }

    #[allow(dead_code)]
    pub fn set_mic_buffer_ms(&self, ms: f32) {
        self.shared
            .mic_buf_ms
            .store(clamp_live_buffer_ms(ms).to_bits(), ORDER);
    }

    #[allow(dead_code)]
    pub fn mic_buffer_ms(&self) -> f32 {
        let value = f32::from_bits(self.shared.mic_buf_ms.load(ORDER));
        if value.is_finite() {
            value
        } else {
            DEFAULT_MIC_BUFFER_MS
        }
    }

    /// Follows the source parameters, whoever wrote them: the UI, a preset or MIDI. A deck
    /// entering LIVE is paused; one whose stream does not open returns to FILE as it was.
    pub fn sync_deck_sources(&self) -> [Option<CaptureState>; 2] {
        self.follow_sources(&mut self.lock_input())
    }

    fn follow_sources(&self, input: &mut LiveInputController) -> [Option<CaptureState>; 2] {
        let live = ParamId::DECK_SOURCES.map(|source| self.shared.params.get_bool(source));
        let entered: [bool; 2] = std::array::from_fn(|deck| live[deck] && !input.is_live(deck));
        for (deck, &live) in live.iter().enumerate() {
            input.set_live(deck, live);
        }
        input.sync();
        // A FILE deck keeps playing when its DVS input fails; `deck_input_state` tells why.
        // A LIVE deck that lost a running stream stays LIVE and waits for its device.
        let failures = [0, 1].map(|deck| {
            let state = input.state(deck);
            (live[deck] && state.is_failure() && !input.is_reconnecting(deck))
                .then(|| state.clone())
        });
        for deck in 0..DECK_COUNT {
            if failures[deck].is_some() {
                self.return_to_file(input, deck);
            } else if entered[deck] {
                self.cancel_load_autoplay(deck);
                self.pause_deck(deck);
            }
        }
        input.sync();
        failures
    }

    fn return_to_file(&self, input: &mut LiveInputController, deck: usize) {
        self.shared
            .params
            .set_bool(ParamId::DECK_SOURCES[deck], false);
        input.set_live(deck, false);
    }

    /// Polls stream health and reports lost deck streams. A lost deck keeps its source and waits
    /// for its device; a lost Mic stream disables `MIC_ENABLED` without touching either deck.
    pub fn poll_live_inputs(&self) -> [Option<CaptureState>; 2] {
        let (ended, needs_scan, waited) = {
            let mut input = self.lock_input();
            let mut ended = self.follow_sources(&mut input);
            let _ = self.follow_mic_source(&mut input);
            let [lost_a, lost_b, lost_mic] = input.poll();
            for (deck, lost) in [lost_a, lost_b].into_iter().enumerate() {
                if lost.is_some() {
                    ended[deck] = lost;
                }
            }
            if lost_mic.is_some() {
                self.shared.params.set_bool(ParamId::MIC_ENABLED, false);
                input.set_live(CAPTURE_MIC, false);
            }
            let waited = input.longest_wait(Instant::now());
            (ended, input.needs_device_scan(), waited)
        };
        // Release the input lock before touching the device scan lock.
        if needs_scan {
            let interval = if waited.is_some_and(|wait| wait > INPUT_SCAN_SLOW_AFTER) {
                INPUT_SCAN_SLOW_INTERVAL
            } else {
                INPUT_SCAN_INTERVAL
            };
            self.request_input_scan(interval);
        } else {
            *self
                .input_scan_at
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        }
        ended
    }

    fn request_input_scan(&self, interval: Duration) {
        let now = Instant::now();
        {
            let mut last = self
                .input_scan_at
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if last.is_some_and(|at| now.saturating_duration_since(at) < interval) {
                return;
            }
            *last = Some(now);
        }
        self.request_device_scan();
    }

    /// True while a LIVE or turntable deck is waiting for its input device to come back.
    pub fn deck_input_waiting(&self, deck: usize) -> bool {
        self.lock_input().waiting_for_turntable(deck)
    }

    pub fn deck_input_state(&self, deck: usize) -> CaptureState {
        self.lock_input().state(deck).clone()
    }

    pub fn refresh_input_state(&self, deck: usize, current: &mut CaptureState) -> bool {
        let input = self.lock_input();
        let state = input.state(deck);
        let changed = state != current;
        if changed {
            state.clone_into(current);
        }
        changed
    }

    pub fn deck_input_stats(&self, deck: usize) -> (u64, u64) {
        let stats = self
            .input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stats(deck);
        stats.map_or((0, 0), |stats| (stats.underruns(), stats.overruns()))
    }

    /// The deck's effective live-input silence. The capture stream stays warm for instant unmute.
    pub fn set_deck_live_muted(&self, deck: usize, muted: bool) {
        if let Some(stats) = self.lock_input().stats(deck) {
            stats.set_muted(muted);
        }
    }

    #[cfg(test)]
    pub fn deck_input_muted(&self, deck: usize) -> bool {
        self.lock_input()
            .stats(deck)
            .is_some_and(|stats| stats.is_muted())
    }

    /// Drains peaks accumulated since the previous poll plus the latched clip flag.
    pub fn deck_input_meter(&self, deck: usize) -> (f32, f32, bool) {
        let stats = self
            .input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stats(deck);
        stats.map_or((0.0, 0.0, false), |stats| {
            let (left, right) = stats.take_peak_levels();
            (left, right, stats.clip_latched())
        })
    }

    /// Actual configured capture format (sample rate, channels) for a live deck.
    pub fn deck_input_stream_info(&self, deck: usize) -> Option<(u32, u16)> {
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stream_format(deck)
    }

    pub fn deck_input_buffer_ms(&self, deck: usize) -> f32 {
        let stats = self
            .input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stats(deck);
        stats.map_or(0.0, |stats| stats.buffer_ms())
    }

    /// Sets a deck's LIVE jitter-buffer target in milliseconds, clamped to 15..=80 ms.
    /// Runtime-only: never serialized and preserved across FILE/LIVE toggles.
    pub fn set_deck_live_buffer_ms(&self, deck: usize, ms: f32) {
        if let Some(slot) = self.shared.live_buf_ms.get(deck) {
            slot.store(clamp_live_buffer_ms(ms).to_bits(), ORDER);
        }
    }

    /// Configured LIVE jitter-buffer target in milliseconds (default 25 ms; invalid deck -> 25).
    pub fn deck_live_buffer_ms(&self, deck: usize) -> f32 {
        self.shared
            .live_buf_ms
            .get(deck)
            .map_or(DEFAULT_LIVE_BUFFER_MS, |slot| {
                let value = f32::from_bits(slot.load(ORDER));
                if value.is_finite() {
                    value
                } else {
                    DEFAULT_LIVE_BUFFER_MS
                }
            })
    }

    /// Sets a deck's LIVE high-pass cutoff in Hz. Non-finite or below 20 Hz switches it OFF;
    /// otherwise the cutoff clamps to 20..=150 Hz. Runtime-only.
    pub fn set_deck_live_hpf_hz(&self, deck: usize, hz: f32) {
        if let Some(slot) = self.shared.live_hpf_hz.get(deck) {
            slot.store(clamp_live_hpf_hz(hz).to_bits(), ORDER);
        }
    }

    /// Configured LIVE high-pass cutoff in Hz (0 = OFF; invalid deck -> 0).
    pub fn deck_live_hpf_hz(&self, deck: usize) -> f32 {
        self.shared
            .live_hpf_hz
            .get(deck)
            .map_or(DEFAULT_LIVE_HPF_HZ, |slot| {
                let value = f32::from_bits(slot.load(ORDER));
                if value.is_finite() {
                    value
                } else {
                    DEFAULT_LIVE_HPF_HZ
                }
            })
    }

    /// Sets a deck's LIVE stereo width in percent (0 = mono .. 100 = stereo), clamped to 0..=100.
    /// Non-finite values fall back to 100%. Runtime-only.
    pub fn set_deck_live_width_pct(&self, deck: usize, pct: f32) {
        if let Some(slot) = self.shared.live_width_pct.get(deck) {
            slot.store(clamp_live_width_pct(pct).to_bits(), ORDER);
        }
    }

    /// Configured LIVE stereo width in percent (default 100; invalid deck -> 100).
    pub fn deck_live_width_pct(&self, deck: usize) -> f32 {
        self.shared
            .live_width_pct
            .get(deck)
            .map_or(DEFAULT_LIVE_WIDTH_PCT, |slot| {
                let value = f32::from_bits(slot.load(ORDER));
                if value.is_finite() {
                    value
                } else {
                    DEFAULT_LIVE_WIDTH_PCT
                }
            })
    }

    /// Switches a LIVE deck's software phono correction. Runtime-only, off at launch.
    pub fn set_deck_live_riaa(&self, deck: usize, enabled: bool) {
        if let Some(slot) = self.shared.live_riaa.get(deck) {
            slot.store(enabled, ORDER);
        }
    }

    /// Copies the deck's rolling live-input waveform history into `out`: chronological
    /// oldest-to-newest peaks with the newest at the end. Returns the number of bins written
    /// (up to `min(out.len(), INPUT_WAVEFORM_BINS)`); an invalid deck writes zeros and returns 0.
    pub fn deck_input_waveform(&self, deck: usize, out: &mut [f32]) -> usize {
        let stats = self
            .input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stats(deck);
        match stats {
            Some(stats) => stats.waveform_into(out),
            None => {
                out.fill(0.0);
                0
            }
        }
    }

    pub fn reset_deck_input_stats(&self, deck: usize) {
        let stats = self
            .input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stats(deck);
        if let Some(stats) = stats {
            stats.reset();
        }
    }

    /// Requests a click-free flush of echo/reverb delay buffers on the next render block.
    pub fn clear_fx_tails(&self) {
        self.shared.fx_tail_clear.fetch_add(1, Ordering::Release);
    }

    pub fn play_deck(&self, deck: usize) {
        if deck >= DECK_COUNT {
            return;
        }
        let state = &self.shared.decks[deck];
        state.track_ended.store(false, ORDER);
        let position = self.position_deck_seconds(deck);
        let duration = self.duration_deck_seconds(deck);
        if duration > 0.0 && position + 0.01 >= duration {
            state.seek.post(SeekKind::Hard, 0);
        }
        self.shared.play_out_of_backspin(deck);
    }

    pub fn play(&self) {
        self.play_deck(0);
    }

    pub fn pause_deck(&self, deck: usize) {
        if let Some(state) = self.shared.decks.get(deck) {
            state.playing.store(false, ORDER);
        }
    }

    pub fn pause(&self) {
        self.pause_deck(0);
    }

    pub fn toggle_play_deck(&self, deck: usize) {
        if self.is_playing_deck(deck) {
            self.pause_deck(deck);
        } else {
            self.play_deck(deck);
        }
    }

    pub fn toggle_play(&self) {
        self.toggle_play_deck(0);
    }

    pub fn is_playing_deck(&self, deck: usize) -> bool {
        self.shared
            .decks
            .get(deck)
            .is_some_and(|state| state.playing.load(ORDER))
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing_deck(0)
    }

    /// Triggers the Fixed-duration vinyl backspin on a FILE deck with a loaded track.
    pub fn trigger_backspin(&self, deck: usize) -> bool {
        if deck >= DECK_COUNT
            || self.deck_source_live(deck)
            || self.duration_deck_seconds(deck) <= 0.0
        {
            return false;
        }
        self.shared.request_backspin(deck)
    }

    pub fn is_backspinning(&self, deck: usize) -> bool {
        self.shared.is_backspinning(deck)
    }

    pub fn take_deck_ended(&self, deck: usize) -> bool {
        self.shared
            .decks
            .get(deck)
            .is_some_and(|state| state.track_ended.swap(false, ORDER))
    }

    pub fn take_track_ended(&self) -> bool {
        self.take_deck_ended(0)
    }

    pub fn seek_deck_fraction(&self, deck: usize, fraction: f32) {
        let duration = self.duration_deck_seconds(deck);
        if duration <= 0.0 || deck >= DECK_COUNT {
            return;
        }
        let seconds = (fraction.clamp(0.0, 1.0) as f64) * duration;
        let frame = self.shared.decks[deck].frame_at(seconds);
        self.shared.decks[deck].track_ended.store(false, ORDER);
        self.shared.decks[deck].seek.post(SeekKind::Hard, frame);
    }

    pub fn seek_fraction(&self, fraction: f32) {
        self.seek_deck_fraction(0, fraction);
    }

    /// Playhead including a queued or unlanded seek, so chained actions build on each other.
    pub fn position_deck_seconds(&self, deck: usize) -> f64 {
        self.shared.decks.get(deck).map_or(0.0, |state| {
            state.effective_position() as f64 / f64::from(state.track_rate())
        })
    }

    /// The rate of the deck's frame positions, such as `playhead_samples`: the loaded track's own.
    pub fn track_deck_sample_rate(&self, deck: usize) -> u32 {
        self.shared
            .decks
            .get(deck)
            .map_or(ENGINE_RATE, DeckShared::track_rate)
    }

    pub fn position_seconds(&self) -> f64 {
        self.position_deck_seconds(0)
    }

    pub fn duration_deck_seconds(&self, deck: usize) -> f64 {
        self.shared.decks.get(deck).map_or(0.0, |state| {
            state
                .track
                .load()
                .as_ref()
                .map_or(0.0, |track| track.duration())
        })
    }

    pub fn duration_seconds(&self) -> f64 {
        self.duration_deck_seconds(0)
    }

    /// Returns the decoded peak overview for a deck without copying its samples.
    pub fn track_deck_overview(&self, deck: usize) -> Option<Arc<[f32]>> {
        self.shared.decks.get(deck).and_then(|state| {
            state
                .track
                .load()
                .as_ref()
                .map(|track| track.overview_arc())
        })
    }

    pub fn track_deck_zoom_peaks(&self, deck: usize) -> Option<Arc<[f32]>> {
        self.shared.decks.get(deck).and_then(|state| {
            state
                .track
                .load()
                .as_ref()
                .map(|track| track.zoom_peaks_arc())
        })
    }

    /// Returns the decoded stereo PCM for a deck, with its sample rate, without copying it. The analysis worker
    /// downmixes this on its own thread, avoiding a second decode when the deck already holds
    /// the track.
    ///
    /// The second value is the rate of the samples.
    pub fn track_deck_pcm(&self, deck: usize) -> Option<(Arc<[f32]>, u32)> {
        self.shared.decks.get(deck).and_then(|state| {
            state
                .track
                .load()
                .as_ref()
                .map(|track| (track.samples_shared(), track.sample_rate()))
        })
    }

    pub fn track_deck_name(&self, deck: usize) -> String {
        self.shared.decks.get(deck).map_or_else(
            || "No track loaded".to_owned(),
            |state| {
                state.track.load().as_ref().map_or_else(
                    || "No track loaded".to_owned(),
                    |track| track.name().to_owned(),
                )
            },
        )
    }

    pub fn track_name(&self) -> String {
        self.track_deck_name(0)
    }

    /// Puts one decoded sample on a pad, or empties it.
    pub(crate) fn replace_sample(&self, slot: usize, track: Option<Track>) -> Result<(), String> {
        self.shared.replace_sample(slot, track)
    }

    pub(crate) fn install_sample_bank(&self, bank: SampleBank) -> Result<(), String> {
        let bank = Arc::new(bank);
        let _write = self
            .shared
            .samples_write
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let current = self.shared.samples.load_full();
        let mut pins = Vec::with_capacity(2 + PAD_COUNT);
        pins.push(RetiredAsset::Bank(current));
        pins.push(RetiredAsset::Bank(bank.clone()));
        for track in bank.slots.iter().flatten() {
            pins.push(RetiredAsset::Track(track.clone()));
        }
        self.shared.pcm.protect_batch(pins)?;
        self.shared.samples.store(bank);
        Ok(())
    }

    /// Returns the current pad's decoded peak overview without copying its samples.
    pub fn sample_overview(&self, slot: usize) -> Option<Arc<[f32]>> {
        let bank = self.shared.samples.load();
        bank.slots
            .get(slot)
            .and_then(|slot| slot.as_ref())
            .map(|track| track.overview_arc())
    }

    /// Length of the pad's sample in seconds, or 0.0 when the pad is empty.
    pub fn sample_duration(&self, slot: usize) -> f32 {
        let bank = self.shared.samples.load();
        bank.slots
            .get(slot)
            .and_then(|slot| slot.as_ref())
            .map_or(0.0, |track| track.duration() as f32)
    }

    pub fn sample_names(&self) -> [String; PAD_COUNT] {
        let bank = self.shared.samples.load();
        std::array::from_fn(|slot| {
            bank.slots[slot]
                .as_ref()
                .map_or_else(String::new, |track| track.name().to_owned())
        })
    }

    pub fn stop_all_samples(&self) {
        self.shared.sampler_stop_all.fetch_add(1, Ordering::Release);
    }

    /// Toggles headphone-only audition for `slot`. If `slot` is already cueing, stops it;
    /// otherwise starts cueing `slot` on the DJ headphones bus without touching main out.
    pub fn toggle_cue_sample(&self, slot: usize) -> bool {
        if slot >= PAD_COUNT {
            return false;
        }
        if self.sampler_cue_active() == Some(slot) {
            self.stop_cue_sample();
            false
        } else {
            let generation = self
                .shared
                .sampler_cue_gen
                .fetch_add(1, Ordering::AcqRel)
                .wrapping_add(1);
            self.shared
                .sampler_cue_cmd
                .store((generation << 8) | (slot as u64 & 0xFF), Ordering::Release);
            true
        }
    }

    pub fn stop_cue_sample(&self) {
        let generation = self
            .shared
            .sampler_cue_gen
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        self.shared
            .sampler_cue_cmd
            .store((generation << 8) | 0xFF, Ordering::Release);
    }

    pub fn set_selected_pad_hint(&self, slot: usize) {
        if slot < PAD_COUNT {
            self.shared
                .sampler_selected_pad
                .store(slot as u8, Ordering::Relaxed);
        }
    }

    pub fn sampler_cue_active(&self) -> Option<usize> {
        let active = usize::from(self.shared.sampler_cue_active.load(Ordering::Acquire));
        (active < PAD_COUNT).then_some(active)
    }

    pub fn sampler_loop_mask(&self) -> u16 {
        self.shared.sampler_loop_mask.load(Ordering::Acquire)
    }

    pub fn sampler_playhead(&self) -> Option<f32> {
        let value = f32::from_bits(self.shared.sampler_playhead.load(Ordering::Acquire));
        (value.is_finite() && value >= 0.0).then_some(value.clamp(0.0, 1.0))
    }

    pub(crate) fn drain_retired_pcm(&self) {
        self.shared.pcm.drain();
    }

    pub fn trigger_sample(&self, slot: usize) {
        if slot < PAD_COUNT {
            self.shared.triggers[slot].fetch_add(1, ORDER);
        }
    }

    pub fn start_recording(&self) -> Result<(), String> {
        let rate = self.sample_rate();
        let take = RamTake::reserve_at(RECORD_MAX_SECONDS * rate as usize, rate)?;
        let mut recording = self
            .shared
            .recording
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        recording.start(take)?;
        self.shared.recorded_frames.store(0, ORDER);
        Ok(())
    }

    pub(crate) fn recorded_seconds(&self) -> usize {
        self.shared.recorded_frames.load(ORDER) as usize / self.sample_rate() as usize
    }

    pub(crate) fn is_recording(&self) -> bool {
        let recording = self
            .shared
            .recording
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        matches!(recording.state, TakeState::Capturing(_))
    }

    pub(crate) fn discard_recording(&self, id: u64) -> bool {
        let discarded = self
            .shared
            .recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .discard(id);
        discarded.is_some()
    }

    pub(crate) fn stop_recording(&self) -> Option<TakeInfo> {
        self.shared
            .recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stop()
    }

    pub(crate) fn write_recording(&self, id: u64, path: std::path::PathBuf) -> Result<(), String> {
        self.shared
            .recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write(id, path)?;
        self.writing.store(true, Ordering::Release);
        Ok(())
    }

    pub(crate) fn poll_recording_write(&self) -> Option<SaveResult> {
        // Do not contend with the callback's try_lock while capturing.
        if !self.writing.load(Ordering::Acquire) {
            return None;
        }
        let result = self.shared.recording.try_lock().ok()?.finish_write(false)?;
        self.writing.store(false, Ordering::Release);
        Some(result)
    }

    #[cfg(test)]
    pub fn save_recording(
        path: impl AsRef<std::path::Path>,
        samples: &[f32],
    ) -> Result<(), String> {
        Self::save_recording_at(path, samples, ENGINE_RATE)
    }

    fn save_recording_at(
        path: impl AsRef<std::path::Path>,
        samples: &[f32],
        sample_rate: u32,
    ) -> Result<(), String> {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let path = path.as_ref();
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let tmp = path.with_file_name(format!(".slktr-{}-{stamp}.tmp", std::process::id()));
        let file = std::fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
        let result = (move || -> Result<(), hound::Error> {
            let mut writer = hound::WavWriter::new(std::io::BufWriter::new(file), spec)?;
            for sample in samples {
                writer.write_sample(*sample)?;
            }
            writer.finalize()
        })()
        .map_err(|e| e.to_string())
        .and_then(|()| std::fs::rename(&tmp, path).map_err(|e| e.to_string()));
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        result
    }

    pub fn output_status(&self) -> String {
        self.output
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status()
    }

    pub(crate) fn poll_output(&self) -> Option<(super::output::OutputFailure, OutputSelection)> {
        let mut output = self
            .output
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let failure = output.poll_failure()?;
        if failure.pauses_transport() {
            for state in &self.shared.decks {
                state.playing.store(false, ORDER);
            }
        }
        output.recover(self.shared.clone(), &failure);
        let selection = Self::output_selection(&output);
        drop(output);
        self.follow_output_rate();
        Some((failure, selection))
    }

    pub fn meters(&self) -> MeterFrame {
        self.shared.meters.take()
    }

    /// The rate the engine renders at now. It can differ from the chosen rate when a device does
    /// not support that one.
    pub fn sample_rate(&self) -> u32 {
        self.shared.sample_rate()
    }

    /// Output time advances only when the mixer renders audio.
    pub fn rendered_seconds(&self) -> f64 {
        self.shared.rendered_frames.load(ORDER) as f64 / f64::from(self.sample_rate())
    }

    pub fn fader_muted(&self, deck: usize) -> bool {
        self.shared.fader_muted[deck].load(ORDER)
    }

    pub fn set_transition_highpass(&self, deck: usize, hz: f32) {
        let sanitized = if hz.is_finite() { hz.max(0.0) } else { 0.0 };
        self.shared.wash_hz[deck].store(sanitized.to_bits(), ORDER);
    }

    pub fn set_single_deck_side(&self, deck: usize) {
        self.shared
            .single_deck_side
            .store(deck.min(DECK_COUNT - 1) as u8, ORDER);
    }

    #[cfg(test)]
    pub fn single_deck_side(&self) -> usize {
        self.shared.single_deck_side.load(ORDER) as usize
    }

    #[cfg(test)]
    pub fn transition_highpass_hz(&self, deck: usize) -> f32 {
        f32::from_bits(self.shared.wash_hz[deck.min(DECK_COUNT - 1)].load(ORDER))
    }

    pub fn clock(&self) -> ClockFrame {
        self.shared.clock.snapshot()
    }

    /// Publishes the current analysis for a deck's clock. Called on load and whenever the
    /// shared analysis cache/multiplier changes. The audio thread only loads a guard.
    pub fn set_deck_analysis(&self, deck: usize, analysis: Option<Arc<TrackAnalysis>>) {
        let _ = self.shared.publish_deck_analysis(deck, analysis);
    }

    pub fn clear_clip(&self) {
        self.shared.meters.clear_clip();
    }

    pub fn clear_clip_channel(&self, channel: usize) {
        self.shared.meters.clear_clip_channel(channel);
    }

    /// Closes output, input, and any recording cleanly.
    pub fn shutdown(&self) {
        self.close();
    }

    fn close(&self) {
        for state in &self.shared.decks {
            state.playing.store(false, ORDER);
        }
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .disable_all();

        self.output.lock().unwrap_or_else(|e| e.into_inner()).stop();
        let recovery = self
            .shared
            .recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .recover(&crate::preset::config_dir());
        if let Some(result) = recovery {
            match result {
                Ok(path) => eprintln!("slktr audio: recovered recording to {}", path.display()),
                Err(error) => eprintln!("slktr audio: could not recover recording: {error}"),
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}

fn write_recovery_wav(
    take: &impl CaptureStore,
    dir: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let path = dir.join(format!("recovery-{stamp}-{}.wav", std::process::id()));
    take.export(&path)?;
    Ok(path)
}

pub(crate) struct Crossover {
    sub_low: LinkwitzRiley,
    sub_high: LinkwitzRiley,
    bass_low: LinkwitzRiley,
    bass_high: LinkwitzRiley,
    mid_low: LinkwitzRiley,
    mid_high: LinkwitzRiley,
    sub_ap2: Biquad,
    sub_ap3: Biquad,
    bass_ap3: Biquad,
    sample_rate: f32,
    /// Sub/bass, bass/mid and mid/high corners the coefficients currently use.
    hz: [f32; 3],
    target_hz: [f32; 3],
    /// Share of the remaining distance covered by one glide step, set from the sample rate.
    glide_coeff: f32,
    /// Samples left until the next glide step.
    glide_countdown: u32,
    gliding: bool,
    /// The first request is applied at once: nothing has played through the old corners.
    configured: bool,
}

/// Samples between coefficient updates while the corners glide.
const CROSSOVER_GLIDE_STEP: u32 = 32;
/// Time constant of the glide.
const CROSSOVER_GLIDE_SECONDS: f32 = 0.010;

impl Crossover {
    pub(crate) fn new(sample_rate: f32) -> Self {
        let mut crossover = Self {
            sub_low: LinkwitzRiley::lowpass(sample_rate, 90.0),
            sub_high: LinkwitzRiley::highpass(sample_rate, 90.0),
            bass_low: LinkwitzRiley::lowpass(sample_rate, 300.0),
            bass_high: LinkwitzRiley::highpass(sample_rate, 300.0),
            mid_low: LinkwitzRiley::lowpass(sample_rate, 3_000.0),
            mid_high: LinkwitzRiley::highpass(sample_rate, 3_000.0),
            sub_ap2: Biquad::allpass(sample_rate, 300.0, std::f32::consts::FRAC_1_SQRT_2),
            sub_ap3: Biquad::allpass(sample_rate, 3_000.0, std::f32::consts::FRAC_1_SQRT_2),
            bass_ap3: Biquad::allpass(sample_rate, 3_000.0, std::f32::consts::FRAC_1_SQRT_2),
            sample_rate,
            hz: [90.0, 300.0, 3_000.0],
            target_hz: [90.0, 300.0, 3_000.0],
            glide_coeff: 1.0
                - (-(CROSSOVER_GLIDE_STEP as f32) / (CROSSOVER_GLIDE_SECONDS * sample_rate)).exp(),
            glide_countdown: CROSSOVER_GLIDE_STEP,
            gliding: false,
            configured: false,
        };
        crossover.apply_coefficients();
        crossover
    }

    /// Sets the crossover corners without resetting filter state.
    ///
    /// The frequencies are ordered so an out-of-range modulation cannot invert the crossover
    /// tree. After the first request, [`Self::split`] glides to new corners so a change cannot
    /// click; it recomputes no coefficients once they have arrived.
    pub(crate) fn set_frequencies(&mut self, sub_hz: f32, bass_hz: f32, mid_hz: f32) {
        let sub = sub_hz.clamp(20.0, 1_000.0);
        let bass = bass_hz.clamp(sub * 1.2, 5_000.0);
        let mid = mid_hz.clamp(bass * 1.2, 12_000.0);
        let target = [sub, bass, mid];
        let first = !std::mem::replace(&mut self.configured, true);
        if target
            .iter()
            .zip(&self.target_hz)
            .all(|(new, old)| (new - old).abs() < 0.01)
        {
            return;
        }
        self.target_hz = target;
        if first {
            self.hz = target;
            self.apply_coefficients();
        } else if !self.gliding {
            self.gliding = true;
            self.glide_countdown = 1;
        }
    }

    /// Moves the corners one step towards their targets. All three move by the same share, so
    /// their order is kept on the way.
    fn glide(&mut self) {
        self.glide_countdown = CROSSOVER_GLIDE_STEP;
        for (hz, target) in self.hz.iter_mut().zip(self.target_hz) {
            *hz += (target - *hz) * self.glide_coeff;
        }
        if self
            .hz
            .iter()
            .zip(self.target_hz)
            .all(|(hz, target)| (target - hz).abs() <= target * 0.001)
        {
            self.hz = self.target_hz;
            self.gliding = false;
        }
        self.apply_coefficients();
    }

    fn apply_coefficients(&mut self) {
        let [sub, bass, mid] = self.hz;
        self.sub_low.set_lowpass(self.sample_rate, sub);
        self.sub_high.set_highpass(self.sample_rate, sub);
        self.bass_low.set_lowpass(self.sample_rate, bass);
        self.bass_high.set_highpass(self.sample_rate, bass);
        self.mid_low.set_lowpass(self.sample_rate, mid);
        self.mid_high.set_highpass(self.sample_rate, mid);
        self.sub_ap2
            .set_allpass(self.sample_rate, bass, std::f32::consts::FRAC_1_SQRT_2);
        self.sub_ap3
            .set_allpass(self.sample_rate, mid, std::f32::consts::FRAC_1_SQRT_2);
        self.bass_ap3
            .set_allpass(self.sample_rate, mid, std::f32::consts::FRAC_1_SQRT_2);
    }

    #[inline]
    pub(crate) fn split(&mut self, input: f32) -> [f32; BAND_COUNT] {
        if self.gliding {
            self.glide_countdown -= 1;
            if self.glide_countdown == 0 {
                self.glide();
            }
        }
        let low1 = self.sub_low.process(input);
        let high1 = self.sub_high.process(input);
        let low2 = self.bass_low.process(high1);
        let high2 = self.bass_high.process(high1);
        let low3 = self.mid_low.process(high2);
        let high3 = self.mid_high.process(high2);

        // LR4 low + high at each split is a 2nd-order allpass. The sub and bass paths carry fewer
        // splits, so compensate the missing splits before summing.
        let sub = self.sub_ap2.process(low1);
        let sub = self.sub_ap3.process(sub);
        let bass = self.bass_ap3.process(low2);
        [sub, bass, low3, high3]
    }
}

/// Test entry point for the live mixer: the same `Dsp::new_with_dvs` / `Dsp::render` path as the
/// output callback, with no audio device. `tests/rt_no_alloc.rs` uses it to count allocations.
#[allow(dead_code)]
pub struct LiveMixerProbe {
    params: Arc<ParamStore>,
    shared: Shared,
    dsp: Dsp,
    /// Keeps the capture rings' other ends alive, as a running capture stream would.
    _inputs: [Producer<f32>; DECK_COUNT + 1],
}

#[allow(dead_code)]
impl LiveMixerProbe {
    /// A mixer running at `sample_rate`, with empty decks and silent inputs.
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        let params = Arc::new(ParamStore::new());
        let shared = Shared::new(params.clone());
        let (producer_a, consumer_a) = super::input::input_ring();
        let (producer_b, consumer_b) = super::input::input_ring();
        let (producer_mic, consumer_mic) = super::input::input_ring();
        let bus = |consumer| InputBus::new(consumer, Arc::default());
        let (dvs_slots, _control) = dvs_bus();
        let mut dsp = Dsp::new_with_dvs(
            [bus(consumer_a), bus(consumer_b)],
            bus(consumer_mic),
            dvs_slots,
        );
        dsp.set_sample_rate(sample_rate);
        shared.publish_sample_rate(sample_rate);
        Self {
            params,
            shared,
            dsp,
            _inputs: [producer_a, producer_b, producer_mic],
        }
    }

    #[must_use]
    pub fn params(&self) -> &Arc<ParamStore> {
        &self.params
    }

    /// Puts a track on a deck, rewound and playing. Call between blocks.
    pub fn load_track(&mut self, deck: usize, track: Track) {
        let state = &self.shared.decks[deck];
        state.track.store(Some(Arc::new(track)));
        state.position.store(0, ORDER);
        state.playing.store(true, ORDER);
    }

    /// Sends the cue bus to channels 3/4, as a phones route does. Off, the cue reaches only the
    /// split-mono right ear.
    pub fn set_dedicated_cue(&mut self, dedicated: bool) {
        let route = if dedicated {
            CUE_ROUTE_MAIN_CH34
        } else {
            CUE_ROUTE_OFF
        };
        self.dsp.cue_route.store(route, ORDER);
    }

    /// Queues interleaved stereo Mic capture at the engine rate, as a running capture stream
    /// does. Samples that do not fit are dropped. Does not allocate or lock.
    pub fn push_mic(&mut self, samples: &[f32]) {
        let producer = &mut self._inputs[DECK_COUNT];
        for &sample in samples {
            if producer.push(sample).is_err() {
                break;
            }
        }
    }

    /// Requests the Global Stop effect-tail flush, applied by the next block.
    pub fn clear_fx_tails(&self) {
        self.shared.fx_tail_clear.fetch_add(1, Ordering::Release);
    }

    /// Renders one block of `out.len() / BUS_CHANNELS` frames: master on 1/2, cue on 3/4.
    /// Does not allocate or lock.
    pub fn render_block(&mut self, out: &mut [f32]) {
        self.dsp.render(&self.shared, out, BUS_CHANNELS);
    }
}

pub(crate) type CueCmdTx = Producer<Option<Producer<f32>>>;
pub(crate) type CueRetireRx = Consumer<Producer<f32>>;

pub(crate) struct Dsp {
    /// The rate this mixer renders at. Decks may hold tracks with another rate.
    sample_rate: u32,
    crossovers: [[Crossover; 2]; DECK_COUNT],
    decks: [Deck; DECK_COUNT],
    clock: MasterClock,
    keylock: [KeylockDeckState; DECK_COUNT],
    input_buses: [InputBus; DECK_COUNT],
    mic_bus: InputBus,
    mic: MicChannel,
    deck_gains: [Smoothed; DECK_COUNT],
    deck_faders: [Smoothed; DECK_COUNT],
    crossfade: [Smoothed; DECK_COUNT],
    cue_gains: [Smoothed; DECK_COUNT],
    cue_mix: Smoothed,
    cue_split: Smoothed,
    band_gains: [[Smoothed; BAND_COUNT]; DECK_COUNT],
    band_kill_gains: [[Smoothed; BAND_COUNT]; DECK_COUNT],
    deck_echo_sends: [Smoothed; DECK_COUNT],
    deck_reverb_sends: [Smoothed; DECK_COUNT],
    deck_fx_gates: [Smoothed; DECK_COUNT],
    fx_rack: SoundSystemFxRack,
    deck_filters: [DubFilter; DECK_COUNT],
    wash: [DubFilter; DECK_COUNT],
    dub_filter_music: DubFilter,
    dub_filter_master: DubFilter,
    filter_lfo: FilterLfo,
    filter_routing: Smoothed,
    inserts: Inserts,
    echo_send: Smoothed,
    reverb_send: Smoothed,
    echo_punch: PunchEnvelope,
    reverb_punch: PunchEnvelope,
    echo_punch_bp: SendBandpass,
    reverb_punch_bp: SendBandpass,
    master: Smoothed,
    limiter_ceiling: Smoothed,
    phones: Smoothed,
    limiter: LookaheadLimiter,
    dc_blocker: MasterDcBlocker,
    siren: Siren,
    siren_dry: Smoothed,
    siren_echo: Smoothed,
    siren_reverb: Smoothed,
    sampler: Sampler,
    sampler_crossovers: [Crossover; 2],
    sampler_routing: Smoothed,
    /// Atomic so a phone-device failure can drop the route without waiting on the main DSP lock.
    cue_route: Arc<AtomicU8>,
    /// Interleaved stereo cue frames at the engine rate, drained by a secondary output callback.
    cue_producer: Option<Producer<f32>>,
    /// Lock-free command channel for attaching/detaching `cue_producer` without locking `Dsp`.
    cue_cmd_rx: Consumer<Option<Producer<f32>>>,
    cue_cmd_tx: Option<Producer<Option<Producer<f32>>>>,
    /// Retired cue producers returned to the UI thread so drops never happen on the RT thread.
    cue_retire_tx: Producer<Producer<f32>>,
    cue_retire_rx: Option<Consumer<Producer<f32>>>,
    /// Last Global Stop generation whose effect tails were flushed.
    fx_tail_clear_seen: u64,
    /// Last mailbox value applied per deck; it stays there until its jump lands.
    applied_seek: [SeekRequest; DECK_COUNT],
    /// Per-deck RT-safe DVS decoder, THRU processor, state machine, and calibrator.
    dvs_slots: [DvsDeckSlot; DVS_DECKS],
    /// Pre-allocated engine-rate scratch buffer for THRU passthrough (never allocated on RT).
    dvs_thru_buf: Box<[[[f32; 2]; 4_096]; DECK_COUNT]>,
    /// Smooth crossfade weight for entering/leaving THRU mode (`0.0` = deck, `1.0` = THRU).
    dvs_thru_fade: [Smoothed; DECK_COUNT],
    /// Tracks whether `SignalLossPolicy::Stop` paused the deck so relock can resume it.
    dvs_forced_pause: [bool; DECK_COUNT],
}

struct DeckTransport<'a> {
    track: Option<&'a Track>,
    playing: bool,
    looping: bool,
    loop_ab: bool,
    loop_start: f64,
    loop_end: f64,
}

#[derive(Clone, Copy, Default)]
struct KeylockDeckState {
    enabled: bool,
    backspin: bool,
    varispeed_bypass: bool,
    loop_region: Option<(u64, u64)>,
    generation: u64,
    /// Set while a PLAY or PAUSE ramp runs on varispeed, until the adapter is re-anchored.
    transport_ramp: bool,
}

impl Dsp {
    #[cfg(test)]
    pub(crate) fn new(input_buses: [InputBus; DECK_COUNT], mic_bus: InputBus) -> Self {
        let (dvs_slots, _control) = dvs_bus();
        Self::new_with_dvs(input_buses, mic_bus, dvs_slots)
    }

    pub(crate) fn new_with_dvs(
        input_buses: [InputBus; DECK_COUNT],
        mic_bus: InputBus,
        dvs_slots: [DvsDeckSlot; DVS_DECKS],
    ) -> Self {
        let (cue_cmd_tx, cue_cmd_rx) = RingBuffer::new(8);
        let (cue_retire_tx, cue_retire_rx) = RingBuffer::new(8);
        let rate = ENGINE_RATE as f32;
        Self {
            sample_rate: ENGINE_RATE,
            crossovers: std::array::from_fn(|_| [Crossover::new(rate), Crossover::new(rate)]),
            decks: std::array::from_fn(|_| Deck::new()),
            clock: MasterClock::new(),
            keylock: [KeylockDeckState::default(); DECK_COUNT],
            input_buses,
            mic_bus,
            mic: MicChannel::new(rate),
            deck_gains: std::array::from_fn(|_| Smoothed::with_coeff(1.0, 0.002)),
            deck_faders: std::array::from_fn(|_| Smoothed::with_coeff(1.0, 0.002)),
            crossfade: std::array::from_fn(|_| {
                Smoothed::with_coeff(std::f32::consts::FRAC_1_SQRT_2, 0.002)
            }),
            cue_gains: std::array::from_fn(|_| Smoothed::with_coeff(0.0, 0.002)),
            cue_mix: Smoothed::with_coeff(0.0, 0.002),
            cue_split: Smoothed::with_coeff(0.0, 0.004),
            band_gains: std::array::from_fn(|_| {
                std::array::from_fn(|_| Smoothed::with_coeff(1.0, 0.002))
            }),
            band_kill_gains: std::array::from_fn(|_| {
                std::array::from_fn(|_| Smoothed::with_coeff(1.0, KILL_SMOOTH_COEFF))
            }),
            deck_echo_sends: [
                Smoothed::with_coeff(0.25, 0.002),
                Smoothed::with_coeff(0.25, 0.002),
            ],
            deck_reverb_sends: [
                Smoothed::with_coeff(0.10, 0.002),
                Smoothed::with_coeff(0.10, 0.002),
            ],
            deck_fx_gates: [
                Smoothed::with_coeff(1.0, PUNCH_SMOOTH_COEFF),
                Smoothed::with_coeff(1.0, PUNCH_SMOOTH_COEFF),
            ],
            fx_rack: SoundSystemFxRack::new(rate),
            deck_filters: std::array::from_fn(|_| DubFilter::new(rate)),
            wash: std::array::from_fn(|_| DubFilter::new(rate)),
            dub_filter_music: DubFilter::new(rate),
            dub_filter_master: DubFilter::new(rate),
            filter_lfo: FilterLfo::new(rate),
            filter_routing: Smoothed::with_coeff(0.0, 0.002),
            inserts: Inserts::new(),
            echo_send: Smoothed::with_coeff(1.0, 0.002),
            reverb_send: Smoothed::with_coeff(1.0, 0.002),
            echo_punch: PunchEnvelope::new(rate),
            reverb_punch: PunchEnvelope::new(rate),
            echo_punch_bp: SendBandpass::new(rate),
            reverb_punch_bp: SendBandpass::new(rate),
            master: Smoothed::with_coeff(1.0, 0.002),
            limiter_ceiling: Smoothed::with_coeff(db_to_gain(-1.0), 0.002),
            phones: Smoothed::with_coeff(0.8, 0.004),
            limiter: LookaheadLimiter::new(ENGINE_RATE),
            dc_blocker: MasterDcBlocker::new(rate),
            siren: Siren::new(rate),
            siren_dry: Smoothed::with_coeff(1.0, 0.002),
            siren_echo: Smoothed::with_coeff(0.3, 0.002),
            siren_reverb: Smoothed::with_coeff(0.0, 0.002),
            sampler: Sampler::new(rate),
            sampler_crossovers: [Crossover::new(rate), Crossover::new(rate)],
            sampler_routing: Smoothed::with_coeff(0.0, 0.002),
            cue_route: Arc::new(AtomicU8::new(CUE_ROUTE_OFF)),
            cue_producer: None,
            cue_cmd_rx,
            cue_cmd_tx: Some(cue_cmd_tx),
            cue_retire_tx,
            cue_retire_rx: Some(cue_retire_rx),
            fx_tail_clear_seen: 0,
            applied_seek: [SeekRequest::EMPTY; DECK_COUNT],
            dvs_slots,
            dvs_thru_buf: Box::new([[[0.0; 2]; 4_096]; DECK_COUNT]),
            dvs_thru_fade: std::array::from_fn(|_| Smoothed::with_coeff(0.0, PUNCH_SMOOTH_COEFF)),
            dvs_forced_pause: [false; DECK_COUNT],
        }
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Moves the mixer to another rate. Call it off the audio thread while no stream renders.
    ///
    /// Playheads, sync, timecode and pad triggers stay. Effect tails and sounding pads end, and the
    /// next block sets every control from the parameters again.
    pub(crate) fn set_sample_rate(&mut self, sample_rate: u32) {
        if sample_rate == self.sample_rate {
            return;
        }
        self.sample_rate = sample_rate;
        let rate = sample_rate as f32;
        self.crossovers = std::array::from_fn(|_| [Crossover::new(rate), Crossover::new(rate)]);
        self.sampler_crossovers = [Crossover::new(rate), Crossover::new(rate)];
        self.mic = MicChannel::new(rate);
        self.fx_rack = SoundSystemFxRack::new(rate);
        self.deck_filters = std::array::from_fn(|_| DubFilter::new(rate));
        self.wash = std::array::from_fn(|_| DubFilter::new(rate));
        self.dub_filter_music = DubFilter::new(rate);
        self.dub_filter_master = DubFilter::new(rate);
        self.filter_lfo = FilterLfo::new(rate);
        self.inserts = Inserts::with_sample_rate(sample_rate);
        self.echo_punch_bp = SendBandpass::new(rate);
        self.reverb_punch_bp = SendBandpass::new(rate);
        self.limiter = LookaheadLimiter::new(sample_rate);
        self.dc_blocker = MasterDcBlocker::new(rate);
        self.siren = Siren::new(rate);
        self.sampler.set_sample_rate(rate);
        for deck in &mut self.decks {
            deck.set_sample_rate(sample_rate);
        }
        for bus in self.input_buses.iter_mut().chain([&mut self.mic_bus]) {
            bus.set_sample_rate(sample_rate);
        }
        for slot in &mut self.dvs_slots {
            slot.set_sample_rate(sample_rate);
        }
        // Same coefficients as in the constructor, converted to keep their time.
        let retime = |smoother: &mut Smoothed, coeff_48k: f32| {
            *smoother = Smoothed::at_rate(smoother.current(), coeff_48k, rate);
        };
        for smoother in self
            .deck_gains
            .iter_mut()
            .chain(&mut self.crossfade)
            .chain(&mut self.deck_faders)
            .chain(&mut self.cue_gains)
            .chain(self.band_gains.iter_mut().flatten())
            .chain(&mut self.deck_echo_sends)
            .chain(&mut self.deck_reverb_sends)
            .chain([
                &mut self.cue_mix,
                &mut self.filter_routing,
                &mut self.echo_send,
                &mut self.reverb_send,
                &mut self.master,
                &mut self.limiter_ceiling,
                &mut self.siren_dry,
                &mut self.siren_echo,
                &mut self.siren_reverb,
                &mut self.sampler_routing,
            ])
        {
            retime(smoother, 0.002);
        }
        for smoother in [&mut self.cue_split, &mut self.phones] {
            retime(smoother, 0.004);
        }
        for smoother in self.band_kill_gains.iter_mut().flatten() {
            retime(smoother, KILL_SMOOTH_COEFF);
        }
        for smoother in self.deck_fx_gates.iter_mut().chain(&mut self.dvs_thru_fade) {
            retime(smoother, PUNCH_SMOOTH_COEFF);
        }
        self.echo_punch.set_sample_rate(rate);
        self.reverb_punch.set_sample_rate(rate);
    }

    /// The output controller keeps this handle so a failed phone device can be detached with a
    /// single atomic store, even while the main render callback holds the DSP lock.
    pub(crate) fn cue_route_handle(&self) -> Arc<AtomicU8> {
        self.cue_route.clone()
    }

    /// Transfers the lock-free cue command and retirement channels to `OutputController`
    /// once at startup so phone attach/detach never locks `Dsp` while a stream is running.
    pub(crate) fn take_cue_channels(&mut self) -> (Option<CueCmdTx>, Option<CueRetireRx>) {
        (self.cue_cmd_tx.take(), self.cue_retire_rx.take())
    }

    #[cfg(test)]
    pub(crate) fn set_cue_producer(&mut self, producer: Option<Producer<f32>>) {
        self.cue_producer = producer;
    }

    pub(crate) fn render(&mut self, shared: &Shared, output: &mut [f32], channels: usize) {
        while let Ok(next_producer) = self.cue_cmd_rx.pop() {
            if let Some(old) = std::mem::replace(&mut self.cue_producer, next_producer) {
                let _ = self.cue_retire_tx.push(old);
            }
        }
        let frames = output.len() / channels.max(1);
        let params = shared.params.as_ref();
        // Global Stop flushes effect memories before this block renders. The delay lines and
        // filters are reset in place; the UI has already cleared siren/punch triggers.
        let tail_clear = shared.fx_tail_clear.load(Ordering::Acquire);
        if tail_clear != self.fx_tail_clear_seen {
            self.fx_tail_clear_seen = tail_clear;
            self.fx_rack.clear();
            for filter in &mut self.deck_filters {
                filter.reset_if_active();
            }
            self.dub_filter_music.reset_if_active();
            self.dub_filter_master.reset_if_active();
            self.dc_blocker.reset();
            self.limiter.reset();
        }
        // Non-blocking adapter access. If a control thread is replacing an adapter, this block
        // runs varispeed instead of waiting. Guards are held for the block so the adapter cannot
        // be dropped while the frame loop is using it.
        let mut keylock_slots = [
            shared.keylock[0].try_lock().ok(),
            shared.keylock[1].try_lock().ok(),
        ];
        let track_guard_a = shared.decks[0].track.load();
        let track_guard_b = shared.decks[1].track.load();
        let loaded_a = &*track_guard_a;
        let loaded_b = &*track_guard_b;
        let tracks = [
            loaded_a.as_ref().map(|track| track.as_ref()),
            loaded_b.as_ref().map(|track| track.as_ref()),
        ];
        let transports: [DeckTransport; DECK_COUNT] = std::array::from_fn(|deck| {
            let track_rate = tracks[deck].map_or(ENGINE_RATE, Track::sample_rate) as f32;
            let loop_start = (params.get(ParamId::DECK_LOOP_STARTS[deck]) * track_rate) as f64;
            let loop_end = (params.get(ParamId::DECK_LOOP_ENDS[deck]) * track_rate) as f64;
            let loop_ab = params.get_bool(ParamId::DECK_LOOP_ABS[deck])
                && loop_end > loop_start
                && loop_start >= 0.0
                && tracks[deck].is_some_and(|track| loop_end <= track.frames() as f64);
            DeckTransport {
                track: tracks[deck],
                playing: shared.decks[deck].playing.load(ORDER),
                looping: params.get_bool(ParamId::DECK_LOOPS[deck]),
                loop_ab,
                loop_start,
                loop_end,
            }
        });
        let mut hard_seek = [false; DECK_COUNT];
        let mut smoothed_seek = [None; DECK_COUNT];
        let mut cue_seek_override = [false; DECK_COUNT];
        for (deck, transport) in transports.iter().enumerate() {
            // Before any seek: a jump on a paused deck must not play a brake tail from the cue.
            self.decks[deck].set_transport(transport.playing);
            let request = shared.decks[deck].seek.load();
            match request.frame() {
                None => self.applied_seek[deck] = SeekRequest::EMPTY,
                // Already applied and still waiting for its ramp to jump.
                Some(_) if request == self.applied_seek[deck] => {}
                Some(target) => {
                    self.applied_seek[deck] = request;
                    let last_frame = transport
                        .track
                        .map_or(0, |track| track.frames().saturating_sub(1));
                    let frame = target.min(last_frame);
                    if !request.is_smoothed() {
                        self.decks[deck].set_position(frame);
                        hard_seek[deck] = true;
                    } else if transport.track.is_some() {
                        if transport.playing && !self.decks[deck].is_backspinning() {
                            self.decks[deck].seek_smoothed(frame);
                            smoothed_seek[deck] = Some(frame);
                        } else {
                            // A paused deck renders no samples, so land directly; the next PLAY
                            // starts from the cue.
                            self.decks[deck].set_position(frame);
                            hard_seek[deck] = true;
                        }
                    }
                }
            }
            // Phase sync must not replace a user jump computed against the old playhead.
            cue_seek_override[deck] = self.applied_seek[deck].is_smoothed();
            let deck_shared = &shared.decks[deck];
            let pitch_percent = params.get(ParamId::DECK_PITCHES[deck]);
            self.decks[deck].set_pitch_percent(pitch_percent);
            self.decks[deck].set_vinyl_ramps_ms(
                params.get(ParamId::VINYL_START_MS),
                params.get(ParamId::VINYL_BRAKE_MS),
            );
            if deck_shared.snap_pitch.swap(false, ORDER) {
                self.decks[deck].snap_pitch_percent(pitch_percent);
            }
            self.decks[deck].set_nudge_percent(params.get(ParamId::DECK_NUDGES[deck]));
            if deck_shared.micro_fade_in.swap(false, ORDER) {
                self.decks[deck].start_micro_fade_in();
            }
        }

        // Step the per-deck DVS decoder, THRU processor, and state machine before clock & render.
        let thru_len = frames.min(self.dvs_thru_buf[0].len());
        let mut dvs_actions = [DvsDriveAction {
            effective_mode: DvsMode::Int,
            state: DvsMachineState::Idle,
            drive: DeckDrive::Internal,
            seek_to_frame: None,
            force_pause: false,
            thru_active: false,
            fallback_rate: None,
        }; DECK_COUNT];
        for (deck, transport) in transports.iter().enumerate() {
            self.dvs_slots[deck].drain_commands();
            let pitch_ratio =
                (1.0 + params.get(ParamId::DECK_PITCHES[deck]) / 100.0).clamp(0.5, 2.0);
            let nudge_ratio = (params.get(ParamId::DECK_NUDGES[deck]) / 100.0).clamp(-0.2, 0.2);
            let internal_rate = pitch_ratio + nudge_ratio;
            let track_frames = transport.track.map_or(0, Track::frames);
            // The timecode machine counts engine frames, the deck counts the track's own.
            let step = transport
                .track
                .map_or(1.0, |track| track.step_at(self.sample_rate));
            let to_engine = |frames: f64| if step == 1.0 { frames } else { frames / step };
            let action = self.dvs_slots[deck].step_block(
                thru_len,
                to_engine(self.decks[deck].position()),
                to_engine(track_frames as f64) as u64,
                internal_rate,
                self.dvs_thru_fade[deck].current() > 1.0e-5,
                &mut self.dvs_thru_buf[deck][..thru_len],
            );
            self.decks[deck].set_drive(action.drive);
            if let Some(frame) = action.seek_to_frame
                && transport.track.is_some()
            {
                let frame = if step == 1.0 {
                    frame
                } else {
                    (frame as f64 * step).round() as u64
                };
                let clamped = frame.min(track_frames.saturating_sub(1));
                self.decks[deck].seek_smoothed(clamped);
                smoothed_seek[deck] = Some(clamped);
                cue_seek_override[deck] = true;
            }
            if action.force_pause {
                shared.decks[deck].playing.store(false, ORDER);
                self.dvs_forced_pause[deck] = true;
            } else if self.dvs_forced_pause[deck] && action.state == DvsMachineState::Locked {
                self.dvs_forced_pause[deck] = false;
                shared.decks[deck].playing.store(true, ORDER);
            }
            self.dvs_thru_fade[deck].set(if action.thru_active { 1.0 } else { 0.0 });
            dvs_actions[deck] = action;
        }
        self.clock.set_timecode_driven([
            dvs_actions[0].effective_mode.is_timecode(),
            dvs_actions[1].effective_mode.is_timecode(),
        ]);

        // The master clock runs once per block from the same playheads the render loop uses.
        // Reading analysis guards is allocation-free; the `Arc` is only borrowed for the block.
        let analysis_guards = [
            shared.decks[0].analysis.load(),
            shared.decks[1].analysis.load(),
        ];
        let analyses = [
            analysis_guards[0]
                .as_ref()
                .map(|analysis| analysis.as_ref()),
            analysis_guards[1]
                .as_ref()
                .map(|analysis| analysis.as_ref()),
        ];
        let clock_inputs: [DeckClockInput<'_>; DECK_COUNT] = std::array::from_fn(|deck| {
            let live = params.get_bool(ParamId::DECK_SOURCES[deck]);
            let thru = dvs_actions[deck].thru_active;
            let dvs_running = dvs_actions[deck].effective_mode.is_timecode()
                && matches!(
                    dvs_actions[deck].state,
                    DvsMachineState::Locked
                        | DvsMachineState::Coasting
                        | DvsMachineState::FallbackInt
                );
            DeckClockInput {
                analysis: if live || thru { None } else { analyses[deck] },
                position_seconds: self.decks[deck].position()
                    / f64::from(tracks[deck].map_or(ENGINE_RATE, Track::sample_rate)),
                playback_rate: self.decks[deck].playback_rate(),
                playing: (transports[deck].playing || dvs_running) && !live && !thru,
                master: params.get_bool(ParamId::DECK_MASTERS[deck]),
                sync: params.get_bool(ParamId::DECK_SYNCS[deck]),
                key_lock: params.get_bool(ParamId::DECK_KEY_LOCKS[deck]),
                nudge_active: params.get(ParamId::DECK_NUDGES[deck]).abs() > 0.05,
            }
        });
        let clock_output = self.clock.update(
            clock_inputs,
            params.get(ParamId::TEMPO_BPM),
            params.get_bool(ParamId::ECHO_CLOCK_SYNC),
        );
        shared.clock.publish(clock_output.frame);
        let mut clock_seek = [None; DECK_COUNT];
        for (deck, transport) in transports.iter().enumerate() {
            let correction = clock_output.deck[deck];
            self.decks[deck].set_sync(
                correction.synced,
                correction.sync_rate * (1.0 + correction.phase_trim),
            );
            if let (Some(seconds), Some(track)) = (correction.seek_seconds, transport.track)
                && !cue_seek_override[deck]
            {
                let last_frame = track.frames().saturating_sub(1);
                let frame = track.frame_at(seconds).min(last_frame);
                self.decks[deck].seek_smoothed(frame);
                clock_seek[deck] = Some(frame);
            }
        }

        let live_sources = [
            params.get_bool(ParamId::DECK_A_SOURCE),
            params.get_bool(ParamId::DECK_B_SOURCE),
        ];
        for (deck, live) in live_sources.into_iter().enumerate() {
            let bus = &mut self.input_buses[deck];
            bus.set_buffer_target_ms(f32::from_bits(shared.live_buf_ms[deck].load(ORDER)));
            bus.set_hpf_hz(f32::from_bits(shared.live_hpf_hz[deck].load(ORDER)));
            bus.set_width_pct(f32::from_bits(shared.live_width_pct[deck].load(ORDER)));
            bus.set_riaa(shared.live_riaa[deck].load(ORDER));
            bus.read_block(frames, live);
        }
        let mic_enabled = params.get_bool(ParamId::MIC_ENABLED);
        let mic_ptt_held = shared.mic_ptt_hold.load(ORDER);
        self.mic_bus
            .set_buffer_target_ms(f32::from_bits(shared.mic_buf_ms.load(ORDER)));
        self.mic_bus.read_block(frames, mic_enabled);
        self.mic.set_targets(params, mic_ptt_held);

        let mut keylock_using = [false; DECK_COUNT];
        let mut keylock_owns_loop = [false; DECK_COUNT];
        for deck in 0..DECK_COUNT {
            let generation = shared.keylock_generation[deck].load(ORDER);
            let state = &mut self.keylock[deck];
            if state.generation != generation {
                *state = KeylockDeckState {
                    generation,
                    ..KeylockDeckState::default()
                };
            }
            let key_lock = params.get_bool(ParamId::DECK_KEY_LOCKS[deck]);
            let backspinning = self.decks[deck].is_backspinning();
            let speed = self.decks[deck].playback_rate();
            let loop_region = transports[deck].track.and_then(|track| {
                if transports[deck].loop_ab {
                    Some((
                        transports[deck].loop_start.max(0.0) as u64,
                        transports[deck].loop_end.max(0.0) as u64,
                    ))
                } else if transports[deck].looping {
                    Some((0, track.frames()))
                } else {
                    None
                }
            });
            let mut using = false;
            let mut owns_loop = false;
            if !live_sources[deck]
                && let Some(slot) = keylock_slots[deck].as_mut()
                && let Some(adapter) = slot.as_mut()
            {
                if key_lock != state.enabled {
                    if key_lock {
                        adapter.set_position(self.decks[deck].position_frames());
                        adapter.set_rate(speed);
                        adapter.set_enabled(true);
                    } else {
                        adapter.set_enabled(false);
                    }
                    state.enabled = key_lock;
                }
                if backspinning != state.backspin {
                    if backspinning {
                        adapter.set_backspin(true);
                    } else {
                        adapter.set_position(self.decks[deck].position_frames());
                        adapter.set_rate(speed);
                        adapter.set_backspin(false);
                    }
                    state.backspin = backspinning;
                }
                let out_of_range = !KeylockAdapter::supports_rate(speed);
                if out_of_range != state.varispeed_bypass {
                    if out_of_range {
                        adapter.set_varispeed_bypass(true);
                    } else {
                        adapter.set_position(self.decks[deck].position_frames());
                        adapter.set_rate(speed);
                        adapter.set_varispeed_bypass(false);
                    }
                    state.varispeed_bypass = out_of_range;
                }
                // Key-lock would hold the pitch through a PLAY or PAUSE ramp, so varispeed plays
                // it. The adapter stands still meanwhile: re-anchor it before it is pulled again,
                // or the playhead jumps back to where the ramp began.
                if !backspinning && self.decks[deck].is_transport_ramping() {
                    state.transport_ramp = true;
                } else if state.transport_ramp
                    && !backspinning
                    && !self.decks[deck].is_seek_ramping()
                {
                    // The loop goes first: the session rejects a target past an old loop's end.
                    if adapter.set_loop(loop_region) {
                        state.loop_region = loop_region;
                    }
                    // A refused position is tried again next block.
                    if adapter.set_position(self.decks[deck].position_frames()) {
                        adapter.set_rate(speed);
                        state.transport_ramp = false;
                    }
                }
                if state.transport_ramp {
                    // Varispeed owns the deck and its loop.
                } else if key_lock && !backspinning && !out_of_range {
                    let mut reanchor_ok = true;
                    let target = clock_seek[deck]
                        .or(smoothed_seek[deck])
                        .or_else(|| hard_seek[deck].then(|| self.decks[deck].position_frames()));
                    if let Some(target) = target
                        && !adapter.set_position(target)
                    {
                        reanchor_ok = false;
                    }
                    adapter.set_rate(speed);
                    let mut loop_ok = true;
                    if state.loop_region != loop_region {
                        if adapter.set_loop(loop_region) {
                            state.loop_region = loop_region;
                        } else {
                            loop_ok = false;
                        }
                    }
                    using = reanchor_ok
                        && loop_ok
                        && adapter.fault().is_none()
                        && !self.decks[deck].is_seek_ramping();
                    owns_loop = using && loop_region.is_some();
                } else if !backspinning && adapter.mix() > 0.0 {
                    // Key-lock was just released: keep pulling the adapter through its
                    // fade-out before handing the deck back to varispeed.
                    using = adapter.fault().is_none() && !self.decks[deck].is_seek_ramping();
                    state.loop_region = None;
                } else {
                    state.loop_region = None;
                }
            }
            keylock_using[deck] = using;
            keylock_owns_loop[deck] = owns_loop;
        }
        let fader_targets = ParamId::DECK_FADERS.map(|id| db_to_gain(params.get(id)));
        for (deck, &fader_target) in fader_targets.iter().enumerate() {
            self.deck_gains[deck].set(db_to_gain(params.get(ParamId::DECK_GAINS[deck])));
            self.deck_faders[deck].set(fader_target);
            self.cue_gains[deck].set(if params.get_bool(ParamId::DECK_MONITOR_CUES[deck]) {
                1.0
            } else {
                0.0
            });
            self.deck_echo_sends[deck].set(params.get(ParamId::DECK_ECHO_SENDS[deck]));
            self.deck_reverb_sends[deck].set(params.get(ParamId::DECK_REVERB_SENDS[deck]));
            // Hold inverts the stored FX switch for as long as the paddle is down. The gate's
            // existing one-pole smoothing de-clicks the punch and release; echo/reverb tails
            // outlive the gate because only the deck's send inputs are closed.
            let fx_enabled = params.get_bool(ParamId::DECK_FX_ENABLED[deck]);
            let fx_held = shared.fx_hold[deck].load(ORDER);
            self.deck_fx_gates[deck].set(if fx_enabled ^ fx_held { 1.0 } else { 0.0 });
            for band in 0..BAND_COUNT {
                let gain = db_to_gain(params.effective_band_db(deck, band));
                let killed = params.effective_band_killed(deck, band);
                self.band_gains[deck][band].set(gain);
                self.band_kill_gains[deck][band].set(if killed { 0.0 } else { 1.0 });
            }
        }

        let cue_frames: [u64; DECK_COUNT] = std::array::from_fn(|deck| {
            let cue = params.get(ParamId::DECK_CUE_POINTS[deck]) as f64;
            tracks[deck].map_or(0, |track| {
                track.frame_at(cue).min(track.frames().saturating_sub(1))
            })
        });
        for deck in 0..DECK_COUNT {
            let can_spin = !live_sources[deck] && tracks[deck].is_some();
            let spinning = self.decks[deck].is_backspinning();
            match shared.decks[deck].backspin.order(can_spin, spinning) {
                BackspinOrder::Start => self.decks[deck].start_backspin(),
                BackspinOrder::Continue => {}
                BackspinOrder::Cancel => self.decks[deck].cancel_backspin(),
                BackspinOrder::Stop => self.decks[deck].stop_backspin(),
            }
        }

        // A single-deck layout hides the crossfader and locks whichever deck is currently visible.
        let mut crossfade = crossfader_gains_with_cut_in(
            params.get(ParamId::CROSSFADER),
            CrossfaderCurve::from_choice(params.get_choice(ParamId::CROSSFADER_CURVE)),
            params.get(ParamId::CROSSFADER_CUT_IN_PCT),
        );
        if params.get_bool(ParamId::SINGLE_DECK_MODE) {
            crossfade = if shared.single_deck_side.load(ORDER) == 1 {
                [0.0, 1.0]
            } else {
                [1.0, 0.0]
            };
        }
        self.crossfade[0].set(crossfade[0]);
        self.crossfade[1].set(crossfade[1]);

        self.cue_mix.set(params.get(ParamId::CUE_MIX));
        self.cue_split
            .set(if params.get_bool(ParamId::CUE_SPLIT_MONO) {
                1.0
            } else {
                0.0
            });

        let crossover_sub = params.get(ParamId::CROSSOVER_SUB_HZ);
        let crossover_bass = params.get(ParamId::CROSSOVER_BASS_HZ);
        let crossover_mid = params.get(ParamId::CROSSOVER_MID_HZ);
        for deck_crossovers in &mut self.crossovers {
            for crossover in deck_crossovers {
                crossover.set_frequencies(crossover_sub, crossover_bass, crossover_mid);
            }
        }
        for crossover in &mut self.sampler_crossovers {
            crossover.set_frequencies(crossover_sub, crossover_bass, crossover_mid);
        }

        let echo_sync = params.get_bool(ParamId::ECHO_SYNC);
        let echo_bpm = if clock_output.frame.echo_clock_sync {
            let clock_bpm = self.clock.echo_bpm();
            if clock_bpm > 0.0 {
                clock_bpm
            } else {
                params.get(ParamId::TEMPO_BPM)
            }
        } else {
            params.get(ParamId::TEMPO_BPM)
        };
        let echo_time = if echo_sync {
            division_seconds(echo_bpm, params.get_choice(ParamId::ECHO_DIVISION))
        } else {
            params.get(ParamId::ECHO_TIME_MS) / 1_000.0
        };
        let echo_send = params.get(ParamId::ECHO_SEND);
        let echo_punch = params.get_bool(ParamId::ECHO_PUNCH);
        let echo_punch_hz = params.get(ParamId::ECHO_SEND_BANDPASS_HZ);
        let echo_punch_q = params.get(ParamId::ECHO_SEND_BANDPASS_Q);
        let reverb_send = params.get(ParamId::REVERB_SEND);
        let reverb_punch = params.get_bool(ParamId::REVERB_PUNCH);
        let reverb_punch_hz = params.get(ParamId::REVERB_SEND_BANDPASS_HZ);
        let reverb_punch_q = params.get(ParamId::REVERB_SEND_BANDPASS_Q);
        let filter_cutoff = params.get(ParamId::FILTER_CUTOFF_HZ);
        let filter_resonance = params.get(ParamId::FILTER_RESONANCE);
        let filter_mode = FilterMode::from_choice(params.get_choice(ParamId::FILTER_MODE));
        let filter_enabled = params.get_bool(ParamId::FILTER_ENABLED);
        let filter_routing = params.get_choice(ParamId::DUB_FILTER_ROUTING);
        let siren_on =
            params.get_bool(ParamId::SIREN_ENABLED) && params.get_bool(ParamId::SIREN_TRIGGER);
        let siren_waveform = SirenWaveform::from_choice(params.get_choice(ParamId::SIREN_WAVEFORM));
        let siren_lfo_shape =
            SirenLfoShape::from_choice(params.get_choice(ParamId::SIREN_LFO_SHAPE));
        let siren_pitch = params.get(ParamId::SIREN_PITCH_HZ);
        let siren_rate = params.get(ParamId::SIREN_RATE_HZ);
        let siren_depth = params.get(ParamId::SIREN_DEPTH);
        let siren_dry = params.get(ParamId::SIREN_DRY);
        let siren_echo_send = params.get(ParamId::SIREN_ECHO_SEND);
        let siren_reverb_send = params.get(ParamId::SIREN_REVERB_SEND);
        let master = db_to_gain(params.get(ParamId::MASTER_GAIN));
        let limiter_ceiling = db_to_gain(params.get(ParamId::LIMITER_CEILING)).clamp(0.01, 1.0);
        self.phones
            .set(params.get(ParamId::PHONES_LEVEL).clamp(0.0, 1.0));
        let sample_bank = shared.samples.load();
        let mut triggers = [0u64; PAD_COUNT];
        for (slot, trigger) in triggers.iter_mut().enumerate() {
            *trigger = shared.triggers[slot].load(ORDER);
        }
        let mut sample_starts = [0.0f32; PAD_COUNT];
        let mut sample_modes = [PadPlayMode::OneShot; PAD_COUNT];
        for slot in 0..PAD_COUNT {
            sample_starts[slot] = params.get(ParamId::SAMPLE_START[slot]);
            sample_modes[slot] =
                PadPlayMode::from_choice(params.get_choice(ParamId::SAMPLE_PLAY_MODE[slot]));
        }
        let mut recorder = shared.recording.try_lock().ok();
        let mut capturing =
            recorder
                .as_deref_mut()
                .and_then(|recording| match &mut recording.state {
                    TakeState::Capturing(store) => Some(store),
                    _ => None,
                });
        self.sampler
            .begin_block(&sample_bank, &triggers, &sample_starts, &sample_modes);
        self.sampler.begin_block_controls(
            &sample_bank,
            shared.sampler_stop_all.load(Ordering::Acquire),
            shared.sampler_cue_cmd.load(Ordering::Acquire),
        );

        self.fx_rack.set_targets(params, echo_time);
        self.limiter_ceiling.set(limiter_ceiling);
        for (deck, filter) in self.deck_filters.iter_mut().enumerate() {
            let id = ParamId::DECK_FILTERS[deck];
            let cutoff = params.get(id);
            filter.set_targets(
                cutoff,
                params.get(ParamId::DECK_RESONANCES[deck]),
                FilterMode::Low,
                cutoff < id.spec().max,
            );
        }
        for (filter, target) in self.wash.iter_mut().zip(&shared.wash_hz) {
            let hz = f32::from_bits(target.load(ORDER));
            filter.set_targets(hz, 0.707, FilterMode::High, hz > 0.0);
        }
        self.dub_filter_music.set_targets(
            filter_cutoff,
            filter_resonance,
            filter_mode,
            filter_enabled,
        );
        self.dub_filter_master.set_targets(
            filter_cutoff,
            filter_resonance,
            filter_mode,
            filter_enabled,
        );
        let lfo_rate = if params.get_bool(ParamId::FILTER_LFO_SYNC) {
            let frame = &clock_output.frame;
            let bpm = if frame.available && frame.master_bpm > 0.0 {
                frame.master_bpm
            } else {
                params.get(ParamId::TEMPO_BPM)
            };
            let id = ParamId::FILTER_LFO_RATE_HZ;
            lfo_synced_hz(id.spec().normalize(params.get(id)), bpm)
        } else {
            params.get(ParamId::FILTER_LFO_RATE_HZ)
        };
        self.filter_lfo.set(
            lfo_rate,
            LfoWave::from_choice(params.get_choice(ParamId::FILTER_LFO_WAVE)),
        );
        for filter in [&mut self.dub_filter_music, &mut self.dub_filter_master] {
            filter.set_dub_targets(
                params.get(ParamId::FILTER_DRIVE),
                params.get(ParamId::FILTER_LFO_DEPTH),
                params.get(ParamId::FILTER_MIX),
            );
        }
        self.filter_routing
            .set(if filter_routing == 0 { 0.0 } else { 1.0 });
        let aux_enabled = params.get_bool(ParamId::AUX_PUNCH_ENABLED);
        self.echo_send.set(echo_send);
        self.reverb_send.set(reverb_send);
        self.echo_punch.set_active(aux_enabled && echo_punch);
        self.reverb_punch.set_active(aux_enabled && reverb_punch);
        self.inserts.set_targets(params);

        self.echo_punch_bp.set(echo_punch_hz, echo_punch_q);
        self.reverb_punch_bp.set(reverb_punch_hz, reverb_punch_q);
        self.siren.set_waveform(siren_waveform);
        self.siren.set_lfo_shape(siren_lfo_shape);
        self.siren_dry.set(siren_dry);
        self.siren_echo.set(siren_echo_send);
        self.siren_reverb.set(siren_reverb_send);
        self.sampler_routing
            .set(if params.get_bool(ParamId::SAMPLER_THROUGH_KILLS) {
                1.0
            } else {
                0.0
            });
        let mut pad_gains = [0.0f32; PAD_COUNT];
        let mut pad_echo_sends = [0.0f32; PAD_COUNT];
        let mut pad_reverb_sends = [0.0f32; PAD_COUNT];
        for slot in 0..PAD_COUNT {
            pad_gains[slot] = params.get(ParamId::SAMPLE_GAIN[slot]);
            pad_echo_sends[slot] = params.get(ParamId::SAMPLE_ECHO_SEND[slot]);
            pad_reverb_sends[slot] = params.get(ParamId::SAMPLE_REVERB_SEND[slot]);
        }
        self.sampler
            .set_pad_targets(pad_gains, pad_echo_sends, pad_reverb_sends);
        self.master.set(master);

        let mut peaks_a = [0.0f32; BAND_COUNT];
        let mut peaks_b = [0.0f32; BAND_COUNT];
        let mut low_peak_a = 0.0f32;
        let mut low_peak_b = 0.0f32;
        let mut siren_peak = 0.0f32;
        let mut peak_l = 0.0f32;
        let mut peak_r = 0.0f32;
        let mut echo_return_peak = 0.0f32;
        let mut reverb_return_peak = 0.0f32;
        let mut mic_peak = 0.0f32;
        let mut mic_sum_sq = 0.0f64;
        let mut talkover_duck_db = 0.0f32;
        let mut sum_sq_l = 0.0f64;
        let mut sum_sq_r = 0.0f64;
        let mut gain_reduction_db = 0.0f32;
        let mut glue_gain_reduction_db = 0.0f32;
        let mut limiter_min_gain = 1.0f32;
        let mut clipped_l = false;
        let mut clipped_r = false;
        let mut ended = [false; DECK_COUNT];
        let mut backspin_landed = [false; DECK_COUNT];
        let cue_route = self.cue_route.load(ORDER);
        let dedicated_cue = cue_route != CUE_ROUTE_OFF;
        let separate_cue = cue_route == CUE_ROUTE_SEPARATE;

        for (frame, out) in output.chunks_exact_mut(channels.max(1)).enumerate() {
            let sample_output = self.sampler.next_frame();
            let sample_direct = sample_output.dry;
            let sampler_routing = self.sampler_routing.next();
            let (sample_split_left, sample_split_right) = if sampler_routing > 1.0e-5 {
                (
                    self.sampler_crossovers[0].split(sample_direct[0]),
                    self.sampler_crossovers[1].split(sample_direct[1]),
                )
            } else {
                ([0.0; 4], [0.0; 4])
            };

            let mut deck_output = [[0.0f32; 2]; DECK_COUNT];
            for (deck, transport) in transports.iter().enumerate() {
                let thru_weight = self.dvs_thru_fade[deck].next();
                let thru_sample = self.dvs_thru_buf[deck]
                    .get(frame)
                    .copied()
                    .unwrap_or([0.0, 0.0]);
                if dvs_actions[deck].thru_active {
                    // Freeze deck playhead while THRU is active; route raw vinyl (+ optional RIAA)
                    // directly into the deck's channel strip.
                    deck_output[deck] =
                        [thru_sample[0] * thru_weight, thru_sample[1] * thru_weight];
                    continue;
                }
                if live_sources[deck] {
                    deck_output[deck] = self.input_buses[deck].frame(frame);
                    continue;
                }
                if self.decks[deck].is_backspinning() {
                    if let Some(track) = transport.track {
                        let (sample, end) = self.decks[deck].next_backspin(track);
                        deck_output[deck] = sample;
                        if let Some(end) = end {
                            if end == super::deck::BackspinEnd::Landed {
                                // The request paused the deck; a PLAY since then still counts.
                                self.decks[deck].land_backspin(cue_frames[deck]);
                                backspin_landed[deck] = true;
                            }
                            shared.decks[deck].backspin.finish();
                        }
                    } else {
                        self.decks[deck].stop_backspin();
                        shared.decks[deck].backspin.finish();
                    }
                    continue;
                }
                let dvs_active_drive = dvs_actions[deck].effective_mode.is_timecode()
                    && !dvs_actions[deck].force_pause
                    && matches!(
                        dvs_actions[deck].state,
                        DvsMachineState::Locked
                            | DvsMachineState::Coasting
                            | DvsMachineState::FallbackInt
                            | DvsMachineState::Stopped
                    );
                // A paused deck keeps rendering while its platter brakes.
                let braking = self.decks[deck].is_braking()
                    && transport
                        .track
                        .is_some_and(|track| !self.decks[deck].at_or_past_end(track));
                if (!transport.playing && !dvs_active_drive && !braking)
                    || ended[deck]
                    || backspin_landed[deck]
                {
                    if thru_weight > 1.0e-5 {
                        deck_output[deck] =
                            [thru_sample[0] * thru_weight, thru_sample[1] * thru_weight];
                    }
                    continue;
                }
                let Some(track) = transport.track else {
                    continue;
                };
                if keylock_owns_loop[deck]
                    && keylock_using[deck]
                    && let Some(adapter) =
                        keylock_slots[deck].as_mut().and_then(|slot| slot.as_mut())
                {
                    let sample = self.decks[deck].next_sample_keylocked(track, adapter);
                    deck_output[deck] = if thru_weight > 1.0e-5 {
                        [
                            sample[0] * (1.0 - thru_weight) + thru_sample[0] * thru_weight,
                            sample[1] * (1.0 - thru_weight) + thru_sample[1] * thru_weight,
                        ]
                    } else {
                        sample
                    };
                    continue;
                }
                let past_loop_end =
                    transport.loop_ab && self.decks[deck].position() >= transport.loop_end;
                if self.decks[deck].at_or_past_end(track) || past_loop_end {
                    if transport.loop_ab || transport.looping {
                        let start = if transport.loop_ab {
                            transport.loop_start as u64
                        } else {
                            0
                        };
                        if self.decks[deck].is_braking() {
                            // `set_position` would stop a braking platter dead. This moves the
                            // playhead and leaves the brake running.
                            self.decks[deck].land_backspin(start);
                        } else {
                            self.decks[deck].set_position(start);
                        }
                    } else if self.decks[deck].seek_jump_pending() {
                        // Fall through and render, so the seek ramp runs and the jump lands. This
                        // wins over ending the track and over a record that keeps turning.
                    } else if dvs_actions[deck].effective_mode.is_timecode() {
                        // Keep DVS decks live at track end so the DJ can scratch backwards.
                        if thru_weight > 1.0e-5 {
                            deck_output[deck] =
                                [thru_sample[0] * thru_weight, thru_sample[1] * thru_weight];
                        }
                        continue;
                    } else {
                        ended[deck] = true;
                        continue;
                    }
                }
                let sample = if keylock_using[deck]
                    && let Some(adapter) =
                        keylock_slots[deck].as_mut().and_then(|slot| slot.as_mut())
                {
                    self.decks[deck].next_sample_keylocked(track, adapter)
                } else {
                    self.decks[deck].next_sample(track)
                };
                deck_output[deck] = if thru_weight > 1.0e-5 {
                    [
                        sample[0] * (1.0 - thru_weight) + thru_sample[0] * thru_weight,
                        sample[1] * (1.0 - thru_weight) + thru_sample[1] * thru_weight,
                    ]
                } else {
                    sample
                };
            }
            for (filter, frame) in self.wash.iter_mut().zip(&mut deck_output) {
                *frame = filter.process(*frame);
            }
            let deck_gain = [self.deck_gains[0].next(), self.deck_gains[1].next()];
            let deck_input = [
                [
                    deck_output[0][0] * deck_gain[0],
                    deck_output[0][1] * deck_gain[0],
                ],
                [
                    deck_output[1][0] * deck_gain[1],
                    deck_output[1][1] * deck_gain[1],
                ],
            ];
            let split_a_left = self.crossovers[0][0].split(deck_input[0][0]);
            let split_a_right = self.crossovers[0][1].split(deck_input[0][1]);
            let split_b_left = self.crossovers[1][0].split(deck_input[1][0]);
            let split_b_right = self.crossovers[1][1].split(deck_input[1][1]);

            // The crossfader and channel faders are the first post-isolator stages. Their
            // combined smoothed weights gate the dry signal, the per-deck aux sends and the
            // deck-fed punch taps together, so a deck parked fully on the far side or with its
            // fader down cannot leak dry or wet signal into the master.
            let xfade = [self.crossfade[0].next(), self.crossfade[1].next()];
            let fader = [self.deck_faders[0].next(), self.deck_faders[1].next()];
            let channel = [xfade[0] * fader[0], xfade[1] * fader[1]];
            // The universal per-deck FX gate gates the sends, punch taps and the deck's dry
            // path together. The inverse feeds a clean bypass that rejoins after the inserts.
            let fx_gate = [self.deck_fx_gates[0].next(), self.deck_fx_gates[1].next()];

            // Punch sends tap the pre-kill sum of both deck isolators, so a punched slice can
            // still reach the FX while the dry bands are muted. Each deck's tap follows that
            // deck's crossfader and channel fader weights so a muted deck contributes nothing.
            let punch_a = [
                split_a_left.iter().sum::<f32>(),
                split_a_right.iter().sum::<f32>(),
            ];
            let punch_b = [
                split_b_left.iter().sum::<f32>(),
                split_b_right.iter().sum::<f32>(),
            ];
            let music_punch = [
                punch_a[0] * channel[0] * fx_gate[0] + punch_b[0] * channel[1] * fx_gate[1],
                punch_a[1] * channel[0] * fx_gate[0] + punch_b[1] * channel[1] * fx_gate[1],
            ];

            let mut post_a = [0.0f32; 2];
            let mut post_b = [0.0f32; 2];
            let mut low_a = [0.0f32; 2];
            let mut low_b = [0.0f32; 2];
            let mut sample_filtered = [0.0f32; 2];
            let mut sample_send_gate = 0.0f32;

            for band in 0..BAND_COUNT {
                let gain_a = self.band_gains[0][band].next();
                let kill_a = self.band_kill_gains[0][band].next();
                let gain_b = self.band_gains[1][band].next();
                let kill_b = self.band_kill_gains[1][band].next();
                let left_a = split_a_left[band] * gain_a * kill_a;
                let right_a = split_a_right[band] * gain_a * kill_a;
                let left_b = split_b_left[band] * gain_b * kill_b;
                let right_b = split_b_right[band] * gain_b * kill_b;

                post_a[0] += left_a;
                post_a[1] += right_a;
                post_b[0] += left_b;
                post_b[1] += right_b;

                // LOW in Standard mode is bands 0 and 1 summed after gain and kill.
                if band < 2 {
                    low_a[0] += left_a;
                    low_a[1] += right_a;
                    low_b[0] += left_b;
                    low_b[1] += right_b;
                }

                // The sampler's through-kills mode follows Deck A's isolator strip.
                sample_filtered[0] += sample_split_left[band] * gain_a * kill_a;
                sample_filtered[1] += sample_split_right[band] * gain_a * kill_a;
                sample_send_gate = sample_send_gate.max((gain_a * kill_a).clamp(0.0, 1.0));

                peaks_a[band] = peaks_a[band].max(left_a.abs().max(right_a.abs()));
                peaks_b[band] = peaks_b[band].max(left_b.abs().max(right_b.abs()));
            }
            low_peak_a = low_peak_a.max(low_a[0].abs().max(low_a[1].abs()));
            low_peak_b = low_peak_b.max(low_b[0].abs().max(low_b[1].abs()));

            let cue_gain = [self.cue_gains[0].next(), self.cue_gains[1].next()];
            let deck_echo = [
                self.deck_echo_sends[0].next(),
                self.deck_echo_sends[1].next(),
            ];
            let deck_reverb = [
                self.deck_reverb_sends[0].next(),
                self.deck_reverb_sends[1].next(),
            ];
            // Cue taps stay pre-crossfader so the muted deck can still be previewed.
            // Pad headphone CUE auditions exclusively into this cue bus.
            let cue = [
                post_a[0] * cue_gain[0] + post_b[0] * cue_gain[1] + sample_output.cue[0],
                post_a[1] * cue_gain[0] + post_b[1] * cue_gain[1] + sample_output.cue[1],
            ];
            // Keep the original samples for FX bypass. The global Dub Filter stays downstream.
            let clean_a = post_a;
            let clean_b = post_b;
            let post_a = self.deck_filters[0].process(post_a);
            let post_b = self.deck_filters[1].process(post_b);
            let mut dry = [
                post_a[0] * channel[0] * fx_gate[0] + post_b[0] * channel[1] * fx_gate[1],
                post_a[1] * channel[0] * fx_gate[0] + post_b[1] * channel[1] * fx_gate[1],
            ];
            // A deck with FX OFF leaves the filtered colour path entirely; this clean signal is
            // summed back in immediately before Bus Glue, master gain and the limiter.
            let bypass = [
                clean_a[0] * channel[0] * (1.0 - fx_gate[0])
                    + clean_b[0] * channel[1] * (1.0 - fx_gate[1]),
                clean_a[1] * channel[0] * (1.0 - fx_gate[0])
                    + clean_b[1] * channel[1] * (1.0 - fx_gate[1]),
            ];
            let mut echo_input = [
                post_a[0] * deck_echo[0] * channel[0] * fx_gate[0]
                    + post_b[0] * deck_echo[1] * channel[1] * fx_gate[1],
                post_a[1] * deck_echo[0] * channel[0] * fx_gate[0]
                    + post_b[1] * deck_echo[1] * channel[1] * fx_gate[1],
            ];
            let mut reverb_input = [
                post_a[0] * deck_reverb[0] * channel[0] * fx_gate[0]
                    + post_b[0] * deck_reverb[1] * channel[1] * fx_gate[1],
                post_a[1] * deck_reverb[0] * channel[0] * fx_gate[0]
                    + post_b[1] * deck_reverb[1] * channel[1] * fx_gate[1],
            ];

            // Direct mode bypasses the isolator; through-kills routes the sample's dry signal
            // through the same band gains and kills. Its per-pad aux sends follow the isolator
            // gate so an all-band kill also clears the sample from the FX buses.
            let sample_dry = [
                sample_direct[0] + (sample_filtered[0] - sample_direct[0]) * sampler_routing,
                sample_direct[1] + (sample_filtered[1] - sample_direct[1]) * sampler_routing,
            ];
            let sample_send_gate =
                1.0 - sampler_routing + sampler_routing * sample_send_gate.clamp(0.0, 1.0);
            // AUX PUNCH taps the same sampler sum that feeds the dry bus and Dub Filter. In DIR
            // this is the kill-bypassed sample; in THRU it is the post-isolator sample, so a
            // punched slice always follows the sampler's own routing. Without this tap a pad
            // with both send knobs at 0% could never be thrown into the echo/verb.
            let music_punch = [
                music_punch[0] + sample_dry[0],
                music_punch[1] + sample_dry[1],
            ];
            dry[0] += sample_dry[0];
            dry[1] += sample_dry[1];
            echo_input[0] += sample_output.echo[0] * sample_send_gate;
            echo_input[1] += sample_output.echo[1] * sample_send_gate;
            reverb_input[0] += sample_output.reverb[0] * sample_send_gate;
            reverb_input[1] += sample_output.reverb[1] * sample_send_gate;

            // Dedicated Mic Channel: post-fader, post-mute FX sends feed the FX bus;
            // Talkover ducks Music Dry (Decks A/B + Sampler + Clean Bypass) while leaving
            // Dub Siren, Mic Direct, and FX returns unducked.
            let mic_raw = if mic_enabled {
                self.mic_bus.frame(frame)
            } else {
                [0.0, 0.0]
            };
            let mic_out = self.mic.process(mic_raw);
            mic_peak = mic_peak.max(mic_out.peak);
            mic_sum_sq += f64::from(mic_out.dry[0]) * f64::from(mic_out.dry[0])
                + f64::from(mic_out.dry[1]) * f64::from(mic_out.dry[1]);
            talkover_duck_db = talkover_duck_db.max(mic_out.duck_db);

            dry[0] *= mic_out.talkover_gain;
            dry[1] *= mic_out.talkover_gain;
            let bypass = [
                bypass[0] * mic_out.talkover_gain,
                bypass[1] * mic_out.talkover_gain,
            ];
            echo_input[0] += mic_out.echo_send[0];
            echo_input[1] += mic_out.echo_send[1];
            reverb_input[0] += mic_out.reverb_send[0];
            reverb_input[1] += mic_out.reverb_send[1];

            let siren = self
                .siren
                .process(siren_on, siren_pitch, siren_rate, siren_depth);
            let siren_dry = self.siren_dry.next();
            let siren_echo_send = self.siren_echo.next();
            let siren_reverb_send = self.siren_reverb.next();
            dry[0] += siren * siren_dry;
            dry[1] += siren * siren_dry;
            echo_input[0] += siren * siren_echo_send;
            echo_input[1] += siren * siren_echo_send;
            reverb_input[0] += siren * siren_reverb_send;
            reverb_input[1] += siren * siren_reverb_send;
            siren_peak = siren_peak.max(siren.abs());

            let echo_punch_gain = self.echo_punch.next();
            let reverb_punch_gain = self.reverb_punch.next();
            // The Mic joins the punch tap after its gain, HPF, EQ and mute/PTT gate.
            let punch_input = [
                music_punch[0] + mic_out.dry[0],
                music_punch[1] + mic_out.dry[1],
            ];
            let echo_punch_slice = self.echo_punch_bp.process(punch_input);
            let reverb_punch_slice = self.reverb_punch_bp.process(punch_input);
            let echo_send = self.echo_send.next();
            let reverb_send = self.reverb_send.next();
            echo_input[0] = (echo_input[0] + echo_punch_slice[0] * echo_punch_gain) * echo_send;
            echo_input[1] = (echo_input[1] + echo_punch_slice[1] * echo_punch_gain) * echo_send;
            reverb_input[0] =
                (reverb_input[0] + reverb_punch_slice[0] * reverb_punch_gain) * reverb_send;
            reverb_input[1] =
                (reverb_input[1] + reverb_punch_slice[1] * reverb_punch_gain) * reverb_send;

            let fx_out = self.fx_rack.process(echo_input, reverb_input);
            echo_return_peak = echo_return_peak.max(fx_out.echo_peak);
            reverb_return_peak = reverb_return_peak.max(fx_out.reverb_peak);
            let wet = fx_out.wet;

            // Music-only filters the dry bus and adds the wet returns afterwards. Master filters
            // the full post-FX sum. Outside a routing crossfade, only the active path runs.
            let routing = self.filter_routing.next();
            let sweep = self.filter_lfo.advance();
            let [left, right] = if routing <= 1.0e-5 {
                self.dub_filter_master.reset_if_active();
                let filtered_music = self.dub_filter_music.process_swept(dry, sweep);
                [filtered_music[0] + wet[0], filtered_music[1] + wet[1]]
            } else if routing >= 1.0 - 1.0e-5 {
                self.dub_filter_music.reset_if_active();
                self.dub_filter_master
                    .process_swept([dry[0] + wet[0], dry[1] + wet[1]], sweep)
            } else {
                let filtered_music = self.dub_filter_music.process_swept(dry, sweep);
                let filtered_master = self
                    .dub_filter_master
                    .process_swept([dry[0] + wet[0], dry[1] + wet[1]], sweep);
                [
                    filtered_music[0]
                        + wet[0]
                        + (filtered_master[0] - filtered_music[0] - wet[0]) * routing,
                    filtered_music[1]
                        + wet[1]
                        + (filtered_master[1] - filtered_music[1] - wet[1]) * routing,
                ]
            };

            // Colour is an insert on the processed path only; FX-OFF decks and Mic Direct
            // rejoin afterwards so Bus Glue then compresses the full mix before the limiter.
            let [left, right] = self.inserts.process_color([left, right]);
            let left = left + bypass[0] + mic_out.dry[0];
            let right = right + bypass[1] + mic_out.dry[1];
            let ([left, right], glue_reduction_db) = self.inserts.process_glue([left, right]);
            let master_gain = self.master.next();
            let ceiling = self.limiter_ceiling.next();
            let (pre_l, pre_r) = (left * master_gain, right * master_gain);
            let (blocked_l, blocked_r) = self.dc_blocker.process(pre_l, pre_r);
            let (master_left, master_right, limiter_gain, limited_l, limited_r) =
                self.limiter.process_gain(blocked_l, blocked_r, ceiling);
            let master_left = if master_left.is_finite() {
                master_left
            } else {
                0.0
            };
            let master_right = if master_right.is_finite() {
                master_right
            } else {
                0.0
            };

            // A dedicated phone route always leaves the main stream in clean stereo. The cue
            // monitor is still shaped by the per-deck cue switches, CUE MIX and PHONES, but it
            // keeps both channels instead of collapsing to the split-mono right ear.
            //
            // With no dedicated route, preserve the historical split-mono monitoring: master on
            // the left ear and a cue/master blend on the right. Both transitions are smoothed,
            // and the monitor passes through a soft ceiling so headphones never receive a
            // clipped signal. The recorder stays on the stereo master, before any split.
            let cue_mix = self.cue_mix.next();
            let cue_split = self.cue_split.next();
            let phones = self.phones.next();
            let master_mono = (master_left + master_right) * 0.5;
            let cue_mono = (cue[0] + cue[1]) * 0.5;
            let mono_blend = cue_mono + (master_mono - cue_mono) * cue_mix;
            let cue_monitor = protect_cue(mono_blend * phones);
            let (left, right) = if dedicated_cue {
                (master_left, master_right)
            } else {
                (
                    master_left + (master_mono - master_left) * cue_split,
                    master_right + (cue_monitor - master_right) * cue_split,
                )
            };
            let (cue_left, cue_right) = if dedicated_cue {
                let left_blend = cue[0] + (master_left - cue[0]) * cue_mix;
                let right_blend = cue[1] + (master_right - cue[1]) * cue_mix;
                (
                    protect_cue(left_blend * phones),
                    protect_cue(right_blend * phones),
                )
            } else {
                (cue_monitor, cue_monitor)
            };

            let left = if left.is_finite() { left } else { 0.0 };
            let right = if right.is_finite() { right } else { 0.0 };
            let cue_left = if cue_left.is_finite() { cue_left } else { 0.0 };
            let cue_right = if cue_right.is_finite() {
                cue_right
            } else {
                0.0
            };

            peak_l = peak_l.max(master_left.abs());
            peak_r = peak_r.max(master_right.abs());
            sum_sq_l += f64::from(master_left) * f64::from(master_left);
            sum_sq_r += f64::from(master_right) * f64::from(master_right);
            glue_gain_reduction_db = glue_gain_reduction_db.max(glue_reduction_db);
            limiter_min_gain = limiter_min_gain.min(limiter_gain);
            clipped_l |= limited_l;
            clipped_r |= limited_r;

            if let Some(store) = capturing.as_deref_mut() {
                store.push([master_left, master_right]);
            }

            match out {
                [mono] if channels == 1 => *mono = (left + right) * 0.5,
                [l, r, cl, cr, rest @ ..] if dedicated_cue => {
                    *l = left;
                    *r = right;
                    *cl = cue_left;
                    *cr = cue_right;
                    rest.fill(0.0);
                }
                [l, r, rest @ ..] => {
                    *l = left;
                    *r = right;
                    rest.fill(0.0);
                }
                _ => {}
            }
            if separate_cue
                && let Some(producer) = self.cue_producer.as_mut()
                && producer.slots() >= 2
            {
                // The producer never waits and the consumer never waits on it. A full ring
                // drops the newest frame; the receiver's fill servo absorbs the slip.
                let _ = producer.push(cue_left);
                let _ = producer.push(cue_right);
            }
        }

        let selected_pad = usize::from(shared.sampler_selected_pad.load(ORDER)).min(PAD_COUNT - 1);
        shared.sampler_cue_active.store(
            self.sampler
                .cue_active_pad()
                .map_or(u8::MAX, |pad| pad as u8),
            Ordering::Release,
        );
        shared
            .sampler_loop_mask
            .store(self.sampler.loop_active_mask(), Ordering::Release);
        shared.sampler_playhead.store(
            self.sampler
                .pad_playhead(selected_pad)
                .unwrap_or(-1.0)
                .to_bits(),
            Ordering::Release,
        );

        if let Some(store) = capturing {
            shared.recorded_frames.store(store.frames() as u64, ORDER);
            if store.full()
                && let Some(recording) = recorder.as_mut()
            {
                recording.stop();
            }
        }
        for (deck, ended) in ended.iter().enumerate() {
            if *ended {
                // Only clear `playing` if no new seek arrived while this block was rendering
                // (prevents a track-end overwrite from racing a user seek + PLAY).
                if shared.decks[deck].seek.load() == self.applied_seek[deck] {
                    shared.decks[deck].playing.store(false, ORDER);
                    shared.decks[deck].track_ended.store(true, ORDER);
                }
            }
            let position = self.decks[deck].position_frames();
            shared.decks[deck].position.store(position, ORDER);
            // The audio thread is the sole writer of the lock-free transport snapshot.
            let dvs_moving = dvs_actions[deck].effective_mode.is_timecode()
                && !dvs_actions[deck].force_pause
                && matches!(
                    dvs_actions[deck].state,
                    DvsMachineState::Locked
                        | DvsMachineState::Coasting
                        | DvsMachineState::FallbackInt
                );
            let is_playing = !live_sources[deck]
                && !dvs_actions[deck].thru_active
                && tracks[deck].is_some()
                && (shared.decks[deck].playing.load(ORDER) || dvs_moving);
            let direction = self.decks[deck].transport_direction(is_playing);
            shared.decks[deck].transport.store(DeckTransportSnapshot {
                playhead_samples: position,
                playback_rate: self.decks[deck].playback_rate(),
                direction,
                is_playing,
            });
            // Release the request only after the landed playhead is published. A backspin parks
            // the ramp, so the published playhead is the truth until it ends.
            let applied = self.applied_seek[deck];
            if applied != SeekRequest::EMPTY
                && (!applied.is_smoothed()
                    || !self.decks[deck].seek_jump_pending()
                    || self.decks[deck].is_backspinning())
            {
                shared.decks[deck].seek.consume(applied);
                self.applied_seek[deck] = SeekRequest::EMPTY;
            }
        }

        // Report silence after the gain smoother, so temporary EQ/FX can be restored
        // without a last audible burst. Finish the exponential tail below -100 dB.
        for (deck, gain) in self.crossfade.iter_mut().enumerate() {
            let silent = crossfade[deck] == 0.0 && gain.current() < 1.0e-5;
            if silent {
                gain.snap(0.0);
            }
            shared.fader_muted[deck].store(silent, ORDER);
        }
        // Finish the deck fader tail the same way; a closed fader must be exact zero. This is
        // independent of `fader_muted`, which tracks the crossfader alone for AutoDJ cleanup.
        for (fader, target) in self.deck_faders.iter_mut().zip(fader_targets) {
            if target == 0.0 && fader.current() < 1.0e-5 {
                fader.snap(0.0);
            }
        }
        let limiter_gain_reduction_db = if limiter_min_gain < 1.0 {
            -20.0 * limiter_min_gain.max(1.0e-6).log10()
        } else {
            0.0
        };
        gain_reduction_db = gain_reduction_db
            .max(glue_gain_reduction_db)
            .max(limiter_gain_reduction_db);

        shared.rendered_frames.fetch_add(frames as u64, ORDER);
        let frames = frames.max(1) as f64;
        shared.meters.publish(MeterFrame {
            bands: peaks_a,
            bands_b: peaks_b,
            low: [low_peak_a, low_peak_b],
            pads: self.sampler.take_peaks(),
            siren: siren_peak,
            peak_l,
            peak_r,
            rms_l: (sum_sq_l / frames).sqrt() as f32,
            rms_r: (sum_sq_r / frames).sqrt() as f32,
            echo_return: echo_return_peak,
            reverb_return: reverb_return_peak,
            mic_peak,
            mic_rms: (mic_sum_sq / (2.0 * frames)).sqrt() as f32,
            talkover_duck_db,
            gain_reduction_db,
            glue_gain_reduction_db,
            limiter_gain_reduction_db,
            clipped: clipped_l || clipped_r,
            clipped_l,
            clipped_r,
            ..MeterFrame::default()
        });
    }
}

#[inline]
fn db_to_gain(db: f32) -> f32 {
    if db <= GAIN_MIN_DB + 0.001 {
        0.0
    } else {
        10.0f32.powf(db / 20.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn test_shared() -> Shared {
        Shared::new(Arc::new(ParamStore::new()))
    }

    fn test_dsp() -> Dsp {
        let (_producer_a, consumer_a) = crate::audio::input::input_ring();
        let (_producer_b, consumer_b) = crate::audio::input::input_ring();
        let (_producer_mic, consumer_mic) = crate::audio::input::input_ring();
        Dsp::new(
            [
                InputBus::new(
                    consumer_a,
                    Arc::new(crate::audio::input::InputStats::default()),
                ),
                InputBus::new(
                    consumer_b,
                    Arc::new(crate::audio::input::InputStats::default()),
                ),
            ],
            InputBus::new(
                consumer_mic,
                Arc::new(crate::audio::input::InputStats::default()),
            ),
        )
    }

    fn test_sine_track(seconds: usize) -> Track {
        let frames = ENGINE_RATE as usize * seconds;
        let mut pcm = Vec::with_capacity(frames * 2);
        for index in 0..frames {
            let sample =
                (std::f32::consts::TAU * 220.0 * index as f32 / ENGINE_RATE as f32).sin() * 0.2;
            pcm.push(sample);
            pcm.push(sample);
        }
        Track::from_pcm("cue-target", ENGINE_RATE, 2, &pcm).unwrap()
    }

    #[test]
    fn device_lists_answer_from_cache_while_background_enumeration_is_blocked() {
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
        let params = Arc::new(ParamStore::new());
        let (engine, _) = Engine::new_with_output(params, AudioRoutingConfig::default(), true);
        let calls = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let scan_calls = calls.clone();
        let list: DeviceLister = Arc::new(move || {
            scan_calls.fetch_add(1, AtomicOrdering::SeqCst);
            let _ = started_tx.send(());
            let _ = release_rx
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .recv_timeout(Duration::from_secs(2));
            vec![DeviceCapabilities {
                id: "slow-1".to_owned(),
                name: "Slow Interface".to_owned(),
                host: "test".to_owned(),
                input_channels: 2,
                output_channels: 4,
                default_input: true,
                default_output: true,
                sample_rates: vec![48_000],
                buffer_frames_min: None,
                buffer_frames_max: None,
            }]
        });
        engine.set_device_scan_for_test(list);

        // Opening the hamburger calls these four getters. All must return from the cache
        // while the single background scan is still blocked inside the lister.
        let opened = Instant::now();
        assert!(engine.output_devices().is_empty());
        assert!(engine.phones_output_devices().is_empty());
        assert!(!engine.main_supports_ch34());
        assert!(engine.live_input_devices().is_empty());
        let (_, cached) = engine.audio_devices_capabilities(false);
        assert!(cached.is_empty());
        assert!(
            opened.elapsed() < Duration::from_millis(250),
            "device lists waited for the host enumeration"
        );

        started_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("scan worker did not start");
        assert_eq!(
            calls.load(AtomicOrdering::SeqCst),
            1,
            "overlapping list requests started extra scans"
        );

        // A RESCAN request while the scan is running is coalesced and returns at once.
        let rescan = Instant::now();
        engine.audio_devices_capabilities(true);
        assert!(rescan.elapsed() < Duration::from_millis(100));
        assert!(!engine.poll_device_scan());
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 1);

        release_tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !engine.poll_device_scan() {
            assert!(Instant::now() < deadline, "background scan did not finish");
            std::thread::yield_now();
        }

        let (outputs, phones, main_ch34) = engine.cached_output_catalog();
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].name, "Slow Interface");
        assert_eq!(outputs[0].channels, 4);
        assert_eq!(phones.len(), 1);
        assert!(!main_ch34, "headless runs have no Main Ch 3/4 route");
        let inputs = engine.cached_live_input_devices();
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].name, "Slow Interface");
        assert_eq!(inputs[0].channels, 2);
        assert_eq!(inputs[0].id.as_deref(), Some("slow-1"));
        let (generation, cached) = engine.audio_devices_capabilities(false);
        assert_eq!(generation, 1);
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].name, "Slow Interface");
    }

    #[test]
    fn loads_reject_stale_and_broken_tracks_and_clone_cleanly() {
        // Superseded preload cannot replace a newer track or start playback.
        {
            let shared = test_shared();
            let begin = |name: &str| {
                let load = DeckLoad::skip(name.into());
                shared.decks[1].load_slot().begin(load).unwrap().0
            };
            let stale = begin("stale.wav");
            let newest = begin("newest.wav");
            shared.decks[1].load_slot().cancel_autoplay();
            Engine::land_requested_track(&shared, 1, test_sine_track(1), false, newest).unwrap();
            let landed = shared.decks[1].load_slot().take_landed().unwrap();
            assert_eq!(landed.load.path, std::path::Path::new("newest.wav"));
            let generation = shared.decks[1].load_generation.load(ORDER);
            assert!(!shared.deck_is_playing(1));
            assert!(
                Engine::land_requested_track(&shared, 1, test_sine_track(2), false, stale).is_err()
            );
            assert_eq!(generation, shared.decks[1].load_generation.load(ORDER));
            assert!(!shared.deck_is_playing(1));
        }

        // Decode failures clear deck state and retry on both decks.
        {
            let shared = Arc::new(test_shared());
            let dir = std::env::temp_dir().join(format!("slktr-deck-retry-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let good = dir.join("good.wav");
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: ENGINE_RATE,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&good, spec).unwrap();
            for frame in 0..4_800i16 {
                let sample = (frame % 100) * 64;
                writer.write_sample(sample).unwrap();
                writer.write_sample(-sample).unwrap();
            }
            writer.finalize().unwrap();
            let bad = dir.join("bad.wav");
            std::fs::write(&bad, b"not an audio file").unwrap();

            for deck in 0..DECK_COUNT {
                Engine::request_deck_load_shared(&shared, deck, DeckLoad::skip(bad.clone()))
                    .unwrap();
                wait_deck_decode_idle(&shared, deck);
                assert!(
                    shared.decks[deck].load_slot().take_error().is_some(),
                    "deck {deck} decode failure was not reported"
                );
                assert!(shared.decks[deck].track.load().is_none());

                Engine::request_deck_load_shared(&shared, deck, DeckLoad::skip(good.clone()))
                    .unwrap();
                wait_deck_decode_idle(&shared, deck);
                assert!(
                    shared.decks[deck].load_slot().take_error().is_none(),
                    "deck {deck} retry reported an error"
                );
                let track = shared.decks[deck].track.load_full().expect("retry track");
                assert_eq!(track.frames(), 4_800);
                assert!(shared.decks[deck].playing.load(ORDER));
                let landed = shared.decks[deck].load_slot().take_landed().unwrap();
                assert_eq!((landed.load.request, &landed.load.path), (2, &good));
            }
            let _ = std::fs::remove_dir_all(&dir);
        }

        // Instant double clones shared track playhead and rate without clicks.
        {
            let shared = test_shared();
            set_clean_chain(&shared, 1.0);
            let track_frames = 4 * ENGINE_RATE as usize;
            // AC keeps the signal through the master DC blocker while staying slow enough that
            // the micro-fade step check still detects clicks.
            Engine::publish_track(&shared, 0, test_sine(track_frames, 80.0, 0.5), true, false)
                .unwrap();
            shared.params.set(ParamId::DECK_A_PITCH, 6.0);
            let mut analysis = TrackAnalysis::default();
            analysis.set_bpm(120.0, 1.0);
            assert!(shared.publish_deck_analysis(0, Some(Arc::new(analysis))));

            let mut dsp = test_dsp();
            let mut block = vec![0.0f32; 480 * 2];
            for _ in 0..100 {
                dsp.render(&shared, &mut block, 2);
            }
            let source = shared.deck_transport_snapshot(0);
            assert!(source.is_playing && source.direction == 1);
            assert!((source.playback_rate - 1.06).abs() < 1.0e-4);
            assert!(source.playhead_samples > 50_000);

            let summary = shared.instant_double(0).unwrap();
            assert_eq!(summary.name, "test-sine");
            let source_track = shared.decks[0].track.load_full().unwrap();
            let target_track = shared.decks[1].track.load_full().unwrap();
            assert!(
                Arc::ptr_eq(&source_track, &target_track),
                "Instant Doubles must share the decoded PCM Arc without re-decoding"
            );
            assert_eq!(shared.params.get(ParamId::DECK_B_PITCH), 6.0);
            assert_eq!(
                shared.decks[1].position.load(ORDER),
                source.playhead_samples
            );
            assert_eq!(
                shared.decks[1].seek.load().frame(),
                Some(source.playhead_samples)
            );
            assert!(shared.decks[1].playing.load(ORDER));
            assert!(shared.decks[1].snap_pitch.load(ORDER));
            assert!(shared.decks[1].micro_fade_in.load(ORDER));
            let source_analysis = shared.decks[0].analysis.load_full().unwrap();
            let target_analysis = shared.decks[1].analysis.load_full().unwrap();
            assert!(Arc::ptr_eq(&source_analysis, &target_analysis));

            let mut output = vec![0.0f32; 4096 * 2];
            dsp.render(&shared, &mut output, 2);
            assert!(output.iter().all(|sample| sample.is_finite()));
            assert!(!shared.decks[1].snap_pitch.load(ORDER));
            assert!(!shared.decks[1].micro_fade_in.load(ORDER));

            let peak_between = |start: usize, end: usize| {
                output[start * 2..end * 2]
                    .iter()
                    .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
            };
            // The limiter has no lookahead, so the first Instant Doubles frame is the
            // micro-fade's zero-gain first sample.
            assert!(
                output[0].abs() < 1.0e-5,
                "the first Instant Doubles frame should start at zero gain, got {}",
                output[0]
            );
            let early = peak_between(0, 48);
            assert!(
                early < 0.15,
                "the micro fade should ramp up gradually, early peak {early}"
            );
            let at_ramp_end = peak_between(192, 192 + 960);
            assert!(
                at_ramp_end > 0.45 && at_ramp_end < 0.54,
                "micro fade should reach full amplitude after 4 ms, got peak {at_ramp_end}"
            );
            let settled = peak_between(192 + 240, 192 + 240 + 960);
            assert!(
                (settled - 0.5).abs() < 0.03,
                "settled Instant Doubles level should match the test tone, got peak {settled}"
            );
            let max_step = output
                .as_chunks::<2>()
                .0
                .windows(2)
                .take(2048)
                .map(|frames| (frames[1][0] - frames[0][0]).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_step < 0.01,
                "the 4 ms micro fade should have no click, max step {max_step}"
            );

            let target = shared.deck_transport_snapshot(1);
            let expected_playhead = source.playhead_samples + (4096.0 * f64::from(1.06f32)) as u64;
            assert!(target.is_playing && target.direction == 1);
            assert!((target.playback_rate - 1.06).abs() < 1.0e-4);
            assert!(
                target.playhead_samples.abs_diff(expected_playhead) <= 2,
                "Deck B playhead {} should track source {expected_playhead}",
                target.playhead_samples
            );
            assert_eq!(
                target.playhead_samples,
                shared.decks[1].position.load(ORDER)
            );
        }
    }

    #[test]
    fn deck_filter_and_closed_fader_reach_silence() {
        // Wash and deck filter attenuate only the selected deck.
        {
            fn level(deck: usize, wash: bool, filtered: Option<usize>) -> f32 {
                let shared = test_shared();
                let mut dsp = test_dsp();
                shared.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
                shared
                    .params
                    .set(ParamId::CROSSFADER, if deck == 0 { -1.0 } else { 1.0 });
                Engine::publish_track(&shared, deck, test_sine_track(1), true, false).unwrap();
                if let Some(target) = filtered {
                    shared.params.set(ParamId::DECK_FILTERS[target], 40.);
                    shared.params.set(ParamId::DECK_RESONANCES[target], 1.2);
                }
                if wash {
                    shared.wash_hz[0].store(4000.0f32.to_bits(), ORDER);
                }
                let mut output = [0.0; 1024];
                for _ in 0..24 {
                    dsp.render(&shared, &mut output, 2);
                }
                assert_eq!(shared.rendered_frames.load(ORDER), 24 * 512);
                assert!(shared.fader_muted[1 - deck].load(ORDER));
                output.iter().map(|v| v * v).sum::<f32>().sqrt()
            }
            let dry = level(0, false, None);
            assert!(dry > 0.01 && level(0, true, None) < dry * 0.1);
            for deck in 0..2 {
                let baseline = level(deck, false, None);
                assert!(level(deck, false, Some(deck)) < baseline * 0.5);
                assert_eq!(level(deck, false, Some(1 - deck)), baseline);
            }
            let incoming = level(1, false, None);
            assert!(incoming > 0.01 && (level(1, true, None) - incoming).abs() < 0.001);
        }

        // Closed deck fader snaps to zero without setting the crossfader muted flag.
        {
            let shared = test_shared();
            let mut dsp = test_dsp();
            shared.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
            shared.params.set(ParamId::CROSSFADER, 0.0);
            shared.params.set(ParamId::DECK_FADERS[0], -60.0);
            Engine::publish_track(&shared, 0, test_sine_track(1), true, false).unwrap();
            let mut output = vec![0.0f32; 512 * 2];
            for _ in 0..24 {
                dsp.render(&shared, &mut output, 2);
            }
            assert_eq!(
                dsp.deck_faders[0].current(),
                0.0,
                "a closed fader must finish at exact zero"
            );
            assert!(
                !shared.fader_muted[0].load(ORDER) && !shared.fader_muted[1].load(ORDER),
                "only the crossfader sets fader_muted"
            );
        }
    }

    #[test]
    fn seeks_jumps_and_keylock_stay_consistent() {
        // Smoothed cue seek uses ramp while playing and lands directly while paused.
        {
            let shared = test_shared();
            Engine::publish_track(&shared, 0, test_sine_track(6), true, false).unwrap();
            shared.params.set_bool(ParamId::DECK_A_SOURCE, false);
            let mut dsp = test_dsp();
            let mut output = vec![0.0f32; 256 * 2];
            dsp.render(&shared, &mut output, 2);
            assert!(!dsp.decks[0].is_seek_ramping());

            let target = 3 * u64::from(ENGINE_RATE);
            shared.decks[0].seek.post(SeekKind::Smoothed, target);
            dsp.render(&shared, &mut output, 2);
            assert!(
                shared.decks[0].playing.load(ORDER),
                "cue jump must keep playing"
            );
            assert!(
                dsp.decks[0].is_seek_ramping(),
                "a playing cue jump must use the anti-click seek ramp"
            );
            assert!(output.iter().all(|sample| sample.is_finite()));

            let mut settle = vec![0.0f32; 512 * 2];
            dsp.render(&shared, &mut settle, 2);
            assert!(settle.iter().all(|sample| sample.is_finite()));
            assert!(!dsp.decks[0].is_seek_ramping());
            let playing_position = shared.position_frames();
            assert!(
                playing_position >= target && playing_position < target + 2_000,
                "playing seek landed at {playing_position}, expected near {target}"
            );

            // Paused: no samples are rendered, so the cue lands directly and stays paused.
            shared.set_deck_playing(0, false);
            let paused_target = 4 * u64::from(ENGINE_RATE);
            shared.decks[0].seek.post(SeekKind::Smoothed, paused_target);
            dsp.render(&shared, &mut output, 2);
            assert!(
                !shared.decks[0].playing.load(ORDER),
                "cue jump must keep paused"
            );
            assert!(
                !dsp.decks[0].is_seek_ramping(),
                "a paused cue jump should land without leaving a ramp pending"
            );
            assert_eq!(shared.position_frames(), paused_target);
            assert!(output.iter().all(|sample| sample.is_finite()));
        }

        // Keylock engages reanchors on a cue seek and fades back to varispeed.
        {
            let shared = test_shared();
            Engine::publish_track(&shared, 0, test_sine_track(8), true, true).unwrap();
            shared.params.set_bool(ParamId::DECK_A_KEY_LOCK, true);
            shared.params.set_bool(ParamId::DECK_A_SOURCE, false);
            let mix = || {
                let adapter = shared.keylock[0].lock().unwrap();
                adapter.as_ref().map_or(0.0, |adapter| adapter.mix())
            };
            let mut dsp = test_dsp();
            let mut output = vec![0.0f32; 512 * 2];
            for _ in 0..200 {
                dsp.render(&shared, &mut output, 2);
                assert!(output.iter().all(|sample| sample.is_finite()));
            }
            let initial_mix = mix();
            assert!(
                initial_mix > 0.9,
                "key-lock should be engaged before the cue jump"
            );

            let target = 5 * u64::from(ENGINE_RATE);
            shared.decks[0].seek.post(SeekKind::Smoothed, target);
            let mut probe = vec![0.0f32; 64 * 2];
            dsp.render(&shared, &mut probe, 2);
            assert!(dsp.decks[0].is_seek_ramping());
            assert!(shared.decks[0].playing.load(ORDER));
            let anchored = shared.keylock[0]
                .lock()
                .unwrap()
                .as_ref()
                .map_or(u64::MAX, |adapter| adapter.position_frame());
            assert!(
                anchored.abs_diff(target) < 512,
                "key-lock re-anchor landed at {anchored}, expected near {target}"
            );

            for _ in 0..60 {
                dsp.render(&shared, &mut output, 2);
                assert!(output.iter().all(|sample| sample.is_finite()));
            }
            assert!(!dsp.decks[0].is_seek_ramping());
            let mix_after = mix();
            assert!(
                mix_after > 0.85,
                "key-lock should re-engage after the cue jump, got {mix_after}"
            );
            let position = shared.position_frames();
            assert!(
                position > target && position < target + 40_000,
                "deck position after keylocked cue jump was {position}, target {target}"
            );

            shared.params.set_bool(ParamId::DECK_A_KEY_LOCK, false);
            for _ in 0..40 {
                dsp.render(&shared, &mut output, 2);
                assert!(output.iter().all(|sample| sample.is_finite()));
            }
            assert!(mix() < 0.01, "key-lock should fade back to varispeed");
        }

        // Chained seeks accumulate before and after the audio thread sees them.
        {
            #[derive(Clone, Copy, Debug)]
            enum Step {
                Cue,
                Jump(i32),
            }
            use Step::{Cue, Jump};

            let second = u64::from(ENGINE_RATE);
            let (start, cue, beat) = (10 * second, 2 * second, second / 2);
            let cases: [(&[Step], u64); 4] = [
                (&[Cue, Jump(4)], cue + 4 * beat),
                (&[Jump(4), Jump(4), Jump(4)], start + 12 * beat),
                (&[Jump(4), Cue], cue),
                (&[Jump(4), Jump(-4)], start),
            ];
            // Frames rendered between requests: none, or a block shorter than the ramp midpoint.
            for (steps, expected) in cases {
                for (playing, between) in [(true, 0), (true, 64), (false, 0), (false, 64)] {
                    let shared = test_shared();
                    let track = test_dc(20 * second as usize, 0.25);
                    Engine::publish_track(&shared, 0, track, true, false).unwrap();
                    shared.params.set_bool(ParamId::DECK_A_SOURCE, false);
                    shared.set_deck_playing(0, playing);
                    shared.set_deck_position(0, start);
                    let mut dsp = test_dsp();

                    for &step in steps {
                        match step {
                            Cue => shared.decks[0].seek.post(SeekKind::Hard, cue),
                            Jump(beats) => assert!(shared.beat_jump_deck(0, beats, Some(120.0))),
                        }
                        if between > 0 {
                            dsp.render(&shared, &mut vec![0.0; between * 2], 2);
                        }
                    }
                    let mut settle = [0.0; 1024 * 2];
                    dsp.render(&shared, &mut settle, 2);
                    assert_eq!(shared.decks[0].seek.load(), SeekRequest::EMPTY);
                    let position = shared.position_frames();
                    // A playing deck keeps advancing by at most what was rendered.
                    let slack = if playing { 1024 + 3 * 64 } else { 0 };
                    assert!(
                        (expected..=expected + slack).contains(&position),
                        "{steps:?} playing={playing} between={between}: {position} != {expected}"
                    );
                }
            }

            // Cue then play on an ended deck resumes at the cue instead of restarting at zero.
            let params = Arc::new(ParamStore::new());
            let (engine, _) = Engine::new_with_output(params, AudioRoutingConfig::default(), true);
            let track = test_dc(4 * second as usize, 0.25);
            Engine::publish_track(&engine.shared, 0, track, false, false).unwrap();
            engine.shared.set_deck_position(0, 4 * second);
            engine.shared.decks[0].seek.clear();
            engine.seek_deck_seconds(0, 2.0);
            engine.play_deck(0);
            assert_eq!(engine.position_deck_seconds(0), 2.0);
        }

        // Beat jump shifts playhead by 4 8 16 beats and clamps bounds.
        {
            let shared = test_shared();
            set_clean_chain(&shared, -1.0);
            let second = u64::from(ENGINE_RATE);
            let track_len = 12 * second;
            Engine::publish_track(&shared, 0, test_dc(track_len as usize, 0.25), true, false)
                .unwrap();
            let mut analysis = TrackAnalysis::default();
            analysis.set_bpm(120.0, 1.0);
            assert!(shared.publish_deck_analysis(0, Some(Arc::new(analysis))));
            let mut dsp = test_dsp();
            let mut probe = vec![0.0f32; 32 * 2];
            let mut ramp = vec![0.0f32; 480 * 2];
            // 120 BPM at 48 kHz = 24,000 samples per beat.
            let beat = 24_000_i64;
            let cases = [
                (4, 6 * second),
                (8, 6 * second),
                (16, 2 * second),
                (-4, 6 * second),
                (-8, 6 * second),
                (-16, 10 * second),
                (-4, second / 2),
                (4, 11 * second + second / 2),
            ];
            for (beats, start) in cases {
                shared.set_deck_position(0, start);
                shared.set_deck_playing(0, true);
                shared.decks[0].track_ended.store(false, ORDER);
                dsp.render(&shared, &mut probe, 2);
                let before = shared.deck_transport_snapshot(0).playhead_samples;
                assert_eq!(
                    before,
                    start + 32,
                    "probe should advance from the hard seek at {start}"
                );
                assert!(
                    shared.beat_jump_deck(0, beats, None),
                    "beat jump {beats} from {start} should succeed"
                );
                let expected =
                    (before as i64 + i64::from(beats) * beat).clamp(0, track_len as i64) as u64;
                assert_eq!(
                    shared.decks[0].seek.load().frame(),
                    Some(expected),
                    "queued target for {beats} beats from {before}"
                );
                assert!(!shared.decks[0].track_ended.load(ORDER));

                dsp.render(&shared, &mut ramp, 2);
                assert!(ramp.iter().all(|sample| sample.is_finite()));
                let position = shared.decks[0].position.load(ORDER);
                if expected == track_len {
                    assert_eq!(position, track_len, "upper clamp for {beats} beats");
                    assert!(shared.decks[0].track_ended.load(ORDER));
                    assert!(!shared.decks[0].playing.load(ORDER));
                } else {
                    // The 20 ms seek crossfade jumps at its midpoint (240 frames) and keeps
                    // advancing for the remaining 240 frames.
                    let landing = if expected == 0 { 240 } else { expected + 240 };
                    assert!(
                        position.abs_diff(landing) <= 1,
                        "playhead after {beats} beat jump from {start}: {position}, expected {landing}"
                    );
                }
                let transport = shared.deck_transport_snapshot(0);
                assert_eq!(transport.playhead_samples, position);
            }

            assert!(shared.publish_deck_analysis(0, None));
            shared.decks[0].seek.clear();
            assert!(!shared.beat_jump_deck(0, 4, None));
            assert_eq!(shared.decks[0].seek.load(), SeekRequest::EMPTY);
            assert!(shared.publish_deck_analysis(0, Some(Arc::new(TrackAnalysis::default()))));
            assert!(!shared.beat_jump_deck(0, 4, None));
            assert!(shared.beat_jump_deck(0, 4, Some(120.0)));
            assert_eq!(shared.decks[0].seek.load().frame(), Some(track_len));
            assert!(!shared.beat_jump_deck(1, 4, Some(120.0)));
        }

        // A deck parked at the end of its track by a turning record skipped its own seek ramp, so a
        // cue or needle drop could never bring it back.
        {
            let mut rig = DvsRig::new(DvsMode::Rel);
            let end = u64::from(ENGINE_RATE);
            Engine::publish_track(&rig.shared, 0, test_dc(end as usize, 0.25), true, false)
                .unwrap();
            rig.shared.params.set_bool(ParamId::DECK_A_SOURCE, false);
            rig.shared.set_deck_playing(0, true);
            for _ in 0..400 {
                rig.render(256, 0.5);
            }
            assert_eq!(rig.shared.deck_position_frames(0), end, "parked at the end");

            rig.shared.decks[0].seek.post(SeekKind::Smoothed, 4_800);
            for _ in 0..8 {
                rig.render(256, 0.5);
            }
            let position = rig.shared.decks[0].position.load(ORDER);
            assert!((4_800..9_600).contains(&position), "stuck at {position}");
            assert_eq!(rig.shared.decks[0].seek.load(), SeekRequest::EMPTY);
        }
    }

    #[test]
    fn engine_clock_publishes_half_time_sync_for_a_70_to_140_pair() {
        let shared = test_shared();
        let pcm = [0.05f32; 4096];
        let master_track = Track::from_pcm("master", ENGINE_RATE, 2, &pcm).unwrap();
        let dub_track = Track::from_pcm("dub", ENGINE_RATE, 2, &pcm).unwrap();
        Engine::publish_track(&shared, 0, master_track, true, false).unwrap();
        Engine::publish_track(&shared, 1, dub_track, true, false).unwrap();

        let mut master = TrackAnalysis::default();
        master.set_bpm(140.0, 1.0);
        master.beat_grid = crate::track_meta::BeatGrid::constant(140.0, 0.0);
        master.downbeat_offset = 0.0;
        let mut dub = TrackAnalysis::default();
        dub.set_bpm(70.0, 1.0);
        dub.beat_grid = crate::track_meta::BeatGrid::constant(70.0, 0.0);
        dub.downbeat_offset = 0.0;
        shared.decks[0].analysis.store(Some(Arc::new(master)));
        shared.decks[1].analysis.store(Some(Arc::new(dub)));

        shared.params.set_bool(ParamId::DECK_A_MASTER, true);
        shared.params.set_bool(ParamId::DECK_B_SYNC, true);
        shared.params.set_bool(ParamId::DECK_A_SOURCE, false);
        shared.params.set_bool(ParamId::DECK_B_SOURCE, false);
        let mut dsp = test_dsp();
        let mut output = vec![0.0f32; 256 * 2];
        dsp.render(&shared, &mut output, 2);

        let clock = shared.clock.snapshot();
        assert_eq!(clock.active_master, 0);
        assert!(clock.available);
        assert!((clock.master_bpm - 140.0).abs() < 1.0e-3);
        assert!(
            (clock.deck_bpm[1] - 70.0).abs() < 1.0e-3,
            "70 BPM should stay at native speed as a half-time follower: {}",
            clock.deck_bpm[1]
        );
        assert!(clock.sync[1]);
        assert!(output.iter().all(|sample| sample.is_finite()));
    }

    #[test]
    fn cue_routing_keeps_the_master_clean() {
        // Main ch34 keeps master clean and sends stereo cue to channels three four.
        {
            let shared = test_shared();
            let mut samples = Vec::with_capacity(4_096 * 2);
            for _ in 0..4_096 {
                samples.push(0.5);
                samples.push(0.0);
            }
            let track = Track::from_pcm("stereo", ENGINE_RATE, 2, &samples).unwrap();
            shared.set_deck_track(0, track);
            shared.set_deck_playing(0, true);
            shared.params.set_bool(ParamId::DECK_A_CUE, true);
            shared.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
            shared.params.set(ParamId::CUE_MIX, 0.0);
            shared.params.set(ParamId::PHONES_LEVEL, 0.8);

            let mut dsp = test_dsp();
            dsp.cue_route_handle()
                .store(CUE_ROUTE_MAIN_CH34, Ordering::Relaxed);
            let mut output = vec![0.0f32; 2_048 * 4];
            dsp.render(&shared, &mut output, 4);

            let mut peaks = [0.0f32; 4];
            for frame in output.as_chunks::<4>().0 {
                for (channel, value) in frame.iter().enumerate() {
                    peaks[channel] = peaks[channel].max(value.abs());
                }
            }
            assert!(peaks[0] > 0.1, "master left is missing: {peaks:?}");
            assert!(
                peaks[0] > peaks[1] * 4.0,
                "dedicated routing must ignore CUE SPLIT on the master: {peaks:?}"
            );
            assert!(peaks[2] > 0.1, "stereo cue left is missing: {peaks:?}");
            assert!(
                peaks[3] < 0.01,
                "the silent cue channel must stay silent: {peaks:?}"
            );
        }

        // Separate cue ring receives cue while main carries clean master.
        {
            let shared = test_shared();
            let mut samples = Vec::with_capacity(4_096 * 2);
            for _ in 0..4_096 {
                samples.push(0.5);
                samples.push(0.0);
            }
            let track = Track::from_pcm("stereo", ENGINE_RATE, 2, &samples).unwrap();
            shared.set_deck_track(0, track);
            shared.set_deck_playing(0, true);
            shared.params.set_bool(ParamId::DECK_A_CUE, true);
            shared.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
            shared.params.set(ParamId::CUE_MIX, 0.0);
            shared.params.set(ParamId::PHONES_LEVEL, 0.8);

            let (producer, mut consumer) = super::super::graph::cue_ring();
            let mut dsp = test_dsp();
            dsp.set_cue_producer(Some(producer));
            dsp.cue_route_handle()
                .store(CUE_ROUTE_SEPARATE, Ordering::Relaxed);
            let mut output = vec![0.0f32; 1_024 * 2];
            dsp.render(&shared, &mut output, 2);

            assert!(
                output
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .any(|frame| frame[0] > 0.1 && frame[1].abs() < 0.01),
                "the main stream must stay clean stereo master with CUE SPLIT on"
            );

            let mut cue = Vec::new();
            while let Ok(sample) = consumer.pop() {
                cue.push(sample);
            }
            let mut cue_peaks = [0.0f32; 2];
            for frame in cue.as_chunks::<2>().0 {
                cue_peaks[0] = cue_peaks[0].max(frame[0].abs());
                cue_peaks[1] = cue_peaks[1].max(frame[1].abs());
            }
            assert!(
                cue_peaks[0] > 0.1,
                "the separate cue ring stayed empty: {cue_peaks:?}"
            );
            assert!(
                cue_peaks[1] < 0.01,
                "the separate cue ring must preserve stereo: {cue_peaks:?}"
            );
        }
    }

    #[test]
    fn sampler_pcm_is_retired_safely_under_load() {
        // Pcm retirement preserves outstanding guards and rejects overload.
        {
            let shared = test_shared();
            let make = || Track::from_pcm("pin", ENGINE_RATE, 2, &[0.5, -0.5]).unwrap();
            let mut retained = Vec::new();
            for _ in 0..PCM_SLOTS {
                Engine::publish_track(&shared, 0, make(), false, false).unwrap();
                retained.push(shared.decks[0].track.load_full().unwrap());
            }
            let active = shared.decks[0].track.load_full().unwrap();
            assert!(Engine::publish_track(&shared, 0, make(), false, false).is_err());
            assert!(Arc::ptr_eq(
                &shared.decks[0].track.load_full().unwrap(),
                &active
            ));
            assert_eq!(shared.pcm.pinned_len(), PCM_SLOTS);

            // Keep one reader guard alive; release the rest so saturated pins can retire off-thread.
            let guard = retained.remove(0);
            let first = Arc::downgrade(&guard);
            drop(retained);
            shared.pcm.drain();
            assert_eq!(shared.pcm.pinned_len(), 2);
            std::thread::spawn(move || drop(guard)).join().unwrap();
            assert!(
                first.upgrade().is_some(),
                "retiring the render guard must not free PCM"
            );
            assert_eq!(shared.pcm.pinned_len(), 2);
            shared.pcm.drain();
            assert_eq!(shared.pcm.pinned_len(), 1);
            assert!(first.upgrade().is_none());
            Engine::publish_track(&shared, 0, make(), false, false).unwrap();
        }

        // Cleared pad keeps pcm until the last voice finishes.
        {
            let shared = test_shared();
            let mut dsp = test_dsp();
            let sample = Track::from_pcm("voice", ENGINE_RATE, 2, &[0.5; 1024]).unwrap();
            shared.set_sample(0, sample);
            shared.trigger_sample_now(0);
            dsp.render(&shared, &mut [0.0; 128], 2);
            shared.replace_sample(0, None).unwrap();
            shared.pcm.drain();
            shared.pcm.drain();
            // The active (empty) bank pin and the voice's Track pin remain shared.
            let counts = shared.pcm.pinned_strong_counts();
            assert_eq!(counts.len(), 2);
            assert!(counts.iter().all(|&count| count > 1));
            dsp.render(&shared, &mut [0.0; 8_192], 2);
            shared.pcm.drain();
            // Only the active empty bank pin remains; the freed voice track was reclaimed.
            let counts = shared.pcm.pinned_strong_counts();
            assert_eq!(counts.len(), 1);
            assert!(counts.iter().all(|&count| count > 1));
        }

        // Pcm retention budget survives a sixteen pad swap.
        {
            let shared = test_shared();
            let mut dsp = test_dsp();
            for slot in 0..PAD_COUNT {
                shared
                    .replace_sample(
                        slot,
                        Some(
                            Track::from_pcm(
                                &format!("pcm-{slot:02}"),
                                ENGINE_RATE,
                                2,
                                &[0.5; 1_024],
                            )
                            .unwrap(),
                        ),
                    )
                    .unwrap();
            }
            shared.trigger_sample_now(0);
            dsp.render(&shared, &mut [0.0; 128], 2);
            let guard = shared.samples.load_full();

            for slot in 0..PAD_COUNT {
                shared.replace_sample(slot, None).unwrap();
            }
            shared.pcm.drain();
            shared.pcm.drain();
            {
                let pinned = shared.pcm.pinned_len();
                assert!(pinned <= PCM_SLOTS);
                assert!(pinned >= PAD_COUNT + 2);
                assert!(
                    shared
                        .pcm
                        .pinned_strong_counts()
                        .iter()
                        .all(|&count| count > 1),
                    "a still-guarded bank must keep every pad's Track and SampleBank alive"
                );
            }

            drop(guard);
            shared.pcm.drain();
            // Only pad 1's voice and the active empty bank remain alive.
            let counts = shared.pcm.pinned_strong_counts();
            assert_eq!(counts.len(), 2);
            assert!(counts.iter().all(|&count| count > 1));
            dsp.render(&shared, &mut [0.0; 8_192], 2);
            shared.pcm.drain();
            let counts = shared.pcm.pinned_strong_counts();
            assert_eq!(counts.len(), 1);
            assert!(counts.iter().all(|&count| count > 1));
        }

        // Sampler bank saturation retires off reader and recovers.
        {
            let shared = test_shared();
            let make = |name: &str| Track::from_pcm(name, ENGINE_RATE, 2, &[0.5, -0.5]).unwrap();
            shared.replace_sample(0, Some(make("old"))).unwrap();
            let reader = shared.samples.load_full();
            let old_bank = Arc::downgrade(&reader);
            shared.replace_sample(0, Some(make("new"))).unwrap();
            std::thread::spawn(move || drop(reader)).join().unwrap();
            assert!(
                old_bank.upgrade().is_some(),
                "reader drop must not free a pinned replaced bank"
            );
            shared.pcm.drain();
            assert!(old_bank.upgrade().is_none());

            let mut retained = Vec::new();
            let mut overflow = None;
            for index in 0..PCM_SLOTS * 2 {
                match shared.replace_sample(0, Some(make(&format!("fill-{index}")))) {
                    Ok(()) => retained.push(shared.samples.load_full()),
                    Err(error) => {
                        overflow = Some(error);
                        break;
                    }
                }
            }
            assert!(
                overflow.is_some(),
                "saturated retirement capacity must reject before publication"
            );
            assert!(shared.pcm.pinned_len() <= PCM_SLOTS);
            let current = shared.samples.load_full();
            assert!(shared.replace_sample(0, Some(make("blocked"))).is_err());
            assert!(Arc::ptr_eq(&shared.samples.load_full(), &current));
            drop(retained);
            shared.pcm.drain();
            shared.pcm.drain();
            assert!(shared.pcm.pinned_len() <= 4);
            shared.replace_sample(0, Some(make("after"))).unwrap();
        }
    }

    #[test]
    fn concurrent_publishes_keep_the_newest_data() {
        // Concurrent pad commits merge all pads.
        {
            let shared = test_shared();
            for slot in 0..PAD_COUNT {
                shared
                    .replace_sample(
                        slot,
                        Some(
                            Track::from_pcm(
                                &format!("base-{slot:02}"),
                                ENGINE_RATE,
                                2,
                                &[0.1, -0.1],
                            )
                            .unwrap(),
                        ),
                    )
                    .unwrap();
            }

            // 15 pad commits + 1 concurrent clear + this thread.
            let gate = std::sync::Barrier::new(PAD_COUNT + 1);
            std::thread::scope(|scope| {
                for slot in 1..PAD_COUNT {
                    let shared = &shared;
                    let gate = &gate;
                    scope.spawn(move || {
                        gate.wait();
                        let track = Track::from_pcm(
                            &format!("pad-{slot:02}"),
                            ENGINE_RATE,
                            2,
                            &[0.2, -0.2],
                        )
                        .unwrap();
                        shared.replace_sample(slot, Some(track)).unwrap();
                    });
                }
                let shared = &shared;
                let gate = &gate;
                scope.spawn(move || {
                    gate.wait();
                    shared.replace_sample(0, None).unwrap();
                });
                gate.wait();
            });

            let bank = shared.samples.load();
            assert_eq!(bank.name(0), None);
            for slot in 1..PAD_COUNT {
                let expected = format!("pad-{slot:02}");
                assert_eq!(bank.name(slot), Some(expected.as_str()), "slot {slot}");
            }
        }

        // Replaced analysis retires off the reader and saturation keeps the current one.
        {
            let shared = test_shared();
            let old = Arc::new(TrackAnalysis::default());
            let new = Arc::new(TrackAnalysis::default());
            assert!(shared.publish_deck_analysis(0, Some(old.clone())));
            let reader = shared.decks[0].analysis.load_full().unwrap();
            let weak = Arc::downgrade(&old);
            assert!(shared.publish_deck_analysis(0, Some(new.clone())));
            drop(old);
            std::thread::spawn(move || drop(reader)).join().unwrap();
            assert!(
                weak.upgrade().is_some(),
                "reader thread must not free a replaced analysis"
            );
            assert!(
                shared.decks[0]
                    .analysis
                    .load_full()
                    .is_some_and(|current| Arc::ptr_eq(&current, &new))
            );
            shared.pcm.drain();
            assert!(
                weak.upgrade().is_none(),
                "off-thread drain should release the retired analysis"
            );

            // A full retirement list rejects before publication and keeps the current analysis.
            let shared = test_shared();
            let mut retained = Vec::new();
            for _ in 0..PCM_SLOTS {
                let analysis = Arc::new(TrackAnalysis::default());
                assert!(shared.publish_deck_analysis(0, Some(analysis.clone())));
                retained.push(analysis);
            }
            let current = shared.decks[0].analysis.load_full().unwrap();
            assert!(!shared.publish_deck_analysis(0, Some(Arc::new(TrackAnalysis::default()))));
            assert!(Arc::ptr_eq(
                &shared.decks[0].analysis.load_full().unwrap(),
                &current
            ));
            assert!(shared.pcm.pinned_len() <= PCM_SLOTS);
            drop(retained);
            shared.pcm.drain();
            assert!(shared.publish_deck_analysis(0, Some(Arc::new(TrackAnalysis::default()))));
        }
    }

    fn test_dc(frames: usize, value: f32) -> Track {
        Track::from_pcm("test-dc", ENGINE_RATE, 2, &vec![value; frames * 2]).unwrap()
    }

    fn test_sine(frames: usize, hz: f32, amplitude: f32) -> Track {
        let mut pcm = Vec::with_capacity(frames * 2);
        for index in 0..frames {
            let value =
                (std::f32::consts::TAU * hz * index as f32 / ENGINE_RATE as f32).sin() * amplitude;
            pcm.push(value);
            pcm.push(value);
        }
        Track::from_pcm("test-sine", ENGINE_RATE, 2, &pcm).unwrap()
    }

    fn rms_between(output: &[f32], start_frame: usize, end_frame: usize) -> f32 {
        let start = (start_frame * 2).min(output.len());
        let end = (end_frame * 2).min(output.len());
        let sum: f64 = output[start..end]
            .iter()
            .map(|value| f64::from(*value) * f64::from(*value))
            .sum();
        (sum / (end.saturating_sub(start)).max(1) as f64).sqrt() as f32
    }

    /// Renders one high-frequency pad through the master chain, optionally with the Dub Filter
    /// enabled, and returns the steady-state RMS.
    fn sampler_hf_rms(filter_enabled: bool, through_kills: bool) -> f32 {
        let shared = test_shared();
        let mut dsp = test_dsp();
        shared.set_sample(8, test_sine(9_600, 6_000.0, 0.6));
        shared.trigger_sample_now(8);
        shared.params.set(ParamId::SAMPLE_GAIN[8], 1.0);
        shared.params.set(ParamId::SAMPLE_ECHO_SEND[8], 0.0);
        shared.params.set(ParamId::SAMPLE_REVERB_SEND[8], 0.0);
        shared
            .params
            .set_bool(ParamId::SAMPLER_THROUGH_KILLS, through_kills);
        shared
            .params
            .set_bool(ParamId::FILTER_ENABLED, filter_enabled);
        shared.params.set(ParamId::FILTER_CUTOFF_HZ, 200.0);
        shared.params.set(ParamId::FILTER_RESONANCE, 0.707);
        shared.params.set(ParamId::FILTER_MODE, 0.0);
        shared.params.set(ParamId::DUB_FILTER_ROUTING, 0.0);
        let mut output = vec![0.0f32; 12_000 * 2];
        dsp.render(&shared, &mut output, 2);
        rms_between(&output, 2_400, 8_640)
    }

    fn sampler_hf_rms_with_color(color_enabled: bool) -> f32 {
        let shared = test_shared();
        let mut dsp = test_dsp();
        shared.set_sample(8, test_sine(9_600, 6_000.0, 0.6));
        shared.trigger_sample_now(8);
        shared.params.set(ParamId::SAMPLE_GAIN[8], 1.0);
        shared.params.set(ParamId::SAMPLE_ECHO_SEND[8], 0.0);
        shared.params.set(ParamId::SAMPLE_REVERB_SEND[8], 0.0);
        shared
            .params
            .set_bool(ParamId::COLOR_FILTER_ENABLED, color_enabled);
        shared.params.set(ParamId::COLOR_FILTER_SWEEP, -1.0);
        shared.params.set(ParamId::COLOR_FILTER_RESONANCE, 0.707);
        let mut output = vec![0.0f32; 12_000 * 2];
        dsp.render(&shared, &mut output, 2);
        rms_between(&output, 2_400, 8_640)
    }

    #[test]
    fn sampler_bus_reaches_fx_filters_and_kills() {
        // Aux punch throws sampler pad into echo and reverb.
        {
            let shared = test_shared();
            let mut dsp = test_dsp();
            // Pad 16 proves the second row is inside the shared punch tap.
            shared.set_sample(15, test_dc(4_800, 0.5));
            shared.trigger_sample_now(15);
            shared.params.set(ParamId::SAMPLE_GAIN[15], 1.0);
            shared.params.set(ParamId::SAMPLE_ECHO_SEND[15], 0.0);
            shared.params.set(ParamId::SAMPLE_REVERB_SEND[15], 0.0);
            shared.params.set_bool(ParamId::AUX_PUNCH_ENABLED, true);
            shared.params.set_bool(ParamId::ECHO_PUNCH, true);
            shared.params.set_bool(ParamId::ECHO_ENABLED, true);
            shared.params.set(ParamId::ECHO_RETURN, 1.0);
            shared.params.set(ParamId::ECHO_SEND, 1.0);
            shared.params.set(ParamId::ECHO_TIME_MS, 20.0);
            shared.params.set(ParamId::ECHO_FEEDBACK, 0.0);
            shared.params.set_bool(ParamId::ECHO_SYNC, false);

            let mut output = vec![0.0f32; 24_000 * 2];
            dsp.render(&shared, &mut output, 2);
            let meters = shared.meters.take();
            assert!(meters.pads[15] > 0.1, "pad 16 did not trigger");
            assert!(
                meters.echo_return > 0.01,
                "AUX PUNCH echo missed the sampler bus: {}",
                meters.echo_return
            );

            let shared = test_shared();
            let mut dsp = test_dsp();
            // Pad 9 covers the start of the second row.
            shared.set_sample(8, test_sine(4_800, 200.0, 0.5));
            shared.trigger_sample_now(8);
            shared.params.set(ParamId::SAMPLE_GAIN[8], 1.0);
            shared.params.set(ParamId::SAMPLE_ECHO_SEND[8], 0.0);
            shared.params.set(ParamId::SAMPLE_REVERB_SEND[8], 0.0);
            shared.params.set_bool(ParamId::AUX_PUNCH_ENABLED, true);
            shared.params.set_bool(ParamId::REVERB_PUNCH, true);
            shared.params.set_bool(ParamId::REVERB_ENABLED, true);
            shared.params.set(ParamId::REVERB_RETURN, 1.0);
            shared.params.set(ParamId::REVERB_SEND, 1.0);

            let mut output = vec![0.0f32; 48_000 * 2];
            dsp.render(&shared, &mut output, 2);
            let meters = shared.meters.take();
            assert!(meters.pads[8] > 0.1, "pad 9 did not trigger");
            assert!(
                meters.reverb_return > 0.001,
                "AUX PUNCH reverb missed the sampler bus: {}",
                meters.reverb_return
            );
        }

        // Second pad row sends reach the fx buses.
        {
            let shared = test_shared();
            let mut dsp = test_dsp();
            shared.set_sample(15, test_sine(4_800, 200.0, 0.5));
            shared.trigger_sample_now(15);
            shared.params.set(ParamId::SAMPLE_GAIN[15], 1.0);
            shared.params.set(ParamId::SAMPLE_ECHO_SEND[15], 1.0);
            shared.params.set(ParamId::SAMPLE_REVERB_SEND[15], 1.0);
            shared.params.set_bool(ParamId::AUX_PUNCH_ENABLED, false);
            shared.params.set_bool(ParamId::ECHO_ENABLED, true);
            shared.params.set_bool(ParamId::REVERB_ENABLED, true);
            shared.params.set(ParamId::ECHO_RETURN, 1.0);
            shared.params.set(ParamId::REVERB_RETURN, 1.0);
            shared.params.set(ParamId::ECHO_SEND, 1.0);
            shared.params.set(ParamId::REVERB_SEND, 1.0);
            shared.params.set(ParamId::ECHO_TIME_MS, 20.0);
            shared.params.set(ParamId::ECHO_FEEDBACK, 0.0);
            shared.params.set_bool(ParamId::ECHO_SYNC, false);

            let mut output = vec![0.0f32; 48_000 * 2];
            dsp.render(&shared, &mut output, 2);
            let meters = shared.meters.take();
            assert!(
                meters.echo_return > 0.001,
                "pad 16 echo send did not reach Tape Echo: {}",
                meters.echo_return
            );
            assert!(
                meters.reverb_return > 0.001,
                "pad 16 reverb send did not reach Reverb: {}",
                meters.reverb_return
            );
        }

        // Dub filter processes the sampler bus.
        {
            let bypassed = sampler_hf_rms(false, false);
            let filtered_dir = sampler_hf_rms(true, false);
            let filtered_thru = sampler_hf_rms(true, true);
            assert!(
                filtered_dir < bypassed * 0.5,
                "Dub Filter did not process the DIR sampler bus: {filtered_dir} vs {bypassed}"
            );
            assert!(
                filtered_thru < bypassed * 0.5,
                "Dub Filter did not process the THRU sampler bus: {filtered_thru} vs {bypassed}"
            );
        }

        // Master color and glue process the sampler bus.
        {
            let bypassed = sampler_hf_rms_with_color(false);
            let colored = sampler_hf_rms_with_color(true);
            assert!(
                colored < bypassed * 0.5,
                "Master Color did not process the sampler: {colored} vs {bypassed}"
            );

            let shared = test_shared();
            let mut dsp = test_dsp();
            shared.set_sample(15, test_dc(9_600, 0.8));
            shared.trigger_sample_now(15);
            shared.params.set(ParamId::SAMPLE_GAIN[15], 1.0);
            shared.params.set(ParamId::SAMPLE_ECHO_SEND[15], 0.0);
            shared.params.set(ParamId::SAMPLE_REVERB_SEND[15], 0.0);
            shared.params.set_bool(ParamId::BUS_GLUE_ENABLED, true);
            shared.params.set(ParamId::BUS_GLUE_MIX, 1.0);
            shared.params.set(ParamId::BUS_GLUE_THRESHOLD_DB, -40.0);
            let mut output = vec![0.0f32; 12_000 * 2];
            dsp.render(&shared, &mut output, 2);
            let meters = shared.meters.take();
            assert!(
                meters.glue_gain_reduction_db > 0.1,
                "Bus Glue did not see the sampler: {} dB",
                meters.glue_gain_reduction_db
            );
        }

        // Dir punch bypasses kills while thru follows them.
        {
            let direct = sampler_punch_echo_with_kills(false);
            let through = sampler_punch_echo_with_kills(true);
            assert!(
                direct > 0.01,
                "DIR punch was muted by the isolator: {direct}"
            );
            assert!(
                through < direct * 0.1,
                "THRU punch ignored the isolator kills: {through} vs {direct}"
            );
        }
    }

    fn sampler_punch_echo_with_kills(through: bool) -> f32 {
        let shared = test_shared();
        let mut dsp = test_dsp();
        shared.set_sample(15, test_dc(4_800, 0.5));
        for band in 0..BAND_COUNT {
            shared.params.set_bool(ParamId::BAND_KILLS[0][band], true);
        }
        shared
            .params
            .set_bool(ParamId::SAMPLER_THROUGH_KILLS, through);
        shared.params.set_bool(ParamId::AUX_PUNCH_ENABLED, true);
        shared.params.set_bool(ParamId::ECHO_PUNCH, true);
        shared.params.set_bool(ParamId::ECHO_ENABLED, true);
        shared.params.set(ParamId::ECHO_RETURN, 1.0);
        shared.params.set(ParamId::ECHO_SEND, 1.0);
        shared.params.set(ParamId::ECHO_TIME_MS, 20.0);
        shared.params.set(ParamId::ECHO_FEEDBACK, 0.0);
        shared.params.set_bool(ParamId::ECHO_SYNC, false);
        // Settle the routing and kill smoothers before the pad fires.
        dsp.render(&shared, &mut vec![0.0f32; 4_800 * 2], 2);
        shared.trigger_sample_now(15);
        let mut output = vec![0.0f32; 24_000 * 2];
        dsp.render(&shared, &mut output, 2);
        shared.meters.take().echo_return
    }

    #[test]
    fn recording_limit_discard_and_recovery() {
        // Recording limit retains exact stereo prefix and recovers after write error.
        {
            let shared = test_shared();
            let mut dsp = test_dsp();
            let dir = std::env::temp_dir().join(format!("slktr-take-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            for frames in [31, 32, 33] {
                shared
                    .recording
                    .lock()
                    .unwrap()
                    .start(RamTake::reserve(32).unwrap())
                    .unwrap();
                dsp.render(&shared, &mut vec![0.0; frames * 2], 2);
                assert_eq!(shared.recorded_frames.load(ORDER), frames.min(32) as u64);
                let mut recording = shared.recording.lock().unwrap();
                let info = recording.stop().unwrap();
                assert_eq!(info.full, frames >= 32);
                assert!(recording.start(RamTake::reserve(32).unwrap()).is_err());
                assert!(recording.write(info.id - 1, dir.join("stale.wav")).is_err());
                // The destination is a directory: final rename fails after WAV encoding.
                recording.write(info.id, dir.clone()).unwrap();
                assert!(recording.discard(info.id).is_none());
                assert!(recording.finish_write(true).unwrap().is_err());
                assert_eq!(recording.stop().unwrap().id, info.id);
                let path = recording.recover(&dir).unwrap().unwrap();
                let reader = hound::WavReader::open(path).unwrap();
                assert_eq!(reader.duration() as usize, frames.min(32));
                assert_eq!(reader.spec().channels, 2);
                assert!(recording.recover(&dir).is_none());
            }
            std::fs::remove_dir_all(dir).unwrap();
        }

        // Recording discard requires pending take and close does not duplicate.
        {
            let mut recording = Recording::new();
            for id in 1..=2 {
                let mut store = RamTake::reserve(2).unwrap();
                store.push([0.5, -0.5]);
                recording.start(store).unwrap();
                assert!(recording.discard(id).is_none());
                assert_eq!(recording.stop().unwrap().id, id);
                assert!(recording.discard(id - 1).is_none());
                assert!(recording.discard(id).is_some());
                assert!(recording.stop().is_none());
            }

            let mut recording = Recording::new();
            let mut take = RamTake::reserve(2).unwrap();
            take.push([0.25, -0.5]);
            recording.start(take).unwrap();
            let info = recording.stop().unwrap();
            let dir = std::env::temp_dir().join(format!("slktr-writing-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("saved.wav");
            recording.write(info.id, path.clone()).unwrap();
            assert!(recording.recover(&dir).is_none());
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
            let samples = hound::WavReader::open(path)
                .unwrap()
                .into_samples::<f32>()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(samples, [0.25, -0.5]);
            std::fs::remove_dir_all(dir).unwrap();
        }

        // A full take saves and an interrupted one is recovered.
        {
            let dir = std::env::temp_dir().join(format!("slktr-recording-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let frames = |path: &std::path::Path| {
                let reader = hound::WavReader::open(path).unwrap();
                assert_eq!(reader.spec().channels, 2);
                assert_eq!(reader.spec().sample_rate, ENGINE_RATE);
                reader.duration()
            };

            // The render thread fills the take, which then waits to be saved.
            let shared = test_shared();
            shared.set_track(test_dc(4_096, 0.25));
            shared.set_playing(true);
            let take = RamTake::reserve(1_024).unwrap();
            shared.recording.lock().unwrap().start(take).unwrap();
            test_dsp().render(&shared, &mut vec![0.0; 1_024 * 2], 2);
            let mut recording = shared.recording.lock().unwrap();
            assert!(matches!(recording.state, TakeState::PendingSave(_)));
            let take = recording.stop().unwrap();
            assert!(take.full);
            let path = dir.join("saved.wav");
            recording.write(take.id, path.clone()).unwrap();
            assert_eq!(recording.finish_write(true).unwrap().unwrap(), path);
            assert!(recording.stop().is_none());
            assert_eq!(frames(&path), 1_024);

            // Still capturing when the app stops.
            let mut recording = Recording::new();
            let mut take = RamTake::reserve(2_401).unwrap();
            for _ in 0..2_400 {
                take.push([0.25, 0.25]);
            }
            recording.start(take).unwrap();
            let path = recording.recover(&dir.join("recovered")).unwrap().unwrap();
            assert_eq!(frames(&path), 2_400);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    #[ignore = "requires a real audio output device"]
    fn real_output_opens_and_advances_transport() {
        super::super::output::REAL_TEST_OUTPUT.store(true, ORDER);
        if let Some(device) = super::super::output::output_devices().into_iter().next() {
            let engine = Engine::new(Arc::new(ParamStore::new()));
            let selection = engine.switch_output_device(Some(device.name.clone()));
            assert_eq!(
                selection.device.as_deref(),
                Some(device.name.as_str()),
                "{}",
                selection.note
            );
            std::thread::sleep(Duration::from_millis(150));
            assert!(engine.poll_output().is_none());
            engine.shutdown();
        }

        let engine = Engine::new(Arc::new(ParamStore::new()));
        engine.play();
        std::thread::sleep(Duration::from_millis(700));
        let position = engine.position_seconds();
        engine.pause();
        engine.shutdown();
        assert!(
            position > 0.05,
            "the output callback should advance the track, got {position:.3}s"
        );
    }

    #[test]
    fn shared_live_conditioning_applies_width_hpf_and_buffer_target_in_dsp() {
        use crate::audio::input::{InputStats, input_ring};
        let shared = test_shared();
        let (mut producer_a, consumer_a) = input_ring();
        let (_producer_b, consumer_b) = input_ring();
        let (_producer_mic, consumer_mic) = input_ring();
        let stats_a = Arc::new(InputStats::default());
        let stats_b = Arc::new(InputStats::default());
        let stats_mic = Arc::new(InputStats::default());
        shared.params.set_bool(ParamId::DECK_A_SOURCE, true);
        let mut dsp = Dsp::new(
            [
                InputBus::new(consumer_a, stats_a.clone()),
                InputBus::new(consumer_b, stats_b),
            ],
            InputBus::new(consumer_mic, stats_mic),
        );
        let block = 480usize;
        let mut output = vec![0.0f32; block * 2];
        let push_dc = |producer: &mut Producer<f32>, left: f32, right: f32, frames: usize| {
            for _ in 0..frames {
                producer.push(left).unwrap();
                producer.push(right).unwrap();
            }
        };

        // Width 0% from Shared -> mono sum at the input bus.
        shared.live_width_pct[0].store(0.0f32.to_bits(), ORDER);
        push_dc(&mut producer_a, 0.6, 0.2, 1200);
        for _ in 0..4 {
            push_dc(&mut producer_a, 0.6, 0.2, block);
            dsp.render(&shared, &mut output, 2);
        }
        let mono = dsp.input_buses[0].frame(block - 1);
        assert!(
            (mono[0] - 0.4).abs() < 1.0e-4 && (mono[1] - 0.4).abs() < 1.0e-4,
            "{mono:?}"
        );
        assert_eq!(mono[0], mono[1]);

        // Width 100% via Shared -> unchanged stereo.
        shared.live_width_pct[0].store(100.0f32.to_bits(), ORDER);
        for _ in 0..4 {
            push_dc(&mut producer_a, 0.6, 0.2, block);
            dsp.render(&shared, &mut output, 2);
        }
        let stereo = dsp.input_buses[0].frame(block - 1);
        assert!(
            (stereo[0] - 0.6).abs() < 1.0e-4 && (stereo[1] - 0.2).abs() < 1.0e-4,
            "{stereo:?}"
        );

        // HPF 100 Hz via Shared attenuates a 30 Hz input at the bus.
        shared.live_hpf_hz[0].store(100.0f32.to_bits(), ORDER);
        let delta = std::f32::consts::TAU * 30.0 / ENGINE_RATE as f32;
        let mut phase = 0.0f32;
        let mut energy = 0.0f32;
        let mut counted = 0usize;
        for index in 0..60 {
            for _ in 0..block {
                let value = phase.sin() * 0.4;
                producer_a.push(value).unwrap();
                producer_a.push(-value).unwrap();
                phase += delta;
                if phase >= std::f32::consts::TAU {
                    phase -= std::f32::consts::TAU;
                }
            }
            dsp.render(&shared, &mut output, 2);
            if index >= 20 {
                for frame in 0..block {
                    let sample = dsp.input_buses[0].frame(frame)[0];
                    energy += sample * sample;
                    counted += 1;
                }
            }
        }
        let rms = (energy / counted as f32).sqrt();
        assert!(
            rms < 0.1,
            "30 Hz should be attenuated by the 100 Hz HPF, rms {rms}"
        );
        assert!(
            rms > 0.001,
            "filtered signal should still be present, rms {rms}"
        );

        let (mut producer_a, consumer_a) = input_ring();
        let (_producer_b, consumer_b) = input_ring();
        let (_producer_mic, consumer_mic) = input_ring();
        let stats_a = Arc::new(InputStats::default());
        let stats_b = Arc::new(InputStats::default());
        let stats_mic = Arc::new(InputStats::default());
        let shared = test_shared();
        shared.params.set_bool(ParamId::DECK_A_SOURCE, true);
        shared.live_buf_ms[0].store(45.0f32.to_bits(), ORDER);
        let mut dsp = Dsp::new(
            [
                InputBus::new(consumer_a, stats_a.clone()),
                InputBus::new(consumer_b, stats_b),
            ],
            InputBus::new(consumer_mic, stats_mic),
        );
        let block = 480usize;
        let mut output = vec![0.0f32; block * 2];
        for _ in 0..2160 {
            producer_a.push(0.3).unwrap();
            producer_a.push(-0.3).unwrap();
        }
        for iteration in 0..5 {
            if iteration > 0 {
                for _ in 0..block {
                    producer_a.push(0.3).unwrap();
                    producer_a.push(-0.3).unwrap();
                }
            }
            dsp.render(&shared, &mut output, 2);
        }
        // 45 ms target (2160 frames) minus the 10 ms block just drained = ~35 ms post-block.
        let fill = stats_a.buffer_ms();
        assert!((33.0..37.0).contains(&fill), "45 ms target fill {fill} ms");
    }

    fn wait_deck_decode_idle(shared: &Shared, deck: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let slot = shared.decks[deck].load_slot();
            let idle = slot.loading().is_none();
            drop(slot);
            if idle {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "deck {deck} decode did not settle"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn set_clean_chain(shared: &Shared, crossfader: f32) {
        shared.params.set(ParamId::MASTER_GAIN, 0.0);
        shared.params.set(ParamId::CROSSFADER, crossfader);
        shared.params.set(ParamId::CROSSFADER_CURVE, 0.0);
        shared.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
        for deck in 0..DECK_COUNT {
            shared.params.set(ParamId::DECK_SOURCES[deck], 0.0);
            shared.params.set(ParamId::DECK_ECHO_SENDS[deck], 0.0);
            shared.params.set(ParamId::DECK_REVERB_SENDS[deck], 0.0);
            shared.params.set(ParamId::DECK_PITCHES[deck], 0.0);
            shared.params.set(ParamId::DECK_NUDGES[deck], 0.0);
            shared.params.set_bool(ParamId::DECK_KEY_LOCKS[deck], false);
            shared.params.set_bool(ParamId::DECK_SYNCS[deck], false);
            shared.params.set_bool(ParamId::DECK_FX_ENABLED[deck], true);
            for band in 0..BAND_COUNT {
                shared.params.set(ParamId::BAND_GAINS[deck][band], 0.0);
                shared
                    .params
                    .set_bool(ParamId::BAND_KILLS[deck][band], false);
                shared
                    .params
                    .set_bool(ParamId::BAND_KILL_MOMENTARIES[deck][band], false);
            }
        }
        shared.params.set(ParamId::ECHO_RETURN, 0.0);
        shared.params.set(ParamId::REVERB_RETURN, 0.0);
        shared.params.set_bool(ParamId::ECHO_ENABLED, false);
        shared.params.set_bool(ParamId::REVERB_ENABLED, false);
        shared.params.set_bool(ParamId::FILTER_ENABLED, false);
        shared.params.set_bool(ParamId::SIREN_ENABLED, false);
        shared.params.set_bool(ParamId::SIREN_TRIGGER, false);
        shared.params.set_bool(ParamId::COLOR_FILTER_ENABLED, false);
        shared.params.set_bool(ParamId::BUS_GLUE_ENABLED, false);
        shared.params.set_bool(ParamId::AUX_PUNCH_ENABLED, false);
        // Keep the isolator crossover fast so the DC click test settles well within 4 ms.
        shared.params.set(ParamId::CROSSOVER_SUB_HZ, 1_000.0);
        shared.params.set(ParamId::CROSSOVER_BASS_HZ, 5_000.0);
        shared.params.set(ParamId::CROSSOVER_MID_HZ, 12_000.0);
    }

    #[test]
    fn dvs_mode_changes_never_repeat_or_replace_thru_audio() {
        // Dvs mode transitions and thru passthrough render.
        {
            use crate::audio::cpal_input::{
                CaptureCommand, CaptureFormat, CaptureProcessor, CaptureSink, dvs_ring,
                process_capture_block,
            };
            use crate::audio::input::{InputStats, input_ring};
            use slktr_core::audio::dvs::PhonoEq;
            use slktr_core::audio::routing::ChannelPair;

            let shared = test_shared();
            let track = test_dc(4 * ENGINE_RATE as usize, 0.25);
            Engine::publish_track(&shared, 0, track, true, false).unwrap();
            shared.params.set_bool(ParamId::DECK_A_SOURCE, false);
            shared.set_deck_playing(0, true);
            shared.set_deck_position(0, ENGINE_RATE as u64);

            let (_, consumer_a) = input_ring();
            let (_, consumer_b) = input_ring();
            let (_, consumer_mic) = input_ring();
            let (dvs_slots, mut dvs_control) = dvs_bus();
            let handles = dvs_control.read_handles();
            let mut dsp = Dsp::new_with_dvs(
                [
                    InputBus::new(consumer_a, Arc::new(InputStats::default())),
                    InputBus::new(consumer_b, Arc::new(InputStats::default())),
                ],
                InputBus::new(consumer_mic, Arc::new(InputStats::default())),
                dvs_slots,
            );

            // Attach a raw 48 kHz capture ring to Deck A through the real CaptureProcessor.
            let (mut processor, mut cap_control) = CaptureProcessor::new(CaptureFormat {
                channels: 2,
                sample_rate: ENGINE_RATE,
            });
            let (feed, capture) = dvs_ring(ENGINE_RATE);
            assert!(
                cap_control
                    .send(CaptureCommand::Attach {
                        slot: 0,
                        pair: ChannelPair::CH_1_2,
                        sink: CaptureSink::Dvs(feed),
                    })
                    .is_ok()
            );
            assert!(dvs_control.attach_capture(0, capture).is_ok());

            // Transition INT -> ABS -> REL -> THRU and verify mode reporting.
            let mut settings = DvsDeckSettings::default();
            for mode in [DvsMode::Int, DvsMode::Abs, DvsMode::Rel, DvsMode::Thru] {
                settings.mode = mode;
                settings.riaa = if mode == DvsMode::Thru {
                    PhonoEq::Riaa
                } else {
                    PhonoEq::Line
                };
                assert!(dvs_control.configure_machine(0, settings).is_ok());
                let mut out = vec![0.0_f32; 512 * 2];
                dsp.render(&shared, &mut out, 2);
                assert_eq!(handles.status[0].effective_mode(), mode);
            }

            // In THRU mode, push a stereo 440 Hz tone into the raw DVS ring and verify it reaches
            // the master output while the deck playhead stays frozen.
            let frozen_pos = shared.position_frames();
            let mut tone = Vec::with_capacity(1024 * 2);
            for i in 0..1024 {
                let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / ENGINE_RATE as f32).sin()
                    * 0.4;
                tone.push(s);
                tone.push(s);
            }
            process_capture_block(&mut processor, &tone);
            let mut thru_out = vec![0.0_f32; 1024 * 2];
            dsp.render(&shared, &mut thru_out, 2);
            let peak = thru_out
                .iter()
                .copied()
                .map(f32::abs)
                .fold(0.0_f32, f32::max);
            assert!(
                peak > 0.01,
                "expected THRU signal on master output, peak={peak}"
            );
            assert_eq!(
                shared.position_frames(),
                frozen_pos,
                "playhead must stay frozen in THRU mode"
            );

            // Switch back to INT and drain retired resources cleanly.
            settings.mode = DvsMode::Int;
            assert!(dvs_control.configure_machine(0, settings).is_ok());
            let mut back = vec![0.0_f32; 512 * 2];
            dsp.render(&shared, &mut back, 2);
            assert_eq!(handles.status[0].effective_mode(), DvsMode::Int);
            let _ = dvs_control.drain_retired();
        }

        // The fade out of THRU used to replay the last captured block until it was inaudible.
        {
            let mut rig = DvsRig::new(DvsMode::Thru);
            for _ in 0..100 {
                rig.render(128, 0.5);
            }
            let peak = |rig: &DvsRig, from: usize| {
                rig.dsp.dvs_thru_buf[0][from..128]
                    .iter()
                    .flatten()
                    .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
            };
            assert!(peak(&rig, 0) > 0.4);

            // The record is lifted as the deck leaves THRU.
            assert!(
                rig.control
                    .configure_machine(0, DvsDeckSettings::default())
                    .is_ok()
            );
            rig.render(128, 0.0);
            assert!(rig.dsp.dvs_thru_fade[0].current() > 1.0e-5);
            assert!(peak(&rig, 32) < 0.05, "stale audio: {}", peak(&rig, 32));
        }

        // THRU has its own phono correction. The switch for LIVE must never add a second one.
        {
            let level = |live_riaa: bool| {
                let mut rig = DvsRig::new(DvsMode::Thru);
                rig.shared.params.set_bool(ParamId::DECK_A_SOURCE, true);
                rig.shared.live_riaa[0].store(live_riaa, ORDER);
                for _ in 0..200 {
                    rig.render(128, 0.1);
                }
                rig.shared.meters.take();
                for _ in 0..20 {
                    rig.render(128, 0.1);
                }
                rig.shared.meters.take().peak_l
            };
            let plain = level(false);
            assert!(plain > 0.01, "THRU is silent: {plain}");
            assert_eq!(level(true), plain);
        }
    }

    /// An engine whose Deck A hears a quadrature tone, which a DVS decoder reads as a record
    /// playing forwards at normal speed.
    struct DvsRig {
        shared: Shared,
        dsp: Dsp,
        control: DvsBusControl,
        processor: crate::audio::cpal_input::CaptureProcessor,
        _capture_control: crate::audio::cpal_input::CaptureControl,
        frame: usize,
    }

    impl DvsRig {
        fn new(mode: DvsMode) -> Self {
            use crate::audio::cpal_input::{
                CaptureCommand, CaptureFormat, CaptureProcessor, CaptureSink, dvs_ring,
            };
            use crate::audio::input::{InputStats, input_ring};
            use slktr_core::audio::routing::ChannelPair;

            let bus = || InputBus::new(input_ring().1, Arc::new(InputStats::default()));
            let (slots, mut control) = dvs_bus();
            let dsp = Dsp::new_with_dvs([bus(), bus()], bus(), slots);
            let (processor, mut capture_control) = CaptureProcessor::new(CaptureFormat {
                channels: 2,
                sample_rate: ENGINE_RATE,
            });
            let (feed, capture) = dvs_ring(ENGINE_RATE);
            let attach = CaptureCommand::Attach {
                slot: 0,
                pair: ChannelPair::CH_1_2,
                sink: CaptureSink::Dvs(feed),
            };
            assert!(capture_control.send(attach).is_ok());
            assert!(control.attach_capture(0, capture).is_ok());
            let settings = DvsDeckSettings {
                mode,
                ..DvsDeckSettings::default()
            };
            let (decoder, thru) = DvsBusControl::prepare_decoder(
                ENGINE_RATE,
                &settings.format.format(),
                settings.to_dvs_config(),
            );
            assert!(control.set_decoder(0, decoder, thru).is_ok());
            assert!(control.configure_machine(0, settings).is_ok());
            Self {
                shared: test_shared(),
                dsp,
                control,
                processor,
                _capture_control: capture_control,
                frame: 0,
            }
        }

        fn render(&mut self, frames: usize, level: f32) {
            let tone: Vec<f32> = (self.frame..self.frame + frames)
                .flat_map(|n| {
                    let (sin, cos) = ((n % 48) as f32 / 48.0 * std::f32::consts::TAU).sin_cos();
                    [cos * level, sin * level]
                })
                .collect();
            self.frame += frames;
            crate::audio::cpal_input::process_capture_block(&mut self.processor, &tone);
            let mut out = vec![0.0; frames * 2];
            self.dsp.render(&self.shared, &mut out, 2);
            assert!(out.iter().all(|sample| sample.is_finite()));
        }
    }
}
