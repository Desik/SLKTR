//! Output streams: Master, Cue and Booth routing, fallback and hot-plug recovery.
//!
//! The controller keeps two things apart. `wanted` is the routing the user chose; only the user
//! changes it. The active streams are what could be opened. When a device disappears the active
//! side falls back, `wanted` stays, and [`OutputController::restore`] returns to it later.
//!
//! The main stream owns the mixer and an [`OutputMatrix`], which places Master, Cue and Booth on
//! the main device's channels on one clock. A Cue or Booth on another device gets its own `cpal`
//! stream, fed by a lock-free ring. [`CueReceiver`] absorbs clock drift and sample-rate
//! differences there.
//!
//! System Default in plain stereo keeps using Rune, which follows the system's default device and
//! has a silent fallback. Everything else opens through `cpal`.
//!
//! Real-time rules: the `cpal` render callbacks own their state and take no lock. Rune only
//! accepts a shared callback, so that path uses one `try_lock` that nothing else ever holds.
//! Error callbacks only write atomics.

use super::devices::{self, Scope};
use super::engine::{CUE_ROUTE_MAIN_CH34, Dsp, Shared};
use super::graph::{CueReceiver, cue_ring};
use super::track::{ENGINE_RATE, ENGINE_RATES};
use crate::params::ParamId;
use crate::preset::PhonesOutput;
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use rune::{AudioOutput, AudioOutputSpec, AudioOutputState};
use slktr_core::asio_detect::AudioBackend;
use slktr_core::audio::output_matrix::{BUS_CHANNELS, MatrixControl, OutputMatrix, output_matrix};
use slktr_core::audio::routing::{
    AudioRoutingConfig, ChannelPair, DeviceCapabilities, DeviceRef, HotplugState, OutputAssignment,
    OutputPlan, StreamErrorKind,
};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ORDER: Ordering = Ordering::Relaxed;

/// Frames mixed at once. Larger device buffers are rendered in several passes.
const BLOCK_FRAMES: usize = 1_024;

/// A stream that ran this long was healthy, so its device is worth another automatic attempt.
/// A shorter run means the device fails on opening, and retrying would loop.
const STABLE_RUN: Duration = Duration::from_secs(5);

/// Length of the linear fade-in and fade-out applied when an output stream starts or stops.
const OUTPUT_RAMP_MS: u64 = 8;

/// Longest the control thread waits for active streams to finish a fade-out before an APPLY
/// rebuild. A dead or disconnected stream can never hold the UI longer than this.
const FADE_OUT_WAIT: Duration = Duration::from_millis(30);

/// Sleep between polls of the fade-out completion flag.
const FADE_OUT_POLL: Duration = Duration::from_millis(1);

const PHONES_OFF: &str = "PHONES OFF / SPLIT";
const STALLED: &str = "the audio device has stopped responding";

/// A physical or virtual output endpoint advertised by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    /// Stable system ID. Names can repeat; IDs do not.
    pub id: Option<String>,
    pub name: String,
    pub is_default: bool,
    /// Highest channel count the endpoint advertises.
    pub channels: u16,
}

impl OutputDevice {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_default(&self) -> bool {
        self.is_default
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Whether the endpoint advertises enough outputs for the Main Ch 3/4 route. Opening also
    /// requires a 48 kHz configuration, which [`supports_main_ch34`] checks.
    pub fn supports_main_ch34(&self) -> bool {
        self.channels >= 4
    }
}

/// Lists active output endpoints, default first and then alphabetically. Two identical
/// interfaces give two entries with the same name and different IDs.
///
/// `None` is the System Default selector; it is not returned in this list.
pub fn output_devices() -> Vec<OutputDevice> {
    devices::enumerate(Scope::Outputs)
        .into_iter()
        .map(|device| OutputDevice {
            id: (!device.id.is_empty()).then_some(device.id),
            name: device.name,
            is_default: device.default_output,
            channels: device.output_channels,
        })
        .collect()
}

/// Lists endpoints that can be used as a separate PHONES OUT. The current main endpoint is
/// excluded because opening the same stereo endpoint twice is not portable: use Main Ch 3/4 for
/// an interface that exposes four or more outputs.
pub fn phones_output_devices(main_device: Option<&str>) -> Vec<OutputDevice> {
    let excluded = main_device.map(str::to_owned).or_else(|| {
        devices::default_output_device().and_then(|device| devices::device_name(&device))
    });
    let mut devices = output_devices();
    if let Some(excluded) = excluded {
        devices.retain(|device| device.name != excluded);
    }
    devices
}

/// Whether the current main endpoint can open four or more output channels at the engine rate.
pub fn supports_main_ch34(device_name: Option<&str>, headless: bool) -> bool {
    if headless {
        return false;
    }
    let endpoint = match device_name {
        Some(name) => devices::find_output_device(&DeviceRef::from_name(name)),
        None => devices::default_output_device(),
    };
    endpoint.is_some_and(|endpoint| {
        ENGINE_RATES
            .iter()
            .any(|rate| max_main_channels(&endpoint, *rate) >= 4)
    })
}

// ---------------------------------------------------------------------------------------------
// Stream configuration

/// Preference order for sample formats SLKTR can convert to. `None` means unsupported.
fn format_rank(format: SampleFormat) -> Option<u8> {
    match format {
        SampleFormat::F32 => Some(0),
        SampleFormat::I32 => Some(1),
        SampleFormat::I24 => Some(2),
        SampleFormat::I16 => Some(3),
        SampleFormat::F64 => Some(4),
        _ => None,
    }
}

/// Highest usable channel count at `engine_rate`. The mixer runs at the main device's rate.
fn max_main_channels(device: &cpal::Device, engine_rate: u32) -> u16 {
    device
        .supported_output_configs()
        .into_iter()
        .flatten()
        .filter(|range| {
            format_rank(range.sample_format()).is_some()
                && (range.min_sample_rate()..=range.max_sample_rate()).contains(&engine_rate)
        })
        .map(|range| range.channels())
        .max()
        .unwrap_or(0)
}

/// Selects the smallest channel count that holds `min_channels` at `engine_rate`.
fn select_main_config(
    device: &cpal::Device,
    engine_rate: u32,
    min_channels: u16,
    buffer_frames: Option<u32>,
) -> Result<(cpal::StreamConfig, SampleFormat), String> {
    let best = device
        .supported_output_configs()
        .map_err(|error| error.to_string())?
        .filter(|range| {
            range.channels() >= min_channels
                && (range.min_sample_rate()..=range.max_sample_rate()).contains(&engine_rate)
        })
        .filter_map(|range| Some((format_rank(range.sample_format())?, range)))
        .min_by_key(|(rank, range)| (range.channels(), *rank));
    let Some((_, range)) = best else {
        return Err(format!(
            "no {min_channels}-channel configuration at {engine_rate} Hz"
        ));
    };
    let buffer_size = buffer_frames.map_or(cpal::BufferSize::Default, |frames| {
        cpal::BufferSize::Fixed(match *range.buffer_size() {
            cpal::SupportedBufferSize::Range { min, max } if min <= max => frames.clamp(min, max),
            _ => frames.max(1),
        })
    });
    Ok((
        cpal::StreamConfig {
            channels: range.channels(),
            // Always explicit: never leave the rate to the driver or to `cpal`.
            sample_rate: engine_rate,
            buffer_size,
        },
        range.sample_format(),
    ))
}

/// Whether a separate device with `channels` outputs can play `pair`. A mono device can play the
/// default pair as a centred mix.
fn holds_pair(pair: ChannelPair, channels: u16) -> bool {
    pair.fits(channels) || (channels == 1 && pair == ChannelPair::CH_1_2)
}

/// Selects a configuration for a separate Cue or Booth device. Unlike the main stream this may
/// run at any rate; `CueReceiver` resamples from the engine rate.
fn select_separate_config(
    device: &cpal::Device,
    engine_rate: u32,
    pair: ChannelPair,
) -> Result<(cpal::StreamConfig, SampleFormat), String> {
    let best = device
        .supported_output_configs()
        .map_err(|error| error.to_string())?
        .filter(|range| {
            holds_pair(pair, range.channels()) && range.min_sample_rate() <= range.max_sample_rate()
        })
        .filter_map(|range| {
            let rank = format_rank(range.sample_format())?;
            let rate = engine_rate.clamp(range.min_sample_rate(), range.max_sample_rate());
            Some((range.channels(), rate, rank, range.sample_format()))
        })
        // Stereo beats mono, then fewer spare channels, then the closest rate.
        .min_by_key(|(channels, rate, rank, _)| {
            (*channels == 1, *channels, rate.abs_diff(engine_rate), *rank)
        });
    let (channels, sample_rate, format) = match best {
        Some((channels, rate, _, format)) => (channels, rate, format),
        None => {
            let default = device
                .default_output_config()
                .map_err(|error| error.to_string())?;
            if !holds_pair(pair, default.channels()) {
                return Err(format!("it has no channels {pair}"));
            }
            (
                default.channels(),
                default.sample_rate(),
                default.sample_format(),
            )
        }
    };
    Ok((
        cpal::StreamConfig {
            channels,
            sample_rate,
            buffer_size: cpal::BufferSize::Default,
        },
        format,
    ))
}

// ---------------------------------------------------------------------------------------------
// Error state

/// Lock-free error state for one stream. The error callback writes it; the controller reads it.
/// Every stream gets a new one, so a closed stream cannot report on its replacement.
#[derive(Default)]
struct StreamHealth {
    /// First fatal `StreamErrorKind`, or `None`.
    fault: AtomicU8,
    /// Generation of the stream that reported `fault`.
    generation: AtomicU64,
    xruns: AtomicU32,
    realtime_denied: AtomicBool,
    device_changed: AtomicBool,
}

impl StreamHealth {
    /// Runs in the error callback: atomics only. Recoverable errors leave the stream playing.
    fn record(&self, generation: u64, kind: StreamErrorKind) {
        match kind {
            StreamErrorKind::None => {}
            StreamErrorKind::Xrun => {
                self.xruns.fetch_add(1, ORDER);
            }
            StreamErrorKind::RealtimeDenied => self.realtime_denied.store(true, ORDER),
            StreamErrorKind::DeviceChanged => self.device_changed.store(true, ORDER),
            StreamErrorKind::DeviceNotAvailable
            | StreamErrorKind::StreamInvalidated
            | StreamErrorKind::Backend => {
                // `cpal` runs one error callback at a time, so the first fault stays.
                if self.fault.load(ORDER) == StreamErrorKind::None as u8 {
                    self.generation.store(generation, ORDER);
                    self.fault.store(kind as u8, Ordering::Release);
                }
            }
        }
    }

    fn take_fault(&self, generation: u64) -> Option<StreamErrorKind> {
        let kind = StreamErrorKind::from_u8(self.fault.swap(0, Ordering::Acquire));
        (kind.is_fatal() && self.generation.load(ORDER) == generation).then_some(kind)
    }
}

fn classify(kind: cpal::ErrorKind) -> StreamErrorKind {
    match kind {
        cpal::ErrorKind::RealtimeDenied => StreamErrorKind::RealtimeDenied,
        cpal::ErrorKind::DeviceChanged => StreamErrorKind::DeviceChanged,
        cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::HostUnavailable => {
            StreamErrorKind::DeviceNotAvailable
        }
        cpal::ErrorKind::StreamInvalidated => StreamErrorKind::StreamInvalidated,
        _ => StreamErrorKind::Backend,
    }
}

fn fault_text(kind: StreamErrorKind) -> &'static str {
    match kind {
        StreamErrorKind::DeviceNotAvailable => "the device was disconnected",
        StreamErrorKind::StreamInvalidated => "the device or its settings changed",
        _ => "the audio driver reported an error",
    }
}

pub(crate) enum OutputFailure {
    MainLost(String),
    MainEnded,
    PhonesLost(String),
    BoothLost(String),
}

impl OutputFailure {
    pub fn pauses_transport(&self) -> bool {
        matches!(self, Self::MainLost(_) | Self::MainEnded)
    }

    pub fn message(&self) -> String {
        match self {
            Self::MainLost(reason) => format!("Audio device lost: {reason}"),
            Self::MainEnded => "Audio ended".into(),
            Self::PhonesLost(reason) | Self::BoothLost(reason) => reason.clone(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Render ownership

type DspReturn = Receiver<StreamDsp>;

/// The mixer and the matrix that routes it. This moves between the controller (no stream) and
/// the one live main stream, so the two never share it.
struct RenderCore {
    dsp: Dsp,
    matrix: OutputMatrix,
    /// Mixer bus scratch, allocated once.
    bus: Vec<f32>,
}

impl RenderCore {
    fn render(&mut self, shared: &Shared, output: &mut [f32], channels: usize) {
        let channels = channels.max(1);
        self.matrix
            .begin_block(channels, shared.params.get_bool(ParamId::CUE_SPLIT_MONO));
        for block in output.chunks_mut(BLOCK_FRAMES * channels) {
            let frames = block.len() / channels;
            let bus = self
                .bus
                .get_mut(..frames * BUS_CHANNELS)
                .unwrap_or_default();
            if !bus.is_empty() {
                self.dsp.render(shared, bus, BUS_CHANNELS);
            }
            self.matrix.write_block(bus, block, channels);
        }
        let peaks = self.matrix.take_peaks();
        shared.meters.publish_output_peaks(peaks.cue, peaks.booth);
    }
}

struct StreamDsp {
    shared: Arc<Shared>,
    core: Box<RenderCore>,
}

/// Moves the exclusive DSP ownership back to the controller when a stream callback closure is
/// dropped. Sending it through the pre-allocated handoff channel avoids freeing DSP buffers on
/// the audio/driver worker thread during teardown.
struct RenderLease {
    stream: Option<StreamDsp>,
    retire: Option<SyncSender<StreamDsp>>,
}

impl RenderLease {
    fn new(stream: StreamDsp) -> (Self, DspReturn) {
        let (retire_tx, retire_rx) = mpsc::sync_channel(1);
        (
            Self {
                stream: Some(stream),
                retire: Some(retire_tx),
            },
            retire_rx,
        )
    }

    fn render(&mut self, output: &mut [f32], channels: usize) {
        if let Some(stream) = &mut self.stream {
            stream.core.render(&stream.shared, output, channels);
        }
    }
}

impl Drop for RenderLease {
    fn drop(&mut self) {
        let (Some(stream), Some(retire)) = (self.stream.take(), self.retire.take()) else {
            return;
        };
        if let Err(error) = retire.try_send(stream) {
            let stream = match error {
                mpsc::TrySendError::Full(stream) | mpsc::TrySendError::Disconnected(stream) => {
                    stream
                }
            };
            // The controller is gone or its handoff slot is already occupied. Retire the DSP
            // on a disposable thread instead of freeing its buffers on an audio thread.
            if let Err(error) = std::thread::Builder::new()
                .name("slktr-dsp-retire".into())
                .spawn(move || drop(stream))
            {
                drop(error.into_inner());
            }
        }
    }
}

impl RenderCore {
    /// Moves the mixer to `rate` while no stream owns it.
    fn retune(&mut self, shared: &Shared, rate: u32) {
        if self.dsp.sample_rate() != rate {
            self.dsp.set_sample_rate(rate);
            self.matrix.set_sample_rate(rate);
        }
        shared.publish_sample_rate(rate);
    }
}

fn recover_core(retire: &DspReturn) -> Option<Box<RenderCore>> {
    retire
        .recv_timeout(Duration::from_secs(1))
        .ok()
        .map(|stream| stream.core)
}

// ---------------------------------------------------------------------------------------------
// Click-free stream ramps

/// Frames in the linear start/stop ramp at `sample_rate`: 8 ms, clamped to at least one frame.
fn ramp_frames(sample_rate: u32) -> u32 {
    ((u64::from(sample_rate) * OUTPUT_RAMP_MS) / 1_000).max(1) as u32
}

/// Lock-free fade-out request and completion flag shared by one stream's audio callback and
/// the controller. The callback only reads `fade_out` and writes `done`; the control thread only
/// writes `fade_out` and reads `done`. No lock is ever taken on the audio thread.
struct RampControl {
    fade_out: AtomicBool,
    done: AtomicBool,
}

impl RampControl {
    fn new() -> Self {
        Self {
            fade_out: AtomicBool::new(false),
            done: AtomicBool::new(false),
        }
    }

    /// Asks the callback to fade to silence. Returns `true` while the stream has not yet
    /// confirmed silence, so the caller knows whether waiting can help.
    fn request_fade_out(&self) -> bool {
        self.fade_out.store(true, Ordering::Release);
        !self.done.load(Ordering::Acquire)
    }

    fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    fn mark_done(&self) {
        self.done.store(true, Ordering::Release);
    }
}

/// Audio-thread-only linear gain ramp owned by one stream callback. It allocates nothing, takes
/// no lock and never blocks. A new stream starts at 0.0 and reaches 1.0 over 8 ms (fade-in). A
/// fade-out request ramps from the current gain down to 0.0, sets the completion flag and holds
/// silence until the stream is torn down.
///
/// The mutable state sits in relaxed atomics only so the Rune callback can implement `Fn` like
/// its API requires. Only the stream's single audio thread ever reads or writes that state.
struct OutputRamp {
    gain: AtomicU32,
    step: AtomicU32,
    inv_frames: f32,
    frames: u32,
    remaining: AtomicU32,
    fading_out: AtomicBool,
    silent: AtomicBool,
}

impl OutputRamp {
    fn new(sample_rate: u32) -> Self {
        let frames = ramp_frames(sample_rate);
        let inv_frames = 1.0 / frames as f32;
        Self {
            gain: AtomicU32::new(0.0_f32.to_bits()),
            step: AtomicU32::new(inv_frames.to_bits()),
            inv_frames,
            frames,
            remaining: AtomicU32::new(frames),
            fading_out: AtomicBool::new(false),
            silent: AtomicBool::new(false),
        }
    }

    fn is_silent(&self) -> bool {
        self.silent.load(Ordering::Relaxed)
    }

    /// Applies the ramp gain to a rendered interleaved block and advances one frame per frame.
    /// On a fade-out request the ramp turns around from its current gain, so stopping during
    /// fade-in still glides to zero without a jump. Once silent, every later block is zeros and
    /// the completion flag is set for the control thread.
    fn apply(&self, output: &mut [f32], channels: usize, control: &RampControl) {
        if self.is_silent() {
            output.fill(0.0);
            return;
        }
        let mut gain = f32::from_bits(self.gain.load(Ordering::Relaxed));
        let mut step = f32::from_bits(self.step.load(Ordering::Relaxed));
        let mut remaining = self.remaining.load(Ordering::Relaxed);
        let mut fading_out = self.fading_out.load(Ordering::Relaxed);
        let mut silent = false;
        if !fading_out && control.fade_out.load(Ordering::Acquire) {
            fading_out = true;
            if gain > 0.0 {
                step = gain * self.inv_frames;
                remaining = self.frames;
            } else {
                gain = 0.0;
                silent = true;
                control.mark_done();
            }
        }
        let channels = channels.max(1);
        for frame in output.chunks_mut(channels) {
            if silent {
                frame.fill(0.0);
                continue;
            }
            for sample in frame {
                *sample *= gain;
            }
            if remaining == 0 {
                continue;
            }
            remaining -= 1;
            if fading_out {
                if remaining == 0 {
                    gain = 0.0;
                    silent = true;
                    control.mark_done();
                } else {
                    gain = (gain - step).max(0.0);
                }
            } else if remaining == 0 {
                gain = 1.0;
            } else {
                gain = (gain + step).min(1.0);
            }
        }
        self.gain.store(gain.to_bits(), Ordering::Relaxed);
        self.step.store(step.to_bits(), Ordering::Relaxed);
        self.remaining.store(remaining, Ordering::Relaxed);
        if fading_out {
            self.fading_out.store(true, Ordering::Relaxed);
        }
        if silent {
            self.silent.store(true, Ordering::Relaxed);
        }
    }
}

/// Triggers the fade-out on every control in `controls` and waits, bounded by `timeout`, for
/// each stream to confirm silence. The wait polls with short sleeps and returns at once when
/// every stream is already silent, so a dead or disconnected stream can never hang the caller.
fn wait_for_ramp_out(controls: &[Option<&RampControl>], timeout: Duration) {
    let mut pending = false;
    for control in controls.iter().flatten() {
        pending |= control.request_fade_out();
    }
    if !pending {
        return;
    }
    let deadline = Instant::now() + timeout;
    for control in controls.iter().flatten() {
        while !control.is_done() {
            let now = Instant::now();
            if now >= deadline {
                return;
            }
            std::thread::sleep((deadline - now).min(FADE_OUT_POLL));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Dropouts on hosts that never set CallbackInfo::xrun

/// Length of one comparison window, in nanoseconds of rendered audio.
const DROPOUT_WINDOW_NS: f64 = 500_000_000.0;
/// Smallest lasting shift that counts. Clock drift of 1000 ppm moves half of this in one window.
const DROPOUT_FLOOR_NS: f64 = 1_000_000.0;
/// Lost audio is always whole buffers, so a shift must also be close to one.
const DROPOUT_BLOCK_FRACTION: f64 = 0.75;
/// A silence this long is a computer waking up or a stalled driver: one dropout, then start over.
const STALL_NS: u64 = 1_000_000_000;

/// Finds lost buffers from callback times on ASIO, which never reports them. WASAPI needs
/// [`PlayedDropoutDetector`] instead, because its buffer size changes all the time.
///
/// `cpal`'s built-in ASIO host always passes `xrun = false` and ignores the driver's OVERLOAD
/// message. Its callback time is the driver's system clock, not a sample counter. The offset
/// between that clock and the audio rendered so far shows what happened: a late callback raises
/// it for a moment, until the driver catches up, while a lost buffer raises it for good. So this
/// compares the lowest offset of each window with the one before. Lateness, bursts and coarse
/// timer ticks leave the lowest offset alone, and drift is too slow to matter in one window.
///
/// Losses in the same window count as one dropout, reported up to two windows later. The first
/// window is skipped, because drivers fill their buffers unevenly at the start.
#[derive(Debug, Default)]
struct DropoutDetector {
    /// Buffer length and rate the current windows were measured with.
    format: (u32, u32),
    last_ns: Option<u64>,
    offset_ns: f64,
    window_ns: f64,
    lowest_ns: f64,
    /// Windows finished so far, up to 2: the first is skipped and the second is the reference.
    windows: u8,
}

impl DropoutDetector {
    fn start(&mut self, timestamp_ns: u64, format: (u32, u32)) {
        *self = Self {
            format,
            last_ns: Some(timestamp_ns),
            ..Self::default()
        };
    }

    /// Takes one callback's time and buffer. Returns true when a dropout is found.
    fn observe(&mut self, timestamp_ns: u64, block_frames: u32, sample_rate: u32) -> bool {
        let format = (block_frames, sample_rate);
        if block_frames == 0 || sample_rate == 0 {
            return false;
        }
        // A new format starts over, and so does a clock that was reset or wrapped.
        let Some(gap_ns) = self
            .last_ns
            .filter(|_| self.format == format)
            .and_then(|last| timestamp_ns.checked_sub(last))
        else {
            self.start(timestamp_ns, format);
            return false;
        };
        if gap_ns >= STALL_NS {
            self.start(timestamp_ns, format);
            return true;
        }
        self.last_ns = Some(timestamp_ns);
        let block_ns = f64::from(block_frames) * 1.0e9 / f64::from(sample_rate);
        self.offset_ns += gap_ns as f64 - block_ns;
        self.lowest_ns = self.lowest_ns.min(self.offset_ns);
        self.window_ns += block_ns;
        if self.window_ns < DROPOUT_WINDOW_NS {
            return false;
        }

        let lowest = self.lowest_ns;
        // Measure the next window from here, so the offset stays small for hours of playback.
        self.offset_ns -= lowest;
        self.lowest_ns = f64::INFINITY;
        self.window_ns = 0.0;
        if self.windows < 2 {
            self.windows += 1;
            return false;
        }
        // `lowest` is relative to the window before, whose own lowest offset became 0.
        lowest > DROPOUT_FLOOR_NS.max(block_ns * DROPOUT_BLOCK_FRACTION)
    }
}

/// Windows a [`PlayedDropoutDetector`] can look back: five seconds.
const PLAYED_HISTORY: usize = 10;
/// Smallest loss `cpal`'s WASAPI clock can prove. It is exact to 0.03 ms, and a clock drift of
/// 1000 ppm adds 0.5 ms per window.
const DEVICE_CLOCK_FLOOR_NS: f64 = 2_000_000.0;
/// Smallest loss Rune's queue length can prove. Windows takes audio from the queue 10 ms at a
/// time, so depending on when a callback looks, the played position is up to 10 ms off, and can
/// stay off for seconds. Only a larger shift is lost audio for certain.
const QUEUE_ESTIMATE_FLOOR_NS: f64 = 13_000_000.0;

/// Finds lost audio from a clock and the audio played so far, for Windows shared mode, where no
/// host reports it.
///
/// While audio plays, `time - played` stays level. When the queue runs dry, time goes on and
/// `played` stops, so the offset rises for good. A late callback that only shortens the queue
/// leaves it alone, which the offset to the audio *written* would not. Each window's lowest offset
/// is compared with the lowest of the windows before it.
///
/// The clock takes a few callbacks to show all of a loss, so after counting one the detector skips
/// a window and starts a new reference: losses within about a second count once. The first window
/// is skipped too, because the queue fills unevenly at the start.
#[derive(Debug)]
struct PlayedDropoutDetector {
    floor_ns: f64,
    /// How many earlier windows form the reference, up to [`PLAYED_HISTORY`]. A longer look back
    /// adds up small losses; a shorter one is safe from clock drift with a small floor.
    look_back: usize,
    last: Option<(u64, i128)>,
    offset_ns: f64,
    lowest_ns: f64,
    window_ns: f64,
    skip_window: bool,
    history: [f64; PLAYED_HISTORY],
}

impl PlayedDropoutDetector {
    fn new(floor_ns: f64, look_back: usize) -> Self {
        Self {
            floor_ns,
            look_back: look_back.clamp(1, PLAYED_HISTORY),
            last: None,
            offset_ns: 0.0,
            lowest_ns: f64::INFINITY,
            window_ns: 0.0,
            skip_window: true,
            history: [f64::INFINITY; PLAYED_HISTORY],
        }
    }

    /// For `cpal`, whose played position comes from the device clock.
    fn device_clock() -> Self {
        Self::new(DEVICE_CLOCK_FLOOR_NS, 1)
    }

    /// For Rune, whose played position is worked out from its queue length.
    fn queue_estimate() -> Self {
        Self::new(QUEUE_ESTIMATE_FLOOR_NS, PLAYED_HISTORY)
    }

    /// Forgets everything without counting, after a pause or a device change.
    fn restart(&mut self) {
        *self = Self::new(self.floor_ns, self.look_back);
    }

    /// Takes the time and the audio played so far, in nanoseconds. Returns true for a dropout.
    fn observe(&mut self, time_ns: u64, played_ns: i128) -> bool {
        let Some((last_time_ns, last_played_ns)) = self.last.replace((time_ns, played_ns)) else {
            return false;
        };
        // A clock that goes back was reset, and proves nothing.
        let gap_ns = time_ns.checked_sub(last_time_ns);
        if gap_ns.is_none_or(|gap| gap >= STALL_NS) {
            self.restart();
            self.last = Some((time_ns, played_ns));
            return gap_ns.is_some();
        }
        let gap_ns = gap_ns.unwrap_or(0) as f64;
        self.offset_ns += gap_ns - (played_ns - last_played_ns) as f64;
        self.lowest_ns = self.lowest_ns.min(self.offset_ns);
        self.window_ns += gap_ns;
        if self.window_ns < DROPOUT_WINDOW_NS {
            return false;
        }

        let lowest = std::mem::replace(&mut self.lowest_ns, f64::INFINITY);
        self.window_ns = 0.0;
        if std::mem::take(&mut self.skip_window) {
            return false;
        }
        let reference = self.history[..self.look_back]
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        if lowest - reference > self.floor_ns {
            self.history = [f64::INFINITY; PLAYED_HISTORY];
            self.skip_window = true;
            return true;
        }
        self.history.rotate_right(1);
        self.history[0] = lowest;
        false
    }
}

/// Finds dropouts for the Rune System Default stream from its render callback timing. Rune gives
/// a written frame index, its own latency estimate and a discontinuity flag instead of a device
/// clock, so the played position is `frame_index - latency_frames`.
///
/// A discontinuity (underrun, pause, flush or device handoff), a frame index that goes backwards
/// or a new sample rate starts over without counting. Losses of up to 10 ms cannot be told apart
/// from the way Windows empties the queue, so the count is a minimum: several short losses within
/// five seconds add up to one.
#[derive(Debug)]
struct RuneDropoutDetector {
    last_frame_index: Option<u64>,
    sample_rate: u32,
    played: PlayedDropoutDetector,
}

impl Default for RuneDropoutDetector {
    fn default() -> Self {
        Self {
            last_frame_index: None,
            sample_rate: 0,
            played: PlayedDropoutDetector::queue_estimate(),
        }
    }
}

impl RuneDropoutDetector {
    /// Takes one render callback's clock time in nanoseconds, Rune's frame counters and gap mark.
    /// Returns true when a dropout is found.
    fn observe(
        &mut self,
        time_ns: u64,
        frame_index: u64,
        latency_frames: u64,
        sample_rate: u32,
        discontinuity: bool,
    ) -> bool {
        if sample_rate == 0 {
            return false;
        }
        let backwards = self.last_frame_index.is_some_and(|last| frame_index < last);
        if discontinuity || backwards || sample_rate != self.sample_rate {
            // Pause, underrun retry, device handoff or a rate change: start over without counting.
            self.last_frame_index = Some(frame_index);
            self.sample_rate = sample_rate;
            self.played.restart();
            return false;
        }
        self.last_frame_index = Some(frame_index);
        let played_frames = i128::from(frame_index) - i128::from(latency_frames);
        let played_ns = played_frames * 1_000_000_000 / i128::from(sample_rate);
        self.played.observe(time_ns, played_ns)
    }
}

/// How a `cpal` stream finds dropouts that its host never puts in `CallbackInfo::xrun`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DropoutMode {
    /// Only `cpal`'s own `xrun` flag is used.
    #[default]
    XrunOnly,
    /// ASIOnew keeps the written-frame clock that needs the original ASIO detector.
    WrittenFrames,
    /// WASAPI reports no render-side xrun; compare the clock with audio actually played.
    PlayedAudio,
}

/// Counts dropouts for one stream. `cpal`'s own flag wins; a detector only fills in for a host
/// that never sets it, and retires if that host ever does, so no dropout counts twice.
struct CallbackXruns {
    health: Arc<StreamHealth>,
    generation: u64,
    /// Frames handed to callbacks before the current one, for the played-audio detector.
    frames_written: u64,
    detector: Option<GapDetector>,
}

enum GapDetector {
    Written(DropoutDetector),
    Played(PlayedDropoutDetector),
}

impl CallbackXruns {
    fn new(health: Arc<StreamHealth>, generation: u64, mode: DropoutMode) -> Self {
        let detector = match mode {
            DropoutMode::XrunOnly => None,
            DropoutMode::WrittenFrames => Some(GapDetector::Written(DropoutDetector::default())),
            DropoutMode::PlayedAudio => {
                Some(GapDetector::Played(PlayedDropoutDetector::device_clock()))
            }
        };
        Self {
            health,
            generation,
            frames_written: 0,
            detector,
        }
    }

    /// Runs in the audio callback: atomics and plain local state only.
    fn on_callback(&mut self, info: &cpal::CallbackInfo, frames: u32, sample_rate: u32) {
        let lost = if info.xrun() {
            self.detector = None;
            true
        } else {
            let timestamp = info.timestamp();
            match self.detector.as_mut() {
                Some(GapDetector::Written(detector)) => {
                    let nanos = timestamp.callback.as_nanos();
                    detector.observe(u64::try_from(nanos).unwrap_or(0), frames, sample_rate)
                }
                Some(GapDetector::Played(detector)) => {
                    played_callback(detector, timestamp, self.frames_written, sample_rate)
                }
                None => false,
            }
        };
        self.frames_written = self.frames_written.saturating_add(u64::from(frames));
        if lost {
            self.health.record(self.generation, StreamErrorKind::Xrun);
        }
    }
}

/// Gives the played-audio detector one `cpal` WASAPI callback. `frames_written` is the audio
/// handed to callbacks before this one; `device - callback` is the audio still queued when the
/// callback ran plus the stream's fixed latency. The fixed part is a constant offset and does not
/// matter, so played = written - (device - callback). `i128` keeps this exact over many hours.
fn played_callback(
    detector: &mut PlayedDropoutDetector,
    timestamp: cpal::StreamTimestamp,
    frames_written: u64,
    sample_rate: u32,
) -> bool {
    if sample_rate == 0 {
        return false;
    }
    let callback_ns = timestamp.callback.as_nanos();
    let device_ns = timestamp.device.as_nanos();
    let queued_ns = device_ns.saturating_sub(callback_ns);
    let written_ns = i128::from(frames_written) * 1_000_000_000 / i128::from(sample_rate);
    let played_ns = written_ns - i128::try_from(queued_ns).unwrap_or(i128::MAX);
    let time_ns = u64::try_from(callback_ns).unwrap_or(0);
    detector.observe(time_ns, played_ns)
}

/// Picks the detector for a `cpal` device ID, classified the same way as the rest of the app.
/// ASIOnew never sets `xrun` and keeps the written-frame detector. WASAPI exposes no render-side
/// xrun either, so on Windows it uses the played-audio detector. Legacy ASIO already fills
/// `CallbackInfo::xrun`, and every other host keeps using the flag directly.
fn dropout_mode_for_id(id: &str) -> DropoutMode {
    match AudioBackend::from_device_id(id) {
        AudioBackend::AsioNew => DropoutMode::WrittenFrames,
        AudioBackend::Wasapi if cfg!(windows) => DropoutMode::PlayedAudio,
        AudioBackend::Wasapi | AudioBackend::AsioLegacy => DropoutMode::XrunOnly,
    }
}

fn dropout_mode(endpoint: &cpal::Device) -> DropoutMode {
    endpoint.id().map_or(DropoutMode::XrunOnly, |id| {
        dropout_mode_for_id(&id.to_string())
    })
}

// ---------------------------------------------------------------------------------------------
// Opening streams

enum Backend {
    Rune(AudioOutput),
    Cpal(cpal::Stream),
}

/// Opens and starts an output stream. `mix` fills interleaved `f32` blocks; devices that need
/// another sample format get a conversion through a buffer allocated here. Every stream plays
/// through an [`OutputRamp`]: it fades in on start and fades out to silence when `ramp` asks.
fn start_stream(
    endpoint: &cpal::Device,
    config: cpal::StreamConfig,
    format: SampleFormat,
    generation: u64,
    health: Arc<StreamHealth>,
    ramp: Arc<RampControl>,
    mut mix: impl FnMut(&mut [f32]) + Send + 'static,
) -> Result<cpal::Stream, String> {
    let sample_rate = config.sample_rate;
    let mut xruns = CallbackXruns::new(health.clone(), generation, dropout_mode(endpoint));
    let on_error = move |error: cpal::Error| health.record(generation, classify(error.kind()));
    let mut on_callback = move |info: &cpal::CallbackInfo, frames: u32| {
        xruns.on_callback(info, frames, sample_rate);
    };
    let channels = usize::from(config.channels).max(1);
    let output_ramp = OutputRamp::new(config.sample_rate);
    let mut render = move |output: &mut [f32]| {
        if output_ramp.is_silent() {
            output.fill(0.0);
            return;
        }
        mix(output);
        output_ramp.apply(output, channels, &ramp);
    };
    let stream = match format {
        SampleFormat::F32 => endpoint.build_output_stream::<f32, _, _>(
            config,
            move |output: &mut [f32], info: &cpal::CallbackInfo| {
                let frames = u32::try_from(output.len() / channels).unwrap_or(u32::MAX);
                on_callback(info, frames);
                render(output);
            },
            on_error,
            None,
        ),
        SampleFormat::I32 => {
            converting_stream::<i32>(endpoint, config, on_callback, on_error, render)
        }
        SampleFormat::I24 => {
            converting_stream::<cpal::I24>(endpoint, config, on_callback, on_error, render)
        }
        SampleFormat::I16 => {
            converting_stream::<i16>(endpoint, config, on_callback, on_error, render)
        }
        SampleFormat::F64 => {
            converting_stream::<f64>(endpoint, config, on_callback, on_error, render)
        }
        other => return Err(format!("sample format {other} is not supported")),
    }
    .map_err(|error| error.to_string())?;
    stream.start().map_err(|error| error.to_string())?;
    Ok(stream)
}

fn converting_stream<T: SizedSample + FromSample<f32>>(
    endpoint: &cpal::Device,
    config: cpal::StreamConfig,
    mut on_callback: impl FnMut(&cpal::CallbackInfo, u32) + Send + 'static,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
    mut render: impl FnMut(&mut [f32]) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error> {
    let channels = usize::from(config.channels).max(1);
    let mut scratch = vec![0.0f32; BLOCK_FRAMES * channels];
    endpoint.build_output_stream::<T, _, _>(
        config,
        move |output: &mut [T], info: &cpal::CallbackInfo| {
            let frames = u32::try_from(output.len() / channels).unwrap_or(u32::MAX);
            on_callback(info, frames);
            for block in output.chunks_mut(scratch.len()) {
                let mixed = scratch.get_mut(..block.len()).unwrap_or_default();
                render(mixed);
                for (sample, mixed) in block.iter_mut().zip(mixed) {
                    *sample = T::from_sample(mixed.clamp(-1.0, 1.0));
                }
            }
        },
        on_error,
        None,
    )
}

/// An open System Default stream, or the silent sink that replaces it.
struct RuneOpened {
    output: AudioOutput,
    note: String,
    silent: bool,
    retire: Option<DspReturn>,
    idle: Option<Box<RenderCore>>,
}

fn rune_spec(sample_rate: u32) -> AudioOutputSpec {
    AudioOutputSpec::new(rune::SampleFormat::F32, sample_rate, 2)
}

/// State owned by one Rune render thread. Rune asks for a shared callback, so the mixer lease
/// and the dropout detector share the one `Mutex` that only the render thread ever `try_lock`s.
struct RuneRenderState {
    lease: RenderLease,
    detector: RuneDropoutDetector,
}

/// Builds the System Default render spec. Any dropout found on Windows is recorded in `health`
/// with `generation`; `monitor` is set once the sink is known to be a real device, so the silent
/// sink never detects dropouts.
fn rune_render_spec(
    shared: Arc<Shared>,
    core: Box<RenderCore>,
    control: Arc<RampControl>,
    health: Arc<StreamHealth>,
    generation: u64,
    monitor: Arc<AtomicBool>,
) -> (AudioOutputSpec, DspReturn) {
    let sample_rate = core.dsp.sample_rate();
    let (lease, retire) = RenderLease::new(StreamDsp { shared, core });
    // Rune asks for a shared callback. Only its one render thread ever locks this, so the lock
    // always succeeds and never waits. The dropout detector sits in that same locked state.
    let state = Mutex::new(RuneRenderState {
        lease,
        detector: RuneDropoutDetector::default(),
    });
    let output_ramp = OutputRamp::new(sample_rate);
    let start = Instant::now();
    let render = move |output: &mut [f32], info: rune::AudioRenderInfo| {
        let channels = usize::from(info.channels()).max(1);
        // Do not observe once the ramp is silent: `OutputRamp` becomes silent only after the
        // controller asked this stream to fade out and it reached zero on its way out, so the
        // stream is about to be dropped. Watching the dry queue after that would count a
        // deliberate stop as a dropout; the stream is never reused, so continuity does not break.
        if output_ramp.is_silent() {
            output.fill(0.0);
        } else {
            match state.try_lock() {
                Ok(mut state) => {
                    if cfg!(windows)
                        && monitor.load(ORDER)
                        && state.detector.observe(
                            u64::try_from(
                                Instant::now().saturating_duration_since(start).as_nanos(),
                            )
                            .unwrap_or(u64::MAX),
                            info.frame_index(),
                            info.latency_frames(),
                            info.sample_rate(),
                            info.discontinuity(),
                        )
                    {
                        health.record(generation, StreamErrorKind::Xrun);
                    }
                    state.lease.render(output, channels);
                }
                Err(_) => output.fill(0.0),
            }
            output_ramp.apply(output, channels, &control);
        }
        output.len() / channels
    };
    let spec = rune_spec(sample_rate)
        .target_latency(Duration::from_millis(12))
        .app_name("SLKTR")
        .stream_name("SLKTR dub engine")
        .on_render(render);
    (spec, retire)
}

/// Lets an `#[ignore]` hardware test use the real default output.
#[cfg(test)]
pub(crate) static REAL_TEST_OUTPUT: AtomicBool = AtomicBool::new(false);

/// Opens the system default output. Tests get a silent clock instead: many engines at once on the
/// real device play out loud, and their real-time threads can freeze the desktop.
fn open_default_sink(spec: AudioOutputSpec) -> Result<AudioOutput, rune::AudioOutputError> {
    #[cfg(test)]
    if !REAL_TEST_OUTPUT.load(ORDER) {
        return AudioOutput::open_silent(spec);
    }
    AudioOutput::open(spec)
}

/// The rate a routing asks for. `None`, and a rate the engine lacks, mean the default.
pub(crate) fn chosen_rate(routing: &AudioRoutingConfig) -> u32 {
    routing
        .sample_rate
        .filter(|rate| ENGINE_RATES.contains(rate))
        .unwrap_or(ENGINE_RATE)
}

fn rate_name(rate: u32) -> String {
    format!("{} kHz", f64::from(rate) / 1000.0)
}

/// The engine rates to try, starting with `rate`.
fn rates_from(rate: u32) -> [u32; 2] {
    let [low, high] = ENGINE_RATES;
    if rate == low {
        [low, high]
    } else {
        [high, low]
    }
}

/// Opens System Default at `rate`, or at the other engine rate when the device refuses that one.
/// Without a device the mixer runs on a silent clock, so the app still works. Every attempt uses
/// the caller's `health`, so the stream that finally plays reports to the counter that is read.
fn open_rune_default(
    shared: Arc<Shared>,
    mut core: Box<RenderCore>,
    ramp: Arc<RampControl>,
    rate: u32,
    health: Arc<StreamHealth>,
    generation: u64,
) -> RuneOpened {
    let rates = rates_from(rate);
    let mut problem = String::new();
    for rate in rates {
        core.retune(&shared, rate);
        let monitor = Arc::new(AtomicBool::new(false));
        let (spec, retire) = rune_render_spec(
            shared.clone(),
            core,
            Arc::clone(&ramp),
            health.clone(),
            generation,
            monitor.clone(),
        );
        match open_default_sink(spec) {
            Ok(output) => {
                // Only a real device can drop out; the silent sink has no device to watch.
                monitor.store(output.backend() != rune::AudioBackend::Silent, ORDER);
                output.play();
                return RuneOpened {
                    output,
                    note: "Audio engine running".to_owned(),
                    silent: false,
                    retire: Some(retire),
                    idle: None,
                };
            }
            Err(error) if problem.is_empty() => problem = error.to_string(),
            Err(_) => {}
        }
        let Some(recovered) = recover_core(&retire) else {
            return RuneOpened::dead(format!("Audio unavailable: {problem}"), None);
        };
        core = recovered;
    }
    core.retune(&shared, rates[0]);
    let (spec, retire) = rune_render_spec(
        shared,
        core,
        ramp,
        health,
        generation,
        Arc::new(AtomicBool::new(false)),
    );
    match AudioOutput::open_silent(spec) {
        Ok(output) => {
            output.play();
            RuneOpened {
                output,
                note: format!("Silent output: {problem}"),
                silent: true,
                retire: Some(retire),
                idle: None,
            }
        }
        Err(error) => {
            RuneOpened::dead(format!("Audio unavailable: {error}"), recover_core(&retire))
        }
    }
}

impl RuneOpened {
    /// Nothing plays; `idle` is the mixer, when it could be saved.
    fn dead(note: String, idle: Option<Box<RenderCore>>) -> Self {
        Self {
            output: AudioOutput::open_silent(
                rune_spec(ENGINE_RATE).on_render(|output, _| output.len() / 2),
            )
            .expect("the silent audio sink is always available"),
            note,
            silent: true,
            retire: None,
            idle,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Routing rules

/// A bus that may live on its own device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Cue,
    Booth,
}

impl Role {
    fn label(self) -> &'static str {
        match self {
            Self::Cue => "PHONES",
            Self::Booth => "BOOTH",
        }
    }

    fn unavailable(self, place: &str, reason: &str) -> String {
        format!(
            "{} OUT {place} unavailable ({reason}); using {}",
            self.label(),
            self.off()
        )
    }

    fn off(self) -> &'static str {
        match self {
            Self::Cue => "OFF / SPLIT",
            Self::Booth => "OFF",
        }
    }
}

/// Where one bus goes, given the open main device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Off,
    Main(ChannelPair),
    Separate,
}

impl Route {
    /// A bus without a device, or naming the main device, shares the main stream.
    fn of(assignment: Option<&OutputAssignment>, main: Option<&DeviceRef>) -> Self {
        let Some(assignment) = assignment else {
            return Self::Off;
        };
        let separate = assignment.device.as_ref().is_some_and(|device| {
            !main.is_some_and(|main| device.matches(main.id.as_deref(), &main.name))
        });
        if separate {
            Self::Separate
        } else {
            Self::Main(assignment.pair)
        }
    }

    fn on_main(self) -> Option<ChannelPair> {
        match self {
            Self::Main(pair) => Some(pair),
            _ => None,
        }
    }
}

fn cue_from_phones(phones: PhonesOutput) -> Option<OutputAssignment> {
    match phones {
        PhonesOutput::Off => None,
        PhonesOutput::MainCh34 => Some(OutputAssignment {
            device: None,
            pair: ChannelPair::CH_3_4,
        }),
        PhonesOutput::Device(name) => Some(OutputAssignment {
            device: Some(DeviceRef::from_name(name)),
            pair: ChannelPair::CH_1_2,
        }),
    }
}

/// Decides when to try the wanted device again: once each time it comes back, and once after a
/// healthy stream failed. A device that is present but refuses to open is not retried, because
/// each attempt interrupts the fallback stream.
#[derive(Default)]
struct RestoreGate {
    armed: bool,
}

impl RestoreGate {
    fn should_try(&mut self, present: bool) -> bool {
        if !present {
            self.armed = true;
            return false;
        }
        std::mem::take(&mut self.armed)
    }
}

// ---------------------------------------------------------------------------------------------
// Controller

struct MainStream {
    backend: Backend,
    generation: u64,
    health: Arc<StreamHealth>,
    /// Lock-free fade-out handshake with the running stream callback.
    ramp: Arc<RampControl>,
    /// The named device in use; `None` for System Default.
    selected: Option<DeviceRef>,
    /// The real device behind `selected`, when known.
    endpoint: Option<DeviceRef>,
    /// Nothing is audible: no device could be opened.
    silent: bool,
    opened: Instant,
}

struct SeparateStream {
    /// Held to keep the stream open.
    _backend: Backend,
    generation: u64,
    health: Arc<StreamHealth>,
    /// Lock-free fade-out handshake with the running stream callback.
    ramp: Arc<RampControl>,
    device: DeviceRef,
    pair: ChannelPair,
    opened: Instant,
}

/// What is playing now, for status displays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActiveOutputs {
    pub main: Option<DeviceRef>,
    pub plan: OutputPlan,
    pub cue: Option<(DeviceRef, ChannelPair)>,
    pub booth: Option<(DeviceRef, ChannelPair)>,
    /// Main device buffer in frames, when the driver reports it.
    pub buffer_frames: Option<u32>,
}

const SKIPPED: &str = "skipped after an unexpected exit";

pub(crate) struct OutputController {
    /// The user's choice. Fallback and recovery never change it.
    wanted: AudioRoutingConfig,
    hotplug: HotplugState,
    headless: bool,
    automatic_fallback: bool,
    /// The saved ASIO driver is left alone until the user applies the audio settings again.
    asio_bypassed: bool,
    /// The rate the mixer runs at now, set whenever a main stream opens.
    engine_rate: u32,
    last_generation: u64,

    main: Option<MainStream>,
    cue: Option<SeparateStream>,
    booth: Option<SeparateStream>,
    plan: OutputPlan,
    matrix: MatrixControl,
    /// The mixer while no main stream owns it.
    idle: Option<Box<RenderCore>>,
    /// Handoff receiver for the mixer owned by the most recent main stream.
    main_retire: Option<DspReturn>,

    note: String,
    phones_note: String,
    booth_note: String,

    main_gate: RestoreGate,
    cue_gate: RestoreGate,
    booth_gate: RestoreGate,

    // Totals from streams that are already closed.
    past_xruns: u64,
    past_realtime_denied: bool,
    past_device_changed: bool,
}

impl OutputController {
    /// Creates a closed controller with the given headless policy. The caller opens the initial
    /// device and phone route with [`Self::reopen`].
    pub(crate) fn new(_shared: Arc<Shared>, dsp: Dsp, headless: bool) -> Self {
        let mut controller = Self::closed(dsp);
        controller.headless = headless;
        controller
    }

    fn closed(mut dsp: Dsp) -> Self {
        // This route makes the mixer write a clean stereo master and a stereo cue, whatever the
        // devices are. Routing, CUE SPLIT and the separate-device rings belong to the matrix, so
        // the mixer's own cue ring stays unused.
        dsp.cue_route_handle().store(CUE_ROUTE_MAIN_CH34, ORDER);
        drop(dsp.take_cue_channels());
        let plan = OutputPlan::stereo_default();
        let (control, matrix) = output_matrix(plan, 1.0);
        Self {
            wanted: AudioRoutingConfig::default(),
            hotplug: HotplugState::Lost,
            headless: false,
            automatic_fallback: false,
            asio_bypassed: false,
            engine_rate: ENGINE_RATE,
            last_generation: 0,
            main: None,
            cue: None,
            booth: None,
            plan,
            matrix: control,
            idle: Some(Box::new(RenderCore {
                dsp,
                matrix,
                bus: vec![0.0; BLOCK_FRAMES * BUS_CHANNELS],
            })),
            main_retire: None,
            note: String::new(),
            phones_note: PHONES_OFF.to_owned(),
            booth_note: String::new(),
            main_gate: RestoreGate::default(),
            cue_gate: RestoreGate::default(),
            booth_gate: RestoreGate::default(),
            past_xruns: 0,
            past_realtime_denied: false,
            past_device_changed: false,
        }
    }

    fn issue_generation(&mut self) -> u64 {
        self.last_generation += 1;
        self.last_generation
    }

    // --- Routing requests ---

    /// Opens the routing from the older device-name and phones settings.
    ///
    /// Callers that change one setting repeat the active value of the other. Repeating is not a
    /// choice, so it leaves that part of `wanted` alone, even during a fallback.
    pub(crate) fn reopen(
        &mut self,
        shared: Arc<Shared>,
        device_name: Option<String>,
        phones: PhonesOutput,
    ) {
        let phones_chosen = phones != self.phones_output();
        if phones_chosen {
            self.wanted.cue = cue_from_phones(phones);
        }
        if !phones_chosen || device_name.as_deref() != self.selected() {
            let current = self.wanted.master.device.take();
            self.wanted.master.device = device_name.map(|name| {
                current
                    .filter(|device| device.name == name)
                    .unwrap_or_else(|| DeviceRef::from_name(name))
            });
        }
        self.automatic_fallback = false;
        self.open_wanted(&shared);
    }

    /// Opens the saved routing at launch: every device by its ID, with its rate, pair, buffer and
    /// booth. `bypass_asio` keeps a saved ASIO driver unloaded and starts on System Default.
    pub(crate) fn open_saved(
        &mut self,
        shared: Arc<Shared>,
        routing: AudioRoutingConfig,
        bypass_asio: bool,
    ) {
        self.wanted = if routing.validate().is_ok() {
            routing
        } else {
            AudioRoutingConfig::default()
        };
        self.asio_bypassed = bypass_asio;
        self.automatic_fallback = false;
        self.open_wanted(&shared);
    }

    /// Switches only the phone route. The main stream is untouched.
    pub(crate) fn set_phones(&mut self, phones: PhonesOutput) {
        self.wanted.cue = cue_from_phones(phones);
        self.refresh_role(Role::Cue);
        self.update_state();
    }

    /// Turns the phone route off because the user's choice cannot work on the main device.
    pub(crate) fn fall_back_phones(&mut self, note: String) {
        self.wanted.cue = None;
        self.close_separate(Role::Cue);
        self.phones_note = note;
        self.update_state();
    }

    /// Opens every wanted stream, falling back where a device is missing or refuses.
    fn open_wanted(&mut self, shared: &Arc<Shared>) {
        self.stop();
        self.matrix.set_booth_gain(self.wanted.booth_gain_linear());
        match self.wanted.master.device.clone() {
            None => self.open_system_default(shared),
            Some(device) => {
                let opened = if self.skips(&device) {
                    Err(SKIPPED.to_owned())
                } else if self.headless {
                    Err("named output unavailable in headless mode".to_owned())
                } else {
                    devices::find_output_device(&device)
                        .ok_or_else(|| "device not found".to_owned())
                        .and_then(|endpoint| self.open_cpal_main(shared, &endpoint, true))
                };
                if let Err(error) = opened {
                    self.open_rune_main(shared);
                    self.note = format!(
                        "OUT {} unavailable ({error}); using System Default",
                        device.name
                    );
                }
            }
        }
        self.refresh_role(Role::Cue);
        self.refresh_role(Role::Booth);
        self.update_state();
    }

    /// Whether `device` is an ASIO driver that must not load by itself.
    fn skips(&self, device: &DeviceRef) -> bool {
        self.asio_bypassed && devices::backend_of(device).is_asio()
    }

    /// The rate the user chose. An old or damaged setting means the default.
    pub(crate) fn wanted_rate(&self) -> u32 {
        chosen_rate(&self.wanted)
    }

    /// System Default: `cpal` when extra channels or a buffer size are wanted, otherwise Rune.
    fn open_system_default(&mut self, shared: &Arc<Shared>) {
        let mut problem = None;
        if !self.headless
            && let Some(endpoint) = devices::default_output_device()
        {
            let device = devices::device_ref(&endpoint);
            let rate = self.main_rates(&endpoint)[0];
            let plan = self.plan_for(device.as_ref(), max_main_channels(&endpoint, rate));
            if plan.required_channels() > 2 || self.wanted.buffer_frames.is_some() {
                match self.open_cpal_main(shared, &endpoint, false) {
                    Ok(()) => return,
                    Err(error) => problem = Some(error),
                }
            }
        }
        self.open_rune_main(shared);
        if let Some(error) = problem {
            self.note = format!("{} (requested layout failed: {error})", self.note);
        }
    }

    fn assignment(&self, role: Role) -> Option<&OutputAssignment> {
        match role {
            Role::Cue => self.wanted.cue.as_ref(),
            Role::Booth => self.wanted.booth.as_ref(),
        }
    }

    /// The wanted routing on a main device with `channels` outputs. Pairs that do not fit are
    /// dropped. Separate devices count as routed from the start, so CUE SPLIT stays off the
    /// master while they open.
    fn plan_for(&self, endpoint: Option<&DeviceRef>, channels: u16) -> OutputPlan {
        let cue = Route::of(self.wanted.cue.as_ref(), endpoint);
        let booth = Route::of(self.wanted.booth.as_ref(), endpoint);
        OutputPlan::build(
            channels,
            self.wanted.master.pair,
            cue.on_main(),
            booth.on_main(),
            cue == Route::Separate,
            booth == Route::Separate,
            true,
        )
    }

    /// Queues `plan` for the audio thread, or applies it now when nothing is playing.
    fn set_plan(&mut self, plan: OutputPlan) -> Result<(), String> {
        self.plan = plan;
        let sent = self.matrix.set_plan(plan);
        self.settle_matrix();
        sent.map_err(|_| STALLED.to_owned())
    }

    fn set_ring(&mut self, role: Role, ring: Option<rtrb::Producer<f32>>) -> Result<(), String> {
        let sent = match role {
            Role::Cue => self.matrix.set_cue_ring(ring),
            Role::Booth => self.matrix.set_booth_ring(ring),
        };
        self.settle_matrix();
        sent.map_err(|_| STALLED.to_owned())
    }

    fn settle_matrix(&mut self) {
        if let Some(core) = &mut self.idle {
            core.matrix.apply_commands();
        }
        self.matrix.collect_retired();
    }

    /// The current plan with one separate-device flag changed.
    fn set_ring_flag(&mut self, role: Role, on: bool) -> Result<(), String> {
        let plan = self.plan;
        let (cue_ring, booth_ring) = match role {
            Role::Cue => (on, plan.booth_ring),
            Role::Booth => (plan.cue_ring, on),
        };
        self.set_plan(OutputPlan::build(
            plan.channels,
            plan.master,
            plan.cue,
            plan.booth,
            cue_ring,
            booth_ring,
            true,
        ))
    }

    // --- Main stream ---

    /// The engine rates to try on `endpoint`: the chosen one first, unless only the other is
    /// supported.
    fn main_rates(&self, endpoint: &cpal::Device) -> [u32; 2] {
        let [chosen, other] = rates_from(self.wanted_rate());
        if max_main_channels(endpoint, chosen) == 0 && max_main_channels(endpoint, other) > 0 {
            [other, chosen]
        } else {
            [chosen, other]
        }
    }

    /// Opens the main device at the chosen rate, or at the other one when it refuses that.
    fn open_cpal_main(
        &mut self,
        shared: &Arc<Shared>,
        endpoint: &cpal::Device,
        named: bool,
    ) -> Result<(), String> {
        let [first, second] = self.main_rates(endpoint);
        let Err(error) = self.open_cpal_main_at(shared, endpoint, named, first) else {
            return Ok(());
        };
        // Some drivers list a rate and then refuse it, such as one that follows another program.
        eprintln!("slktr audio: output refused {}: {error}", rate_name(first));
        self.open_cpal_main_at(shared, endpoint, named, second)
            .map_err(|_| error)
    }

    fn open_cpal_main_at(
        &mut self,
        shared: &Arc<Shared>,
        endpoint: &cpal::Device,
        named: bool,
        rate: u32,
    ) -> Result<(), String> {
        let device = devices::device_ref(endpoint);
        let needed = self
            .plan_for(device.as_ref(), max_main_channels(endpoint, rate))
            .required_channels();
        let (mut config, format) =
            select_main_config(endpoint, rate, needed, self.wanted.buffer_frames)?;
        if let Some(core) = self.idle.as_mut() {
            core.retune(shared, rate);
        }
        self.engine_rate = rate;
        // The first block can render before this function returns, so the plan goes first.
        self.set_plan(self.plan_for(device.as_ref(), config.channels))?;

        let generation = self.issue_generation();
        let health = Arc::new(StreamHealth::default());
        let ramp = Arc::new(RampControl::new());
        let channels = usize::from(config.channels);
        let stream = loop {
            let core = self
                .idle
                .take()
                .ok_or_else(|| "previous output stream is still retiring".to_owned())?;
            let (mut lease, retire) = RenderLease::new(StreamDsp {
                shared: shared.clone(),
                core,
            });
            let started = start_stream(
                endpoint,
                config,
                format,
                generation,
                health.clone(),
                Arc::clone(&ramp),
                move |output| lease.render(output, channels),
            );
            match started {
                Ok(stream) => {
                    self.main_retire = Some(retire);
                    break stream;
                }
                Err(error) => {
                    self.idle = recover_core(&retire);
                    if config.buffer_size == cpal::BufferSize::Default {
                        return Err(error);
                    }
                    // Better the driver's own buffer size than no sound.
                    config.buffer_size = cpal::BufferSize::Default;
                }
            }
        };
        let name = match &device {
            Some(device) if named => device.name.as_str(),
            _ => "System Default",
        };
        self.note = match self.plan.cue {
            Some(pair) => format!("OUT {name} (Main Ch {pair})"),
            None => format!("OUT {name}"),
        };
        if rate != self.wanted_rate() {
            self.note = format!(
                "{} at {}, because it did not accept {}",
                self.note,
                rate_name(rate),
                rate_name(self.wanted_rate())
            );
        }
        self.main = Some(MainStream {
            backend: Backend::Cpal(stream),
            generation,
            health,
            ramp,
            selected: device.clone().filter(|_| named),
            endpoint: device,
            silent: false,
            opened: Instant::now(),
        });
        Ok(())
    }

    /// Opens System Default in stereo. Never fails: without a device it runs silently.
    fn open_rune_main(&mut self, shared: &Arc<Shared>) {
        let generation = self.issue_generation();
        let endpoint =
            devices::default_output_device().and_then(|device| devices::device_ref(&device));
        let _ = self.set_plan(self.plan_for(endpoint.as_ref(), 2));
        let Some(core) = self.idle.take() else {
            self.note = "Audio unavailable: previous output stream is still retiring".to_owned();
            return;
        };
        let health = Arc::new(StreamHealth::default());
        let ramp = Arc::new(RampControl::new());
        let opened = open_rune_default(
            shared.clone(),
            core,
            Arc::clone(&ramp),
            self.wanted_rate(),
            health.clone(),
            generation,
        );
        self.engine_rate = shared.sample_rate();
        self.main_retire = opened.retire;
        self.idle = opened.idle;
        self.note = opened.note;
        self.main = Some(MainStream {
            backend: Backend::Rune(opened.output),
            generation,
            health,
            ramp,
            selected: None,
            endpoint,
            silent: opened.silent,
            opened: Instant::now(),
        });
    }

    fn close_main(&mut self) {
        if let Some(main) = self.main.take() {
            self.absorb(&main.health);
            if let Backend::Rune(output) = &main.backend {
                output.finish();
            }
        }
        // Reclaim the mixer only after the old callback closure has been dropped and handed it
        // back, so old and new streams never render together and the next stream continues with
        // the same mixer state.
        if self.idle.is_none()
            && let Some(retire) = self.main_retire.take()
        {
            match retire.recv_timeout(Duration::from_secs(2)) {
                Ok(stream) => self.idle = Some(stream.core),
                Err(mpsc::RecvTimeoutError::Timeout) => self.main_retire = Some(retire),
                Err(mpsc::RecvTimeoutError::Disconnected) => {}
            }
        }
        self.settle_matrix();
    }

    /// Closes every stream. `wanted` is kept.
    pub(crate) fn stop(&mut self) {
        self.close_main();
        self.close_separate(Role::Cue);
        self.close_separate(Role::Booth);
        self.hotplug = HotplugState::Lost;
    }

    /// Renders on the calling thread, after [`Self::stop`] has taken the mixer back.
    #[cfg(test)]
    pub(crate) fn render_stopped(&mut self, shared: &Shared, output: &mut [f32]) {
        let core = self.idle.as_mut().expect("the mixer is still in use");
        core.render(shared, output, 2);
    }

    // --- Cue and booth ---

    fn separate(&mut self, role: Role) -> &mut Option<SeparateStream> {
        match role {
            Role::Cue => &mut self.cue,
            Role::Booth => &mut self.booth,
        }
    }

    fn set_role_note(&mut self, role: Role, note: String) {
        match role {
            Role::Cue => self.phones_note = note,
            Role::Booth => self.booth_note = note,
        }
    }

    /// Brings one bus in line with `wanted`, without touching the main stream.
    fn refresh_role(&mut self, role: Role) {
        let assignment = self.assignment(role).cloned().unwrap_or_default();
        let endpoint = self.main.as_ref().and_then(|main| main.endpoint.as_ref());
        let route = Route::of(self.assignment(role), endpoint);
        let planned = match role {
            Role::Cue => self.plan.cue,
            Role::Booth => self.plan.booth,
        };
        let note = match (route, assignment.device) {
            (Route::Separate, Some(device)) => {
                match self.open_separate(role, &device, assignment.pair) {
                    Ok(note) => note,
                    Err(error) => {
                        self.close_separate(role);
                        role.unavailable(&device.name, &error)
                    }
                }
            }
            (Route::Main(pair), device) => {
                self.close_separate(role);
                match device {
                    _ if planned == Some(pair) => {
                        format!("{} OUT MAIN CH {pair}", role.label())
                    }
                    Some(device) => role.unavailable(
                        &device.name,
                        "current main OUT; choose Main Ch 3/4 or another device",
                    ),
                    None => {
                        role.unavailable(&format!("MAIN CH {pair}"), "not available on main OUT")
                    }
                }
            }
            _ => {
                self.close_separate(role);
                match role {
                    Role::Cue => PHONES_OFF.to_owned(),
                    Role::Booth => String::new(),
                }
            }
        };
        self.set_role_note(role, note);
    }

    fn open_separate(
        &mut self,
        role: Role,
        device: &DeviceRef,
        pair: ChannelPair,
    ) -> Result<String, String> {
        // CUE or BOOTH can name the skipped driver too.
        if self.skips(device) {
            return Err(SKIPPED.to_owned());
        }
        if self.headless {
            return Err("unavailable in headless mode".into());
        }
        let endpoint =
            devices::find_output_device(device).ok_or_else(|| "device not found".to_owned())?;
        let device = devices::device_ref(&endpoint).unwrap_or_else(|| device.clone());
        let engine_rate = self.engine_rate;
        let (config, format) = select_separate_config(&endpoint, engine_rate, pair)?;
        let reopening = self.separate(role).as_ref();
        if reopening.is_some_and(|stream| stream.device == device) {
            // Some drivers cannot open one device twice.
            self.close_separate(role);
        }
        let generation = self.issue_generation();
        let health = Arc::new(StreamHealth::default());
        let ramp = Arc::new(RampControl::new());
        let (producer, consumer) = cue_ring();
        let mut receiver = CueReceiver::with_pair(consumer, engine_rate, config.sample_rate, pair);
        let channels = usize::from(config.channels);
        let stream = start_stream(
            &endpoint,
            config,
            format,
            generation,
            health.clone(),
            Arc::clone(&ramp),
            move |output| receiver.render(output, channels),
        )?;
        // When another device is replaced, its route stays dedicated until here, so cue never
        // reaches the master in between.
        self.set_ring(role, Some(producer))?;
        self.set_ring_flag(role, true)?;
        let place = if pair == ChannelPair::CH_1_2 {
            device.name.clone()
        } else {
            format!("{} CH {pair}", device.name)
        };
        let old = self.separate(role).replace(SeparateStream {
            _backend: Backend::Cpal(stream),
            generation,
            health,
            ramp,
            device,
            pair,
            opened: Instant::now(),
        });
        if let Some(old) = old {
            self.absorb(&old.health);
        }
        Ok(format!(
            "{} OUT {place} ({} Hz)",
            role.label(),
            config.sample_rate
        ))
    }

    fn close_separate(&mut self, role: Role) {
        // If the audio thread has stalled these cannot be queued. That is harmless: a ring
        // without a reader just fills up, and the next main stream gets a new plan.
        let _ = self.set_ring_flag(role, false);
        let _ = self.set_ring(role, None);
        if let Some(stream) = self.separate(role).take() {
            self.absorb(&stream.health);
        }
    }

    // --- Failure and recovery ---

    /// Keeps a closed stream's counters.
    fn absorb(&mut self, health: &StreamHealth) {
        self.past_xruns += u64::from(health.xruns.load(ORDER));
        self.past_realtime_denied |= health.realtime_denied.load(ORDER);
        self.past_device_changed |= health.device_changed.load(ORDER);
    }

    fn main_failure(&self) -> Option<OutputFailure> {
        let main = self.main.as_ref()?;
        if let Some(kind) = main.health.take_fault(main.generation) {
            return Some(OutputFailure::MainLost(fault_text(kind).to_owned()));
        }
        let Backend::Rune(output) = &main.backend else {
            return None;
        };
        match output.state() {
            AudioOutputState::DeviceLost(reason) => {
                Some(OutputFailure::MainLost(reason.to_string()))
            }
            AudioOutputState::Ended => Some(OutputFailure::MainEnded),
            _ => None,
        }
    }

    /// Returns the next fatal failure and closes the stream it belongs to. Recoverable errors
    /// never appear here.
    pub(crate) fn poll_failure(&mut self) -> Option<OutputFailure> {
        if let Some(failure) = self.main_failure() {
            let healthy = self
                .main
                .as_ref()
                .is_some_and(|main| main.opened.elapsed() >= STABLE_RUN);
            self.main_gate.armed = healthy;
            // A healthy run also ends an earlier automatic fallback.
            self.automatic_fallback &= !healthy;
            self.close_main();
            self.hotplug = HotplugState::Lost;
            return Some(failure);
        }
        [Role::Cue, Role::Booth]
            .into_iter()
            .find_map(|role| self.separate_failure(role))
    }

    fn separate_failure(&mut self, role: Role) -> Option<OutputFailure> {
        let stream = self.separate(role).as_ref()?;
        let kind = stream.health.take_fault(stream.generation)?;
        let armed = stream.opened.elapsed() >= STABLE_RUN;
        let note = format!(
            "{} OUT {} lost ({}); using {}",
            role.label(),
            stream.device.name,
            fault_text(kind),
            role.off()
        );
        self.close_separate(role);
        self.set_role_note(role, note.clone());
        self.update_state();
        Some(match role {
            Role::Cue => {
                self.cue_gate.armed = armed;
                OutputFailure::PhonesLost(note)
            }
            Role::Booth => {
                self.booth_gate.armed = armed;
                OutputFailure::BoothLost(note)
            }
        })
    }

    /// Restores sound after [`Self::poll_failure`]. `wanted` is not changed.
    pub(crate) fn recover(&mut self, shared: Arc<Shared>, failure: &OutputFailure) {
        if !failure.pauses_transport() {
            return; // Closing the lost cue or booth stream already repaired the routing.
        }
        if self.automatic_fallback {
            self.stop();
            self.note = "System Default stopped; select an output to retry".into();
            return;
        }
        self.automatic_fallback = true;
        let Some(device) = self.wanted.master.device.clone() else {
            self.open_wanted(&shared);
            return;
        };
        self.stop();
        self.open_rune_main(&shared);
        self.note = format!("OUT {} lost; using System Default", device.name);
        self.refresh_role(Role::Cue);
        self.refresh_role(Role::Booth);
        self.update_state();
    }

    fn main_satisfied(&self) -> bool {
        self.main_plays_on(self.wanted.master.device.as_ref())
    }

    /// Whether sound comes out of `wanted`; `None` is System Default.
    fn main_plays_on(&self, wanted: Option<&DeviceRef>) -> bool {
        let Some(main) = self.main.as_ref().filter(|main| !main.silent) else {
            return false;
        };
        match (wanted, &main.selected) {
            (None, None) => true,
            (Some(wanted), Some(active)) => wanted.matches(active.id.as_deref(), &active.name),
            _ => false,
        }
    }

    fn role_satisfied(&self, role: Role) -> bool {
        let endpoint = self.main.as_ref().and_then(|main| main.endpoint.as_ref());
        let (planned, separate) = match role {
            Role::Cue => (self.plan.cue, self.cue.is_some()),
            Role::Booth => (self.plan.booth, self.booth.is_some()),
        };
        match Route::of(self.assignment(role), endpoint) {
            Route::Off => true,
            Route::Main(pair) => planned == Some(pair),
            Route::Separate => separate,
        }
    }

    fn update_state(&mut self) {
        self.hotplug = if self.main.as_ref().is_none_or(|main| main.silent) {
            HotplugState::Lost
        } else if self.main_satisfied()
            && self.plan.master == self.wanted.master.pair
            && self.role_satisfied(Role::Cue)
            && self.role_satisfied(Role::Booth)
        {
            HotplugState::Ready
        } else {
            HotplugState::Fallback
        };
    }

    // --- Status ---

    /// The active named device; `None` for System Default. During a fallback this differs from
    /// [`Self::wanted`], which is the one to save.
    pub(crate) fn selected(&self) -> Option<&str> {
        let device = self.main.as_ref()?.selected.as_ref()?;
        Some(&device.name)
    }

    /// Whether the saved ASIO driver is left alone until the user applies an output.
    pub(crate) fn skips_asio(&self) -> bool {
        self.asio_bypassed
    }

    /// The user chose an output, so a skipped driver may load again.
    pub(crate) fn allow_asio(&mut self) {
        self.asio_bypassed = false;
    }

    /// Whether the main stream plays on an ASIO driver.
    pub(crate) fn plays_asio(&self) -> bool {
        self.main
            .as_ref()
            .and_then(|main| main.selected.as_ref())
            .is_some_and(|device| devices::backend_of(device).is_asio())
    }

    pub(crate) fn headless(&self) -> bool {
        self.headless
    }

    pub(crate) fn endpoint_name(&self) -> Option<&str> {
        let device = self.main.as_ref()?.endpoint.as_ref()?;
        Some(&device.name)
    }

    pub(crate) fn main_channels(&self) -> u16 {
        self.main.as_ref().map_or(0, |_| self.plan.channels)
    }

    /// The active phone route in the older settings form, which knows only channels 3/4.
    pub(crate) fn phones_output(&self) -> PhonesOutput {
        if let Some(stream) = &self.cue {
            PhonesOutput::Device(stream.device.name.clone())
        } else if self.main.is_some() && self.plan.cue.is_some() {
            PhonesOutput::MainCh34
        } else {
            PhonesOutput::Off
        }
    }

    pub(crate) fn phones_note(&self) -> String {
        self.phones_note.clone()
    }

    /// Main-only note, used by the startup diagnostics line.
    pub(crate) fn note(&self) -> String {
        self.note.clone()
    }

    /// Combined footer status: main endpoint, phone route and booth route.
    pub(crate) fn status(&self) -> String {
        [&self.note, &self.phones_note, &self.booth_note]
            .into_iter()
            .filter(|note| !note.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// Multi-channel API for `Engine`, the `audio.*` IPC methods and the hot-plug poll.
#[allow(
    dead_code,
    reason = "called once engine.rs and main.rs adopt AudioRoutingConfig"
)]
impl OutputController {
    /// Starts the fade-out ramp on every active stream and waits, bounded, for their audio
    /// threads to reach silence. Called before an APPLY rebuild drops output devices, so the cut
    /// never clicks. A stalled or disconnected stream costs at most [`FADE_OUT_WAIT`].
    fn fade_out_outputs(&mut self) {
        let main = self.main.as_ref().map(|main| main.ramp.as_ref());
        let cue = self.cue.as_ref().map(|stream| stream.ramp.as_ref());
        let booth = self.booth.as_ref().map(|stream| stream.ramp.as_ref());
        wait_for_ramp_out(&[main, cue, booth], FADE_OUT_WAIT);
    }

    /// The same bounded fade-out for one separate bus before APPLY changes its route.
    fn fade_out_separate(&mut self, role: Role) {
        let control = self
            .separate(role)
            .as_ref()
            .map(|stream| stream.ramp.as_ref());
        wait_for_ramp_out(&[control], FADE_OUT_WAIT);
    }

    /// Applies a complete routing. Invalid settings are refused before any stream is touched.
    /// Missing devices are not an error: they fall back, and [`Self::hotplug`] says so.
    ///
    /// The main stream restarts only when its device, buffer or channel layout changes.
    pub(crate) fn apply_routing(
        &mut self,
        shared: Arc<Shared>,
        config: AudioRoutingConfig,
    ) -> Result<(), String> {
        config.validate()?;
        if let Some(rate) = config
            .sample_rate
            .filter(|rate| !ENGINE_RATES.contains(rate))
        {
            return Err(format!(
                "sample rate {rate} Hz is not supported; the engine runs at 44100 or 48000 Hz"
            ));
        }
        // APPLY is the user's go-ahead to load a driver that failed at launch.
        self.allow_asio();
        let restarts_main = self.restarts_main(&config);
        let old = std::mem::replace(&mut self.wanted, config);
        self.matrix.set_booth_gain(self.wanted.booth_gain_linear());
        if restarts_main {
            // APPLY replaces the main device or layout, and with it every stream. Fade all live
            // streams to silence first; the audio threads run the ramp lock-free and the wait is
            // bounded so a stalled or dead device cannot hang the UI.
            self.fade_out_outputs();
            self.automatic_fallback = false;
            self.open_wanted(&shared);
            return Ok(());
        }
        if old.cue != self.wanted.cue || !self.role_satisfied(Role::Cue) {
            self.fade_out_separate(Role::Cue);
            self.refresh_role(Role::Cue);
        }
        if old.booth != self.wanted.booth || !self.role_satisfied(Role::Booth) {
            self.fade_out_separate(Role::Booth);
            self.refresh_role(Role::Booth);
        }
        self.update_state();
        Ok(())
    }

    /// Whether [`Self::apply_routing`] would reopen the main stream for `config`.
    fn restarts_main(&self, config: &AudioRoutingConfig) -> bool {
        let endpoint = self.main.as_ref().and_then(|main| main.endpoint.as_ref());
        let on_main = |config: &AudioRoutingConfig| {
            [&config.cue, &config.booth].map(|bus| Route::of(bus.as_ref(), endpoint).on_main())
        };
        !self.main_plays_on(config.master.device.as_ref())
            || config.master != self.wanted.master
            || config.buffer_frames != self.wanted.buffer_frames
            || chosen_rate(config) != self.wanted_rate()
            || on_main(config) != on_main(&self.wanted)
    }

    /// Whether applying `config` cuts sound on any output, even for a moment.
    pub(crate) fn interrupts_output(&self, config: &AudioRoutingConfig) -> bool {
        self.restarts_main(config)
            || config.cue != self.wanted.cue
            || config.booth != self.wanted.booth
    }

    /// Changes the booth trim while playing, without a click.
    pub(crate) fn set_booth_gain_db(&mut self, db: f32) {
        self.wanted.set_booth_gain_db(db);
        self.matrix.set_booth_gain(self.wanted.booth_gain_linear());
    }

    /// Returns to the wanted devices when they are connected again. Call it every second or two
    /// while [`Self::hotplug`] is not `Ready`, off the UI thread, with a fresh device list made
    /// before taking the controller lock. Returns `true` when streams were changed.
    pub(crate) fn restore(&mut self, shared: Arc<Shared>, devices: &[DeviceCapabilities]) -> bool {
        if self.hotplug == HotplugState::Ready {
            return false;
        }
        let present = |wanted: &DeviceRef| {
            devices.iter().any(|device| {
                device.output_channels > 0 && wanted.matches(Some(&device.id), &device.name)
            })
        };
        if !self.main_satisfied() {
            let present = match &self.wanted.master.device {
                Some(device) => present(device) && !self.skips(device),
                None => devices.iter().any(|device| device.default_output),
            };
            if self.main_gate.should_try(present) {
                self.hotplug = HotplugState::Recovering;
                self.automatic_fallback = false;
                self.open_wanted(&shared);
                return true;
            }
        }
        let mut changed = false;
        for role in [Role::Cue, Role::Booth] {
            // A pair missing on the main device cannot come back by itself.
            let Some(device) = self
                .assignment(role)
                .and_then(|assignment| assignment.device.as_ref())
            else {
                continue;
            };
            if self.role_satisfied(role) {
                continue;
            }
            let present = present(device);
            let gate = match role {
                Role::Cue => &mut self.cue_gate,
                Role::Booth => &mut self.booth_gate,
            };
            if gate.should_try(present) {
                self.refresh_role(role);
                changed = true;
            }
        }
        if changed {
            self.update_state();
        }
        changed
    }

    /// The routing the user chose. This is the one to save.
    pub(crate) fn wanted(&self) -> &AudioRoutingConfig {
        &self.wanted
    }

    pub(crate) fn hotplug(&self) -> HotplugState {
        self.hotplug
    }

    pub(crate) fn active(&self) -> ActiveOutputs {
        let place = |stream: &SeparateStream| (stream.device.clone(), stream.pair);
        ActiveOutputs {
            main: self.main.as_ref().and_then(|main| main.endpoint.clone()),
            plan: self.plan,
            cue: self.cue.as_ref().map(place),
            booth: self.booth.as_ref().map(place),
            buffer_frames: self.main.as_ref().and_then(|main| match &main.backend {
                Backend::Cpal(stream) => stream.buffer_size().ok(),
                Backend::Rune(_) => None,
            }),
        }
    }

    fn healths(&self) -> impl Iterator<Item = &StreamHealth> {
        let separate = [&self.cue, &self.booth].into_iter().flatten();
        self.main
            .iter()
            .map(|main| &*main.health)
            .chain(separate.map(|stream| &*stream.health))
    }

    /// Dropouts counted since the app started, on all outputs. This includes dropouts detected on
    /// hosts that never report them: ASIOnew, `cpal` WASAPI and Rune System Default on Windows.
    pub(crate) fn xrun_count(&self) -> u64 {
        let live: u64 = self
            .healths()
            .map(|health| u64::from(health.xruns.load(ORDER)))
            .sum();
        self.past_xruns + live
    }

    /// Whether the system refused real-time priority for an output. Sound still plays.
    pub(crate) fn realtime_denied(&self) -> bool {
        self.past_realtime_denied
            || self
                .healths()
                .any(|health| health.realtime_denied.load(ORDER))
    }

    /// Whether the system moved a stream since the last call. The device list needs a refresh.
    pub(crate) fn take_device_changed(&mut self) -> bool {
        let mut changed = std::mem::take(&mut self.past_device_changed);
        for health in self.healths() {
            changed |= health.device_changed.swap(false, ORDER);
        }
        changed
    }
}

impl Drop for OutputController {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controller() -> OutputController {
        use crate::audio::input::{InputBus, InputStats, input_ring};
        let buses =
            std::array::from_fn(|_| InputBus::new(input_ring().1, Arc::new(InputStats::default())));
        let mic_bus = InputBus::new(input_ring().1, Arc::new(InputStats::default()));
        OutputController::closed(Dsp::new(buses, mic_bus))
    }

    #[test]
    fn stream_owned_dsp_stress_never_silences_during_control_and_reconfiguration() {
        use crate::audio::input::{InputBus, InputStats, input_ring};
        use crate::audio::sampler::PAD_COUNT;
        use crate::audio::track::{ENGINE_RATE, Track};
        use crate::params::ParamId;
        use std::sync::atomic::AtomicBool;

        let shared = Arc::new(Shared::new(Arc::new(crate::params::ParamStore::new())));
        shared.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
        shared.params.set(ParamId::CROSSFADER, -1.0);
        shared.params.set_bool(ParamId::DECK_A_SOURCE, false);
        let frames = ENGINE_RATE as usize * 2;
        let mut pcm = Vec::with_capacity(frames * 2);
        for index in 0..frames {
            let sample =
                (std::f32::consts::TAU * 220.0 * index as f32 / ENGINE_RATE as f32).sin() * 0.6;
            pcm.push(sample);
            pcm.push(sample);
        }
        shared.set_track(Track::from_pcm("stress", ENGINE_RATE, 2, &pcm).unwrap());
        shared.set_playing(true);
        let buses =
            std::array::from_fn(|_| InputBus::new(input_ring().1, Arc::new(InputStats::default())));
        let mic_bus = InputBus::new(input_ring().1, Arc::new(InputStats::default()));
        let mut output = OutputController::closed(Dsp::new(buses, mic_bus));
        let core = output.idle.take().unwrap();

        let stop = Arc::new(AtomicBool::new(false));
        let control_stop = stop.clone();
        let control_shared = shared.clone();
        let pads: Vec<Track> = (0..PAD_COUNT)
            .map(|slot| {
                Track::from_pcm(&format!("pad-{slot}"), ENGINE_RATE, 2, &[0.2, -0.2]).unwrap()
            })
            .collect();
        let control = std::thread::spawn(move || {
            let mut iteration = 0usize;
            while !control_stop.load(Ordering::Relaxed) {
                control_shared.params.set(
                    ParamId::ECHO_RETURN,
                    if iteration.is_multiple_of(2) {
                        0.0
                    } else {
                        0.2
                    },
                );
                control_shared.params.set(
                    ParamId::REVERB_RETURN,
                    if iteration.is_multiple_of(3) {
                        0.1
                    } else {
                        0.0
                    },
                );
                let slot = iteration % PAD_COUNT;
                control_shared.params.set(ParamId::SAMPLE_GAIN[slot], 0.75);
                if iteration < PAD_COUNT {
                    control_shared.set_sample(slot, pads[slot].clone());
                }
                iteration += 1;
                std::thread::yield_now();
            }
        });

        let (mut lease, retire_rx) = RenderLease::new(StreamDsp {
            shared: shared.clone(),
            core,
        });
        let stream = std::thread::spawn(move || {
            let mut output = vec![0.0f32; 128 * 2];
            let mut silent_blocks = 0usize;
            for block in 0..240 {
                output.fill(0.0);
                lease.render(&mut output, 2);
                assert!(output.iter().all(|sample| sample.is_finite()));
                if block >= 20 {
                    let energy: f32 = output.iter().map(|sample| sample * sample).sum();
                    if energy < 1.0e-4 {
                        silent_blocks += 1;
                    }
                }
            }
            drop(lease);
            silent_blocks
        });
        let silent = stream.join().unwrap();
        stop.store(true, Ordering::Relaxed);
        control.join().unwrap();
        assert_eq!(
            silent, 0,
            "stream-owned DSP produced silence during control contention"
        );
        let returned = retire_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("stream teardown must hand DSP ownership back without freeing on the worker");

        let (mut lease, retire_rx) = RenderLease::new(returned);
        let mut output = vec![0.0f32; 128 * 2];
        let mut silent = 0usize;
        for block in 0..80 {
            output.fill(0.0);
            lease.render(&mut output, 2);
            assert!(output.iter().all(|sample| sample.is_finite()));
            if block >= 4 {
                let energy: f32 = output.iter().map(|sample| sample * sample).sum();
                if energy < 1.0e-4 {
                    silent += 1;
                }
            }
        }
        drop(lease);
        assert_eq!(silent, 0, "reconfigured stream lost the existing DSP state");
        assert!(retire_rx.recv_timeout(Duration::from_secs(2)).is_ok());
    }

    fn shared() -> Arc<Shared> {
        Arc::new(Shared::new(Arc::new(crate::params::ParamStore::new())))
    }

    #[test]
    fn faults_keep_or_fall_back_without_losing_the_wanted_device() {
        // Recoverable errors keep the stream and stale faults are ignored.
        {
            let mut output = controller();
            let health = Arc::new(StreamHealth::default());
            output.wanted.cue = cue_from_phones(PhonesOutput::Device("phones".into()));
            output.cue = Some(SeparateStream {
                _backend: Backend::Rune(
                    AudioOutput::open_silent(
                        rune_spec(ENGINE_RATE).on_render(|out, _| out.len() / 2),
                    )
                    .unwrap(),
                ),
                generation: 7,
                health: health.clone(),
                ramp: Arc::new(RampControl::new()),
                device: DeviceRef::from_name("phones"),
                pair: ChannelPair::CH_1_2,
                opened: Instant::now(),
            });
            let (producer, consumer) = cue_ring();
            output.set_ring(Role::Cue, Some(producer)).unwrap();
            output.set_ring_flag(Role::Cue, true).unwrap();

            health.record(7, StreamErrorKind::Xrun);
            health.record(7, StreamErrorKind::Xrun);
            for kind in [
                cpal::ErrorKind::RealtimeDenied,
                cpal::ErrorKind::DeviceChanged,
            ] {
                health.record(7, classify(kind));
            }
            assert!(output.poll_failure().is_none());
            assert_eq!(output.xrun_count(), 2);
            assert!(output.realtime_denied());
            assert!(output.take_device_changed() && !output.take_device_changed());

            // A fault from an older stream must not close this one.
            health.record(6, StreamErrorKind::DeviceNotAvailable);
            assert!(output.poll_failure().is_none());
            assert!(output.plan.cue_ring && !consumer.is_abandoned());

            let wanted = output.wanted.clone();
            health.record(7, classify(cpal::ErrorKind::StreamInvalidated));
            health.record(7, classify(cpal::ErrorKind::BackendError));
            let failure = output.poll_failure().unwrap();
            assert!(!failure.pauses_transport());
            output.recover(shared(), &failure);
            assert!(output.cue.is_none() && !output.plan.cue_ring);
            assert!(consumer.is_abandoned(), "a dead route must free its ring");
            assert_eq!(output.wanted, wanted, "a lost device is not a user choice");
            assert_eq!(output.xrun_count(), 2, "closing a stream keeps its count");
            assert!(output.poll_failure().is_none());
        }

        // Fallback keeps the wanted device and retries once per return.
        {
            let shared = shared();
            let mut output = controller();
            // Headless mode refuses named devices, which stands in for a missing interface.
            output.headless = true;
            output.reopen(shared.clone(), Some("Interface".into()), PhonesOutput::Off);
            assert_eq!(output.selected(), None);
            assert_ne!(output.hotplug(), HotplugState::Ready);

            // The phones menu repeats the active device (System Default). That is not a choice.
            output.reopen(shared.clone(), None, PhonesOutput::MainCh34);
            let wanted = output.wanted().clone();
            assert_eq!(
                wanted.master.device,
                Some(DeviceRef::from_name("Interface"))
            );
            assert_eq!(wanted.cue, cue_from_phones(PhonesOutput::MainCh34));

            let present = [DeviceCapabilities {
                id: "id".into(),
                name: "Interface".into(),
                host: "test".into(),
                input_channels: 0,
                output_channels: 4,
                default_input: false,
                default_output: false,
                sample_rates: vec![ENGINE_RATE],
                buffer_frames_min: None,
                buffer_frames_max: None,
            }];
            assert!(
                !output.restore(shared.clone(), &present),
                "it just refused to open"
            );
            assert!(!output.restore(shared.clone(), &[]));
            assert!(output.restore(shared.clone(), &present), "it came back");
            assert!(
                !output.restore(shared.clone(), &present),
                "retrying would loop"
            );
            assert_eq!(*output.wanted(), wanted);

            // Refused settings change nothing.
            let mut unsupported = wanted.clone();
            unsupported.sample_rate = Some(96_000);
            assert!(output.apply_routing(shared, unsupported).is_err());
            assert_eq!(*output.wanted(), wanted);
        }

        // Ended fallback stays stopped until manual retry.
        {
            let mut output = controller();
            output.automatic_fallback = true;
            let shared = shared();
            let failure = OutputFailure::MainEnded;
            assert!(failure.pauses_transport());
            output.recover(shared, &failure);
            assert!(output.main.is_none());
            assert!(output.poll_failure().is_none());
            assert!(output.status().contains("select an output to retry"));
        }
    }

    #[test]
    fn saved_routing_is_restored_and_skipped_drivers_stay_closed() {
        // Launching used to restore only device names, so pairs, buffer, booth and ASIO were lost.
        {
            let saved = AudioRoutingConfig {
                master: OutputAssignment {
                    device: Some(DeviceRef::with_id("asionew:gone", "Studio ASIO")),
                    pair: ChannelPair::CH_3_4,
                },
                cue: Some(OutputAssignment {
                    device: None,
                    pair: ChannelPair::CH_1_2,
                }),
                buffer_frames: Some(256),
                ..Default::default()
            };
            let mut output = controller();
            output.headless = true;
            output.open_saved(shared(), saved.clone(), false);
            assert_eq!(output.wanted(), &saved, "a missing device keeps the choice");
            assert_eq!(output.selected(), None);
            assert_ne!(output.hotplug(), HotplugState::Ready);

            let mut clash = saved;
            clash.cue = Some(clash.master.clone());
            output.open_saved(shared(), clash, false);
            assert_eq!(output.wanted(), &AudioRoutingConfig::default());
        }

        // A skipped asio driver stays closed until the routing is applied.
        {
            let driver = DeviceRef::with_id("asionew:gone", "Studio ASIO");
            let assigned = |pair| OutputAssignment {
                device: Some(driver.clone()),
                pair,
            };
            let saved = AudioRoutingConfig {
                master: assigned(ChannelPair::CH_1_2),
                cue: Some(assigned(ChannelPair::CH_3_4)),
                ..Default::default()
            };
            let present = [DeviceCapabilities {
                id: "asionew:gone".into(),
                name: "Studio ASIO".into(),
                host: "ASIOnew".into(),
                input_channels: 0,
                output_channels: 4,
                default_input: false,
                default_output: false,
                sample_rates: vec![ENGINE_RATE],
                buffer_frames_min: None,
                buffer_frames_max: None,
            }];
            let shared = shared();
            let mut output = controller();
            output.headless = true;
            output.open_saved(shared.clone(), saved.clone(), true);
            let closed = |output: &OutputController| {
                assert!(output.skips_asio());
                assert!(output.note.contains(SKIPPED), "{}", output.note);
                assert!(
                    output.phones_note.contains(SKIPPED),
                    "{}",
                    output.phones_note
                );
                assert_eq!(output.wanted(), &saved, "the choice is kept");
            };
            closed(&output);
            // Neither a rescan, a returning device nor the booth level is a retry.
            output.restore(shared.clone(), &[]);
            output.restore(shared.clone(), &present);
            output.set_booth_gain_db(0.0);
            closed(&output);

            // APPLY with nothing changed tries it. Here it then meets the headless rule.
            output.apply_routing(shared, saved).unwrap();
            assert!(!output.skips_asio());
            assert!(!output.note.contains(SKIPPED), "{}", output.note);
        }

        // Phones devices exclude main and default endpoints.
        {
            let devices = output_devices();
            if let Some(main) = devices.iter().find(|device| !device.is_default()) {
                let phones = phones_output_devices(Some(&main.name));
                assert!(
                    phones.iter().all(|device| device.name != main.name),
                    "the main OUT endpoint must not also be offered as a second stereo stream"
                );
            }
            if let Some(default) = devices.iter().find(|device| device.is_default()) {
                let phones = phones_output_devices(None);
                assert!(
                    phones.iter().all(|device| device.name != default.name),
                    "System Default is already open as the main stereo endpoint"
                );
            }
        }
    }

    #[test]
    fn output_ramps_and_buffers_render_completely() {
        // Large and partial device buffers render completely.
        {
            let mut output = controller();
            let core = output.idle.as_mut().unwrap();
            // More than one mixer block, plus a broken last frame.
            let mut buffer = vec![9.0f32; (BLOCK_FRAMES * 2 + 100) * 6 + 5];
            core.render(&shared(), &mut buffer, 6);
            assert!(buffer.iter().all(|sample| *sample == 0.0));
        }

        // Output ramp fades in from zero to unity within ten ms.
        {
            for rate in [44_100u32, 48_000, 96_000] {
                let frames = ramp_frames(rate) as usize;
                let millis = frames as f64 / f64::from(rate) * 1_000.0;
                assert!(
                    (5.0..=10.0).contains(&millis),
                    "{rate} Hz: ramp lasts {millis:.2} ms, expected 5-10 ms"
                );

                let control = RampControl::new();
                let ramp = OutputRamp::new(rate);
                let channels = 2usize;
                let block_frames = 128usize;
                let mut gains = Vec::with_capacity(frames + block_frames * 2);
                while gains.len() < frames + block_frames {
                    let mut block = vec![1.0f32; block_frames * channels];
                    ramp.apply(&mut block, channels, &control);
                    gains.extend(block.chunks_exact(channels).map(|frame| frame[0]));
                }

                assert_eq!(gains[0], 0.0, "{rate} Hz: fade-in must start at 0.0");
                assert!(
                    gains
                        .iter()
                        .all(|gain| gain.is_finite() && (0.0..=1.0).contains(gain)),
                    "{rate} Hz: gain left 0..=1 or became non-finite"
                );
                for pair in gains.windows(2) {
                    assert!(
                        pair[1] >= pair[0],
                        "{rate} Hz: fade-in went backwards from {} to {}",
                        pair[0],
                        pair[1]
                    );
                }
                let reached = gains
                    .iter()
                    .position(|gain| *gain == 1.0)
                    .expect("fade-in never reached 1.0");
                let reached_ms = reached as f64 / f64::from(rate) * 1_000.0;
                assert!(
                    (5.0..=10.0).contains(&reached_ms),
                    "{rate} Hz: reached 1.0 after {reached_ms:.2} ms"
                );
                assert!(
                    gains[reached..].iter().all(|gain| *gain == 1.0),
                    "{rate} Hz: gain did not stay at 1.0 after the ramp"
                );
                let first_step = gains[1] - gains[0];
                assert!(
                    (first_step - 1.0 / frames as f32).abs() < 1.0e-6,
                    "{rate} Hz: fade-in is not linear: first step {first_step}"
                );
                assert!(!control.is_done(), "fade-in must not mark fade-out done");
            }
        }

        // Output ramp fades out smoothly sets done and holds silence.
        {
            let rate = 48_000;
            let frames = ramp_frames(rate) as usize;
            let channels = 6usize;
            let control = RampControl::new();
            let ramp = OutputRamp::new(rate);

            // Run out the fade-in, then check the next block passes through at full gain.
            let mut block = vec![1.0f32; 512 * channels];
            ramp.apply(&mut block, channels, &control);
            let mut block = vec![0.75f32; 128 * channels];
            ramp.apply(&mut block, channels, &control);
            assert!(block.iter().all(|sample| *sample == 0.75));
            assert!(!control.is_done());

            assert!(control.request_fade_out(), "the stream was not yet silent");
            let block_frames = 64usize;
            assert_eq!(frames % block_frames, 0);
            let mut levels = Vec::with_capacity(frames + block_frames * 2);
            for block_index in 0..(frames / block_frames + 2) {
                let mut block = vec![1.0f32; block_frames * channels];
                ramp.apply(&mut block, channels, &control);
                for frame in block.chunks_exact(channels) {
                    assert!(
                        frame.iter().all(|sample| *sample == frame[0]),
                        "fade-out must apply the same gain to every channel"
                    );
                    levels.push(frame[0]);
                }
                if block_index < frames / block_frames - 1 {
                    assert!(
                        !control.is_done(),
                        "fade-out reported done after {} frames",
                        (block_index + 1) * block_frames
                    );
                }
                if block_index == frames / block_frames - 1 {
                    assert!(
                        control.is_done(),
                        "fade-out did not report done after {frames} frames"
                    );
                }
            }

            assert_eq!(
                levels[0], 1.0,
                "fade-out must start from the current full gain"
            );
            for pair in levels[..frames].windows(2) {
                assert!(
                    pair[1] < pair[0],
                    "fade-out did not fall smoothly from {} to {}",
                    pair[0],
                    pair[1]
                );
            }
            assert!(
                (0.0..=1.0 / frames as f32).contains(&levels[frames - 1]),
                "last ramp frame was {}",
                levels[frames - 1]
            );
            assert!(
                levels[frames..].iter().all(|level| *level == 0.0),
                "the stream did not hold silence after the fade-out"
            );
            // Further callbacks stay silent.
            let mut block = vec![1.0f32; 128 * channels];
            ramp.apply(&mut block, channels, &control);
            assert!(block.iter().all(|sample| *sample == 0.0));
            assert!(ramp.is_silent() && control.is_done());

            // A fade-out requested during fade-in turns around from the current gain with no jump.
            let control = RampControl::new();
            let ramp = OutputRamp::new(rate);
            let mut block = vec![1.0f32; block_frames * 2];
            ramp.apply(&mut block, 2, &control);
            let last_before = block.as_chunks::<2>().0.last().unwrap()[0];
            assert!(last_before > 0.0 && last_before < 0.2);
            assert!(control.request_fade_out());
            let mut levels = Vec::new();
            for _ in 0..(frames / block_frames + 2) {
                let mut block = vec![1.0f32; block_frames * 2];
                ramp.apply(&mut block, 2, &control);
                levels.extend(block.as_chunks::<2>().0.iter().map(|frame| frame[0]));
            }
            let step = 1.0 / frames as f32;
            assert!(
                levels[0] >= last_before && levels[0] - last_before <= step + 1.0e-6,
                "fade-out jumped from {last_before} to {}",
                levels[0]
            );
            for pair in levels[..frames].windows(2) {
                assert!(pair[1] < pair[0], "mid fade-in turn-around went up");
            }
            assert!(control.is_done(), "mid fade-in turn-around never finished");
            assert!(levels[frames..].iter().all(|level| *level == 0.0));
        }

        // Fade out wait is bounded and returns at once when already silent.
        {
            // A stream whose callback never fires again must not hold the caller past the timeout.
            let stalled = RampControl::new();
            let started = Instant::now();
            wait_for_ramp_out(&[Some(&stalled)], Duration::from_millis(25));
            let elapsed = started.elapsed();
            assert!(stalled.fade_out.load(Ordering::Acquire));
            assert!(!stalled.is_done());
            assert!(
                elapsed >= Duration::from_millis(20),
                "wait returned before the timeout: {elapsed:?}"
            );
            assert!(
                elapsed < Duration::from_millis(500),
                "wait was not bounded: {elapsed:?}"
            );

            // Once the callback has finished the ramp, the same wait returns promptly.
            let control = RampControl::new();
            let ramp = OutputRamp::new(48_000);
            let mut block = vec![1.0f32; 512 * 2];
            ramp.apply(&mut block, 2, &control);
            assert!(control.request_fade_out());
            let mut block = vec![1.0f32; ramp_frames(48_000) as usize * 2];
            ramp.apply(&mut block, 2, &control);
            assert!(control.is_done());
            let started = Instant::now();
            wait_for_ramp_out(&[Some(&control)], Duration::from_millis(30));
            assert!(
                started.elapsed() < Duration::from_millis(10),
                "waited on a stream that was already silent"
            );
        }
    }

    /// Dropouts found over `seconds` of callbacks. `clock` turns the callback number and its ideal
    /// time into the driver's timestamp, both in nanoseconds.
    fn dropouts(rate: u32, frames: u32, seconds: f64, clock: impl Fn(u64, f64) -> f64) -> u32 {
        let block = f64::from(frames) * 1.0e9 / f64::from(rate);
        let mut detector = DropoutDetector::default();
        (0..(seconds * 1.0e9 / block) as u64)
            .filter(|&n| {
                let time = 7.0e9 + clock(n, n as f64 * block);
                detector.observe(time as u64, frames, rate)
            })
            .count() as u32
    }

    const DROPOUT_FORMATS: [(u32, u32); 6] = [
        (96_000, 32),
        (44_100, 64),
        (48_000, 128),
        (48_000, 480),
        (96_000, 1_024),
        (44_100, 2_048),
    ];

    #[test]
    fn asio_and_cpal_detectors_count_each_loss_once() {
        // Asio timing without lost audio is never a dropout.
        {
            // Repeatable noise in 0..1.
            let noise =
                |n: u64| (n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f64 / 16_777_216.0;
            for (rate, frames) in DROPOUT_FORMATS {
                let block = f64::from(frames) * 1.0e9 / f64::from(rate);
                let count = |clock: &dyn Fn(u64, f64) -> f64| dropouts(rate, frames, 60.0, clock);
                let case = format!("{frames} frames at {rate} Hz");
                assert_eq!(count(&|_, t| t), 0, "steady, {case}");
                assert_eq!(count(&|n, t| t + noise(n) * 4.0e6), 0, "late, {case}");
                let burst = |n, _| (n / 8 * 8) as f64 * block;
                assert_eq!(count(&burst), 0, "bursts, {case}");
                for tick in [1.0e6, 15.625e6] {
                    let ticks = |_, t: f64| (t / tick).floor() * tick;
                    assert_eq!(count(&ticks), 0, "{tick} ns ticks, {case}");
                }
                // One very late callback that the driver catches up with.
                let hiccup = |n, t| if n == 9_000 { t + 20.0e6 } else { t };
                assert_eq!(count(&hiccup), 0, "recovered hiccup, {case}");
                // The driver asks for two buffers at once when it starts.
                let start = |n, t| if n == 0 { t + block } else { t };
                assert_eq!(count(&start), 0, "start, {case}");
            }
            for ppm in [-1_000.0, 1_000.0] {
                let drift = dropouts(48_000, 512, 7_200.0, |_, t| t * (1.0 + ppm * 1.0e-6));
                assert_eq!(drift, 0, "{ppm} ppm for two hours");
            }
        }

        // Asio lost buffers count once per gap.
        {
            for (rate, frames) in DROPOUT_FORMATS {
                let block = f64::from(frames) * 1.0e9 / f64::from(rate);
                // Whole buffers, adding up to at least 1.5 ms, lost every 3 seconds.
                let lost = (1.5e6 / block).ceil() * block;
                let gaps = |_, t: f64| t + (t / 3.0e9).floor() * lost;
                assert_eq!(
                    dropouts(rate, frames, 32.0, gaps),
                    10,
                    "{frames} at {rate} Hz"
                );
            }
            // Waking from sleep is one dropout, however long it was.
            let sleep = |_, t: f64| if t > 5.0e9 { t + 3.6e12 } else { t };
            assert_eq!(dropouts(48_000, 128, 20.0, sleep), 1);
        }

        // Asio clock and format changes start over.
        {
            let mut detector = DropoutDetector::default();
            let mut time = 7_000_000_000;
            for (frames, rate, jump) in [
                (128, 48_000, 0_i64),
                (512, 48_000, 400_000_000),
                (512, 96_000, 400_000_000),
                // The clock goes back, as after a wrap.
                (512, 96_000, -3_000_000_000),
            ] {
                time = (time as i64 + jump) as u64;
                for _ in 0..2_000 {
                    assert!(!detector.observe(time, frames, rate));
                    time += u64::from(frames) * 1_000_000_000 / u64::from(rate);
                }
            }
            // A clock that stands still proves nothing.
            assert!((0..2_000).all(|_| !detector.observe(time, 512, 96_000)));
        }

        // Cpal xruns replace the asio detector and never count twice.
        {
            let info = |nanos: u64, xrun: bool| {
                let instant = cpal::StreamInstant::from_nanos(nanos);
                let timestamp = cpal::StreamTimestamp {
                    callback: instant,
                    device: instant,
                };
                cpal::CallbackInfo::new(timestamp, xrun)
            };
            for mode in [
                DropoutMode::XrunOnly,
                DropoutMode::WrittenFrames,
                DropoutMode::PlayedAudio,
            ] {
                let health = Arc::new(StreamHealth::default());
                let mut xruns = CallbackXruns::new(health.clone(), 1, mode);
                xruns.on_callback(&info(1_000_000, false), 480, 48_000);
                // A two-second stall: only a detector can see it.
                xruns.on_callback(&info(2_001_000_000, false), 480, 48_000);
                let detected = u32::from(mode != DropoutMode::XrunOnly);
                assert_eq!(health.xruns.load(ORDER), detected, "{mode:?}");
                // `cpal`'s own flag still counts, and retires the detector so nothing counts twice.
                xruns.on_callback(&info(2_011_000_000, true), 480, 48_000);
                xruns.on_callback(&info(9_000_000_000, false), 480, 48_000);
                assert_eq!(health.xruns.load(ORDER), 1 + detected, "{mode:?}");
            }
        }

        // Cpal hosts choose the written played or flag detector.
        {
            assert_eq!(
                dropout_mode_for_id("asionew:{driver}"),
                DropoutMode::WrittenFrames
            );
            assert_eq!(dropout_mode_for_id("asio:Driver"), DropoutMode::XrunOnly);
            let wasapi = if cfg!(windows) {
                DropoutMode::PlayedAudio
            } else {
                DropoutMode::XrunOnly
            };
            assert_eq!(dropout_mode_for_id("wasapi:{device}"), wasapi);
            assert_eq!(dropout_mode_for_id("wasapi_winrt:{device}"), wasapi);
        }

        // Cpal wasapi played clock uses timestamps and frames written.
        {
            let rate = 48_000;
            // One 8 ms loss after three seconds of steady 10 ms callbacks.
            let schedule = refill_schedule(rate, 0.0, 480, 600, |n| {
                10_000_000.0 + if n == 299 { 8_000_000.0 } else { 0.0 }
            });
            let frames_per_ns = f64::from(rate) / 1.0e9;
            let health = Arc::new(StreamHealth::default());
            let mut xruns = CallbackXruns::new(health.clone(), 3, DropoutMode::PlayedAudio);
            let mut queue = 0.0f64;
            let mut played = 0.0f64;
            let mut frames_written = 0u64;
            let mut last_time: Option<u64> = None;
            for (time_ns, block_frames) in schedule {
                if let Some(last) = last_time {
                    let wanted = (time_ns - last) as f64 * frames_per_ns;
                    let drained = queue.min(wanted);
                    queue -= drained;
                    played += drained;
                }
                last_time = Some(time_ns);
                let written_ns = i128::from(frames_written) * 1_000_000_000 / i128::from(rate);
                let played_ns = (played * 1.0e9 / f64::from(rate)) as i128;
                // A fixed 12 ms stream latency plus the audio still queued.
                let buffered_ns = u64::try_from((written_ns - played_ns).max(0)).unwrap_or(0);
                let device_ns = time_ns + buffered_ns + 12_000_000;
                let info = cpal::CallbackInfo::new(
                    cpal::StreamTimestamp {
                        callback: cpal::StreamInstant::from_nanos(time_ns),
                        device: cpal::StreamInstant::from_nanos(device_ns),
                    },
                    false,
                );
                xruns.on_callback(&info, block_frames, rate);
                frames_written += u64::from(block_frames);
                queue += f64::from(block_frames);
            }
            assert_eq!(health.xruns.load(ORDER), 1, "one 8 ms loss");
            assert_eq!(xruns.frames_written, frames_written);
        }
    }

    const SIM_START_NS: u64 = 7_000_000_000;

    /// Repeatable noise in 0..1.
    fn sim_noise(n: u64) -> f64 {
        (n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f64 / 16_777_216.0
    }

    #[derive(Debug, Default)]
    struct SimResult {
        played: u32,
        written: u32,
        dry_ns: f64,
    }

    /// Runs simulated callbacks `(time_ns, block_frames)` through a device that plays only what
    /// is queued, at `rate` frames per second times `1 + ppm * 1e-6`. Each callback observes the
    /// clock and the audio played before its block is added to the queue, as WASAPI's timestamp
    /// does. The same callbacks feed the ASIO written-frames detector, for comparison.
    fn simulate(rate: u32, ppm: f64, callbacks: impl IntoIterator<Item = (u64, u32)>) -> SimResult {
        let frames_per_ns = f64::from(rate) * (1.0 + ppm * 1.0e-6) / 1.0e9;
        let mut played_detector = PlayedDropoutDetector::device_clock();
        let mut written_detector = DropoutDetector::default();
        let mut result = SimResult::default();
        let mut queue_frames = 0.0f64;
        let mut played_frames = 0.0f64;
        let mut last_time: Option<u64> = None;
        for (time_ns, block_frames) in callbacks {
            if let Some(last) = last_time {
                let elapsed = time_ns.saturating_sub(last) as f64;
                let wanted = elapsed * frames_per_ns;
                if wanted > queue_frames {
                    result.dry_ns += (wanted - queue_frames) / frames_per_ns;
                    played_frames += queue_frames;
                    queue_frames = 0.0;
                } else {
                    queue_frames -= wanted;
                    played_frames += wanted;
                }
            }
            last_time = Some(time_ns);
            let played_ns = (played_frames * 1.0e9 / f64::from(rate)) as i128;
            result.played += u32::from(played_detector.observe(time_ns, played_ns));
            result.written += u32::from(written_detector.observe(time_ns, block_frames, rate));
            queue_frames += f64::from(block_frames);
        }
        result
    }

    /// Simulated callbacks whose blocks refill the queue: a priming block, then each callback
    /// writes the frames the device consumed since the previous one, rounded from a running
    /// total so drift stays exact. Intervals in nanoseconds come from `interval_ns`.
    fn refill_schedule(
        rate: u32,
        ppm: f64,
        prime_frames: u32,
        count: u64,
        interval_ns: impl Fn(u64) -> f64,
    ) -> Vec<(u64, u32)> {
        let frames_per_ns = f64::from(rate) * (1.0 + ppm * 1.0e-6) / 1.0e9;
        let mut schedule = Vec::with_capacity(count as usize + 1);
        let mut time = SIM_START_NS;
        schedule.push((time, prime_frames));
        let mut promised = 0.0f64;
        let mut written = 0u64;
        for n in 0..count {
            let next = time + interval_ns(n).round() as u64;
            promised += (next - time) as f64 * frames_per_ns;
            let total = promised.round() as u64;
            let block = total.saturating_sub(written).min(u64::from(u32::MAX)) as u32;
            written += u64::from(block);
            time = next;
            schedule.push((time, block));
        }
        schedule
    }

    /// Callbacks every 10 ms with fixed 10 ms blocks at 48 kHz, so the queue drains exactly
    /// between callbacks. Any extra delay in `extra_ns` leaves the device dry for that time.
    fn fixed_schedule(count: u64, extra_ns: impl Fn(u64) -> f64) -> Vec<(u64, u32)> {
        let mut schedule = Vec::with_capacity(count as usize + 1);
        let mut time = SIM_START_NS;
        schedule.push((time, 480));
        for n in 0..count {
            time += 10_000_000 + extra_ns(n).round() as u64;
            schedule.push((time, 480));
        }
        schedule
    }

    #[test]
    fn played_and_rune_clocks_count_only_real_losses() {
        // Played clock steady jittered bursty and drifting playback has no dropouts.
        {
            let rate = 48_000;
            let steady = refill_schedule(rate, 0.0, 2_400, 6_000, |_| 10_000_000.0);
            let result = simulate(rate, 0.0, steady);
            assert_eq!(result.played, 0, "steady playback");
            assert!(
                result.dry_ns < 1_000.0,
                "steady playback went dry: {}",
                result.dry_ns
            );

            let jittered = refill_schedule(rate, 0.0, 2_400, 6_000, |n| {
                10_000_000.0 + (sim_noise(n) - 0.5) * 3_000_000.0
            });
            let first = jittered[1].1;
            assert!(
                jittered.iter().skip(1).any(|(_, block)| *block != first),
                "jittered blocks must vary"
            );
            let result = simulate(rate, 0.0, jittered);
            assert_eq!(result.played, 0, "jittered playback");
            assert!(
                result.dry_ns < 1_000.0,
                "jittered playback went dry: {}",
                result.dry_ns
            );

            let bursty = refill_schedule(rate, 0.0, 2_400, 6_000, |n| match n % 3 {
                0 => 4_000_000.0,
                1 => 6_000_000.0,
                _ => 20_000_000.0,
            });
            let first = bursty[1].1;
            assert!(
                bursty.iter().skip(1).any(|(_, block)| *block != first),
                "bursty blocks must vary"
            );
            let result = simulate(rate, 0.0, bursty);
            assert_eq!(result.played, 0, "bursty playback");
            assert!(
                result.dry_ns < 1_000.0,
                "bursty playback went dry: {}",
                result.dry_ns
            );

            for ppm in [-1_000.0, 1_000.0] {
                let drifting = refill_schedule(rate, ppm, 2_400, 720_000, |_| 10_000_000.0);
                let result = simulate(rate, ppm, drifting);
                assert_eq!(result.played, 0, "{ppm} ppm for two hours");
                assert!(
                    result.dry_ns < 1_000.0,
                    "{ppm} ppm went dry: {}",
                    result.dry_ns
                );
            }
        }

        // Played clock late callback that only shortens the queue is clean.
        {
            let rate = 48_000;
            // Prime 50 ms of queue, then 10 ms callbacks writing 10 ms blocks. One callback arrives
            // 25 ms late (35 ms after the previous one), as in the measured 25 ms case.
            let mut callbacks = Vec::new();
            let mut time = SIM_START_NS;
            callbacks.push((time, 2_400));
            for n in 0..6_000u64 {
                let gap_ns = if n == 350 { 35_000_000 } else { 10_000_000 };
                time += gap_ns;
                callbacks.push((time, 480));
            }
            let result = simulate(rate, 0.0, callbacks);
            assert_eq!(result.played, 0, "a late callback did not lose audio");
            assert!(
                result.dry_ns < 1_000.0,
                "only the queue shortened, it did not run dry: {}",
                result.dry_ns
            );
            assert_eq!(
                result.written, 1,
                "the written-frames formula would have counted the late callback"
            );
        }

        // Played clock real losses count once each.
        {
            let rate = 48_000;
            for loss_ms in [3.0, 8.0, 28.0, 188.0] {
                let loss_ns = loss_ms * 1_000_000.0;
                let callbacks = fixed_schedule(6_000, |n| if n == 300 { loss_ns } else { 0.0 });
                let result = simulate(rate, 0.0, callbacks);
                assert_eq!(result.played, 1, "{loss_ms} ms lost once");
                assert!(
                    (result.dry_ns - loss_ns).abs() < 50_000.0,
                    "{loss_ms} ms: dry for {} ns",
                    result.dry_ns
                );
            }
        }

        // Played clock counts separate losses once and merges losses in one window.
        {
            let rate = 48_000;
            // Five 12 ms losses four seconds apart.
            let losses = [180u64, 580, 980, 1_380, 1_780];
            let callbacks = fixed_schedule(6_000, |n| {
                if losses.contains(&n) {
                    12_000_000.0
                } else {
                    0.0
                }
            });
            let result = simulate(rate, 0.0, callbacks);
            assert_eq!(result.played, 5);
            assert!((result.dry_ns - 5.0 * 12_000_000.0).abs() < 50_000.0);

            // Two 8 ms losses 100 ms apart, both inside the same half-second window.
            let losses = [270u64, 280];
            let callbacks = fixed_schedule(6_000, |n| {
                if losses.contains(&n) {
                    8_000_000.0
                } else {
                    0.0
                }
            });
            let result = simulate(rate, 0.0, callbacks);
            assert_eq!(result.played, 1);
            assert!((result.dry_ns - 2.0 * 8_000_000.0).abs() < 50_000.0);
        }

        // Played clock start up priming counts nothing.
        {
            let rate = 48_000;
            // The first callback writes 10 ms, and the next arrives 18 ms later: the device runs dry
            // for 8 ms during the skipped first window. After that, priming blocks vary and settle
            // into steady 10 ms playback.
            let mut callbacks = vec![(SIM_START_NS, 480)];
            let mut time = SIM_START_NS;
            for n in 0..6_000u64 {
                let (gap_ns, block) = if n == 0 {
                    (18_000_000, 480)
                } else if n < 10 {
                    (10_000_000, 480 + 48 * n as u32)
                } else {
                    (10_000_000, 480)
                };
                time += gap_ns;
                callbacks.push((time, block));
            }
            let result = simulate(rate, 0.0, callbacks);
            assert_eq!(result.played, 0, "start-up priming was counted");
        }

        // Played clock sleep of an hour counts once.
        {
            let rate = 48_000;
            let mut callbacks = Vec::new();
            let mut time = SIM_START_NS;
            callbacks.push((time, 480));
            for n in 0..6_000u64 {
                let gap_ns = if n == 500 {
                    3_600_000_000_000
                } else {
                    10_000_000
                };
                time += gap_ns;
                callbacks.push((time, 480));
            }
            let result = simulate(rate, 0.0, callbacks);
            assert_eq!(result.played, 1, "an hour asleep is one dropout");
        }

        // Played clock counts a loss that shows over two windows once.
        {
            let mut detector = PlayedDropoutDetector::device_clock();
            let mut dropouts = 0;
            // The device clock shows a 200 ms loss in ten steps, across a window's end.
            for start in 290..310_u64 {
                for n in 0..1_000_u64 {
                    let lost = n.saturating_sub(start).min(10) * 20_000_000;
                    let time = SIM_START_NS + (start * 1_000 + n) * 10_000_000;
                    let played = i128::from(time) - i128::from(lost);
                    dropouts += u32::from(detector.observe(time, played));
                }
                detector.restart();
            }
            assert_eq!(dropouts, 20);
        }

        // Rune clock start up discontinuity backwards and rate change count nothing.
        {
            let mut sim = RuneSim::new(48_000);
            // Start-up priming: the first callbacks ask for bigger blocks and report uneven latency.
            sim.latency_frames = 0;
            sim.observe(false);
            for _ in 0..5 {
                sim.frame_index += 1_056;
                sim.time_ns += 6.0e6;
                sim.latency_frames = 576;
                sim.observe(false);
            }
            sim.ticks(10_000);
            assert_eq!(sim.dropouts, 0, "start-up priming or steady playback");

            // Pause marked by a discontinuity: two seconds pass without audio, then playback resumes.
            sim.time_ns += 2.0e9;
            sim.latency_frames = 0;
            sim.observe(true);
            sim.latency_frames = 576;
            sim.ticks(1_000);
            assert_eq!(
                sim.dropouts, 0,
                "discontinuity must start over without counting"
            );

            // A frame_index that goes backwards starts over without counting.
            sim.frame_index = sim.frame_index.saturating_sub(4_800);
            sim.tick();
            sim.ticks(1_000);
            assert_eq!(sim.dropouts, 0, "backwards frame_index must start over");

            // A sample-rate change starts over without counting, even when the frame counter would
            // otherwise move the played clock across rates.
            let mut changed = RuneSim::new(44_100);
            changed.ticks(500);
            changed.rate = 48_000;
            changed.latency_frames = 576;
            changed.tick();
            changed.ticks(1_000);
            assert_eq!(changed.dropouts, 0, "sample-rate change must count nothing");

            // After those restarts the detector still counts a real loss exactly once.
            sim.time_ns += 20.0e6;
            sim.ticks(1_000);
            assert_eq!(sim.dropouts, 1, "a real loss still counts once");
        }

        // Measured on Windows: Rune's queue length can read one 10 ms device period off for seconds
        // and then come back, and steps back a little at nearly every callback.
        {
            let mut sim = RuneSim::new(48_000);
            let steady = sim.latency_frames;
            for tick in 0..20_000_u64 {
                let off_by_a_period = tick / 300 % 3 == 1;
                sim.latency_frames = steady + tick % 2 * 60 + u64::from(off_by_a_period) * 480;
                sim.tick();
            }
            assert_eq!(
                sim.dropouts, 0,
                "a queue estimate that moves is not lost audio"
            );

            sim.latency_frames = steady;
            sim.ticks(1_000);
            sim.time_ns += 8.0e6;
            sim.ticks(2_000);
            assert_eq!(sim.dropouts, 0, "one 8 ms loss cannot be proven");
            for _ in 0..2 {
                sim.time_ns += 8.0e6;
                sim.ticks(200);
            }
            sim.ticks(1_000);
            assert_eq!(sim.dropouts, 1, "two within five seconds can");
        }
    }

    /// Simulated Rune System Default stream. Time and `frame_index` advance together so the
    /// played position (`frame_index - latency_frames`) moves at the stream rate unless a test
    /// changes it on purpose.
    struct RuneSim {
        rate: u32,
        latency_frames: u64,
        time_ns: f64,
        frame_index: u64,
        detector: RuneDropoutDetector,
        dropouts: u32,
    }

    impl RuneSim {
        fn new(rate: u32) -> Self {
            Self {
                rate,
                latency_frames: u64::from(rate) * 12 / 1_000,
                time_ns: SIM_START_NS as f64,
                frame_index: 0,
                detector: RuneDropoutDetector::default(),
                dropouts: 0,
            }
        }

        fn observe(&mut self, discontinuity: bool) {
            let lost = self.detector.observe(
                self.time_ns.round() as u64,
                self.frame_index,
                self.latency_frames,
                self.rate,
                discontinuity,
            );
            self.dropouts += u32::from(lost);
        }

        /// One normal callback: about 6 ms of audio accepted and played.
        fn tick(&mut self) {
            let frames = (f64::from(self.rate) * 0.006).round() as u64;
            self.frame_index += frames;
            self.time_ns += frames as f64 * 1.0e9 / f64::from(self.rate);
            self.observe(false);
        }

        fn ticks(&mut self, count: u32) {
            for _ in 0..count {
                self.tick();
            }
        }
    }
}
