//! Streams the master, and optionally separate music and mic pairs, to disk while they play.
//!
//! ```text
//! audio thread             writer thread
//! CaptureTap  -- frames -->  ActiveTake (file, checkpoints)
//!             -- gaps   -->
//! ```
//!
//! The audio thread owns a [`CaptureTap`] while a take runs. It only pushes to preallocated rings
//! and stores atomics. Taps arrive and leave through rings too, so the audio thread never frees
//! one. When the frame ring is full, whole frames are dropped and counted, and the writer puts
//! silence of the same length in the file, so the take keeps its timing.

use super::music_only::MusicPath;
use crate::params::ParamStore;
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use slktr_core::recording::export::{
    self, ExportControl, ExportError, ExportReport, ExportRequest, TakeSource,
};
use slktr_core::recording::tracklist::{DeckNow, TakeLog, TrackName, TracklistLogger};
use slktr_core::recording::{ActiveTake, NewTake, StoredTake, TakeFormat};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long the disk may stall before frames are lost.
const RING_SECONDS: usize = 10;
/// Free space that a full ring needs before capture resumes, so a slow drive makes one long gap
/// instead of many short ones.
const RESUME_SECONDS: usize = 1;
const GAP_EVENTS: usize = 256;
/// A drive this slow cannot hold the recording. SLKTR stops and keeps what it has.
const MAX_GAPS: u32 = 20;
const MAX_LOST_SECONDS: u64 = 30;
const TAP_SLOTS: usize = 8;
/// How often the writer makes the take safe against a crash.
const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(5);
/// How often the writer looks at the free space.
const SPACE_INTERVAL: Duration = Duration::from_secs(2);
/// SLKTR stops with this much space left, so the file, its record and the computer stay healthy.
const MIN_FREE_BYTES: u64 = 100_000_000;
const WRITER_IDLE: Duration = Duration::from_millis(10);
/// The writer stops waiting for the audio thread after this. No stream may be running.
const TAP_CLOSE_WAIT: Duration = Duration::from_millis(250);
/// After this, the user is told that the drive does not answer.
const DRAIN_PATIENCE: Duration = Duration::from_secs(10);
/// Longest samples block that one disk write gets.
const WRITE_FRAMES: usize = 8_192;

pub const STEREO_CHANNELS: usize = 2;
/// Master L/R, Music Only L/R, Mic/Vocal L/R.
pub const MULTITRACK_CHANNELS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopReason {
    User = 1,
    RateChanged = 2,
    TooSlow = 3,
    WriteFailed = 4,
    DiskFull = 5,
}

/// Progress and stop requests shared by the audio thread, the writer and the UI.
#[derive(Default)]
struct TakeStatus {
    /// `0` while the take runs, else a [`StopReason`]. The first reason wins.
    stop: AtomicU8,
    /// The audio thread will push nothing more.
    closed: AtomicBool,
    /// Frames of the take so far, with the lost ones.
    timeline: AtomicU64,
    lost: AtomicU64,
    gaps: AtomicU32,
    /// The user's folder did not work, so the take is in SLKTR's own.
    own_folder: AtomicBool,
}

impl TakeStatus {
    fn request_stop(&self, reason: StopReason) {
        let _ = self
            .stop
            .compare_exchange(0, reason as u8, Ordering::AcqRel, Ordering::Acquire);
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire) != 0
    }

    fn reason(&self) -> StopReason {
        match self.stop.load(Ordering::Acquire) {
            2 => StopReason::RateChanged,
            3 => StopReason::TooSlow,
            4 => StopReason::WriteFailed,
            5 => StopReason::DiskFull,
            _ => StopReason::User,
        }
    }
}

/// Free bytes on the drive for recordings. Read off the UI thread, because a drive may be slow.
struct Space {
    free: AtomicU64,
    busy: AtomicBool,
}

impl Space {
    const UNKNOWN: u64 = u64::MAX;

    fn new() -> Self {
        Self {
            free: AtomicU64::new(Self::UNKNOWN),
            busy: AtomicBool::new(false),
        }
    }

    fn set(&self, free: Option<u64>) {
        self.free
            .store(free.unwrap_or(Self::UNKNOWN), Ordering::Relaxed);
    }

    fn get(&self) -> Option<u64> {
        let free = self.free.load(Ordering::Relaxed);
        (free != Self::UNKNOWN).then_some(free)
    }
}

/// How fast a take grows. A multitrack take holds three stereo pairs.
pub(crate) fn bytes_per_second(sample_rate: u32, multitrack: bool) -> u64 {
    let channels = if multitrack {
        MULTITRACK_CHANNELS
    } else {
        STEREO_CHANNELS
    };
    u64::from(sample_rate) * (channels * size_of::<f32>()) as u64
}

/// Whole minutes of recording that fit before SLKTR stops the take to protect the drive.
pub(crate) fn minutes_left(free_bytes: u64, bytes_per_second: u64) -> Option<u64> {
    free_bytes
        .saturating_sub(MIN_FREE_BYTES)
        .checked_div(bytes_per_second * 60)
}

/// What the UI shows while a take runs.
#[derive(Clone, Debug, Default)]
pub(crate) struct RecordingProgress {
    pub seconds: f64,
    pub lost_seconds: f64,
    pub gaps: u32,
    pub free_bytes: Option<u64>,
    pub bytes_per_second: u64,
    pub own_folder: bool,
    pub multitrack: bool,
    pub tracks: usize,
    pub markers: usize,
}

impl RecordingProgress {
    /// Whole minutes of recording that still fit.
    pub(crate) fn minutes_left(&self) -> Option<u64> {
        minutes_left(self.free_bytes?, self.bytes_per_second)
    }
}

/// A take from an earlier run, offered to the user.
pub(crate) struct RecoveredTake {
    pub id: u64,
    pub seconds: f64,
    pub bytes: u64,
    /// Takes that follow this one.
    pub waiting: usize,
}

/// Lost frames, placed before the frame with this index among the pushed ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Gap {
    before: u64,
    frames: u64,
}

/// A ring slot is a whole frame, so a full ring can never split one.
enum FrameSender {
    Stereo(Producer<[f32; STEREO_CHANNELS]>),
    Multitrack(Producer<[f32; MULTITRACK_CHANNELS]>),
}

enum FrameReceiver {
    Stereo(Consumer<[f32; STEREO_CHANNELS]>),
    Multitrack(Consumer<[f32; MULTITRACK_CHANNELS]>),
}

/// Makes a ring whose memory is already in use, so the audio thread never causes a page fault.
fn touched_ring<T: Copy>(frames: usize, silence: T) -> (Producer<T>, Consumer<T>) {
    let (mut producer, mut consumer) = RingBuffer::new(frames);
    while producer.push(silence).is_ok() {}
    while consumer.pop().is_ok() {}
    (producer, consumer)
}

impl FrameSender {
    fn slots(&self) -> usize {
        match self {
            Self::Stereo(ring) => ring.slots(),
            Self::Multitrack(ring) => ring.slots(),
        }
    }
}

impl FrameReceiver {
    fn slots(&self) -> usize {
        match self {
            Self::Stereo(ring) => ring.slots(),
            Self::Multitrack(ring) => ring.slots(),
        }
    }

    /// Replaces `out` with up to `frames` interleaved frames.
    fn read(&mut self, frames: usize, out: &mut Vec<f32>) {
        fn take<const N: usize>(ring: &mut Consumer<[f32; N]>, frames: usize, out: &mut Vec<f32>) {
            for _ in 0..frames {
                let Ok(frame) = ring.pop() else { break };
                out.extend_from_slice(&frame);
            }
        }
        out.clear();
        match self {
            Self::Stereo(ring) => take(ring, frames, out),
            Self::Multitrack(ring) => take(ring, frames, out),
        }
    }
}

/// The audio thread's end of one take.
pub(super) struct CaptureTap {
    frames: FrameSender,
    gaps: Producer<Gap>,
    status: Arc<TakeStatus>,
    pushed: u64,
    lost: u64,
    /// Frames lost since the last pushed one.
    gap: u64,
    resume_slots: usize,
    max_lost: u64,
    /// The music without the mic. Only a multitrack take has it.
    pub(super) music: Option<Box<MusicPath>>,
}

impl CaptureTap {
    /// Call first in each block. False means that the take is over: push nothing.
    fn begin_block(&mut self) -> bool {
        if !self.status.stopping() {
            return true;
        }
        self.publish_gap();
        self.status.closed.store(true, Ordering::Release);
        false
    }

    /// Adds one frame of finite samples. `music` and `mic` are used only by a multitrack take.
    #[inline]
    pub(super) fn push(&mut self, master: [f32; 2], music: [f32; 2], mic: [f32; 2]) {
        if self.gap > 0 && (self.frames.slots() < self.resume_slots || !self.publish_gap()) {
            self.lose_frame();
            return;
        }
        let sent = match &mut self.frames {
            FrameSender::Stereo(ring) => ring.push(master).is_ok(),
            FrameSender::Multitrack(ring) => ring
                .push([master[0], master[1], music[0], music[1], mic[0], mic[1]])
                .is_ok(),
        };
        if sent {
            self.pushed += 1;
        } else {
            self.lose_frame();
        }
    }

    fn lose_frame(&mut self) {
        if self.gap == 0 {
            self.status.gaps.fetch_add(1, Ordering::Relaxed);
        }
        self.gap += 1;
        self.lost += 1;
    }

    /// The writer sees a gap before the frame that follows it, because it is sent first.
    fn publish_gap(&mut self) -> bool {
        if self.gap == 0 {
            return true;
        }
        let gap = Gap {
            before: self.pushed,
            frames: self.gap,
        };
        let sent = self.gaps.push(gap).is_ok();
        if sent {
            self.gap = 0;
        }
        sent
    }

    /// Call last in each block.
    pub(super) fn end_block(&mut self) {
        self.status.lost.store(self.lost, Ordering::Relaxed);
        self.status
            .timeline
            .store(self.pushed + self.lost, Ordering::Relaxed);
        if self.lost > self.max_lost || self.status.gaps.load(Ordering::Relaxed) > MAX_GAPS {
            self.status.request_stop(StopReason::TooSlow);
        }
    }
}

/// The audio thread's ends of the rings that bring taps in and take them away.
pub(super) struct TapPort {
    incoming: Consumer<Box<CaptureTap>>,
    retired: Producer<Box<CaptureTap>>,
}

impl TapPort {
    /// Call once at the start of each block, before the graph runs. Takes a new tap and retires a
    /// finished one. Never allocates or frees.
    pub(super) fn begin_block(&mut self, tap: &mut Option<Box<CaptureTap>>) {
        while let Ok(next) = self.incoming.pop() {
            if let Some(mut old) = tap.replace(next) {
                old.begin_block();
                self.retire(old);
            }
        }
        if tap.as_mut().is_some_and(|tap| !tap.begin_block())
            && let Some(old) = tap.take()
        {
            self.retire(old);
        }
    }

    fn retire(&mut self, tap: Box<CaptureTap>) {
        // The control side empties this ring before it sends a tap, so it has room. If that ever
        // breaks, a leak is better than freeing memory here.
        if let Err(PushError::Full(tap)) = self.retired.push(tap) {
            std::mem::forget(tap);
        }
    }
}

/// Which load of each deck has which name. The UI knows the names, the engine knows the loads.
type DeckNames = [Option<(u64, TrackName)>; 2];

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Follows the decks for the tracklist. It runs on the writer thread, so the log stays exact while
/// the window is hidden or busy.
struct Watcher {
    logger: Arc<Mutex<TracklistLogger>>,
    names: Arc<Mutex<DeckNames>>,
    /// The load on each deck and the frames that it was heard.
    decks: Box<dyn Fn() -> [(u64, u64); 2] + Send>,
}

impl Watcher {
    fn observe(&self, position: u64) {
        let heard = (self.decks)();
        let names = locked(&self.names).clone();
        let decks = std::array::from_fn(|deck| {
            let (load, heard) = heard[deck];
            let track = names[deck]
                .as_ref()
                .filter(|(named, _)| *named == load)
                .map(|(_, name)| name.clone());
            DeckNow { load, heard, track }
        });
        locked(&self.logger).observe(position, decks);
    }

    fn log(&self) -> TakeLog {
        locked(&self.logger).log()
    }
}

/// The writer's end of one take.
struct TapReader {
    frames: FrameReceiver,
    gaps: Consumer<Gap>,
    status: Arc<TakeStatus>,
    /// Pushed frames read so far.
    read: u64,
    /// Lost frames replaced with silence so far.
    filled: u64,
    next_gap: Option<Gap>,
    /// Empty when a test reads the capture.
    watcher: Option<Watcher>,
}

fn capture_pair(
    sample_rate: u32,
    ring_frames: usize,
    music: Option<Box<MusicPath>>,
) -> (Box<CaptureTap>, TapReader) {
    let status = Arc::new(TakeStatus::default());
    let (sender, receiver) = if music.is_some() {
        let (sender, receiver) = touched_ring(ring_frames, [0.0; MULTITRACK_CHANNELS]);
        (
            FrameSender::Multitrack(sender),
            FrameReceiver::Multitrack(receiver),
        )
    } else {
        let (sender, receiver) = touched_ring(ring_frames, [0.0; STEREO_CHANNELS]);
        (FrameSender::Stereo(sender), FrameReceiver::Stereo(receiver))
    };
    let (gap_sender, gap_receiver) = touched_ring(
        GAP_EVENTS,
        Gap {
            before: 0,
            frames: 0,
        },
    );
    let tap = CaptureTap {
        frames: sender,
        gaps: gap_sender,
        status: status.clone(),
        pushed: 0,
        lost: 0,
        gap: 0,
        resume_slots: (RESUME_SECONDS * sample_rate as usize).min(ring_frames / 2),
        max_lost: MAX_LOST_SECONDS * u64::from(sample_rate),
        music,
    };
    let reader = TapReader {
        frames: receiver,
        gaps: gap_receiver,
        status,
        read: 0,
        filled: 0,
        next_gap: None,
        watcher: None,
    };
    (Box::new(tap), reader)
}

/// Where the writer puts a take. Tests replace the disk with their own.
trait TakeSink: Send + 'static {
    fn write(&mut self, samples: &[f32]) -> Result<(), String>;
    fn write_gap(&mut self, frames: u64) -> Result<(), String>;
    fn checkpoint(&mut self) -> Result<(), String>;
    fn set_log(&mut self, log: TakeLog);
    /// Free bytes on the drive, when it can say.
    fn free_space(&self) -> Option<u64>;
}

impl TakeSink for ActiveTake {
    fn write(&mut self, samples: &[f32]) -> Result<(), String> {
        ActiveTake::write(self, samples)
    }

    fn write_gap(&mut self, frames: u64) -> Result<(), String> {
        ActiveTake::write_gap(self, frames)
    }

    fn checkpoint(&mut self) -> Result<(), String> {
        ActiveTake::checkpoint(self)
    }

    fn set_log(&mut self, log: TakeLog) {
        ActiveTake::set_log(self, log);
    }

    fn free_space(&self) -> Option<u64> {
        self.audio_path().parent().and_then(free_space)
    }
}

fn free_space(folder: &Path) -> Option<u64> {
    fs4::available_space(folder).ok()
}

impl TapReader {
    /// Moves everything that is ready to the sink. Returns false when there was nothing.
    fn drain(&mut self, sink: &mut impl TakeSink, buffer: &mut Vec<f32>) -> Result<bool, String> {
        let mut moved = false;
        loop {
            // Count the frames first: every gap before them is then visible.
            let ready = self.frames.slots();
            if self.next_gap.is_none() {
                self.next_gap = self.gaps.pop().ok();
            }
            let mut wanted = ready.min(WRITE_FRAMES);
            if let Some(gap) = self.next_gap {
                let until_gap = gap.before - self.read;
                if until_gap == 0 {
                    sink.write_gap(gap.frames)?;
                    self.filled += gap.frames;
                    self.next_gap = None;
                    moved = true;
                    continue;
                }
                wanted = wanted.min(usize::try_from(until_gap).unwrap_or(usize::MAX));
            }
            if wanted == 0 {
                return Ok(moved);
            }
            self.frames.read(wanted, buffer);
            sink.write(buffer)?;
            self.read += wanted as u64;
            moved = true;
        }
    }

    /// Runs until the take stops. An error means that the sink cannot continue.
    fn run(&mut self, sink: &mut impl TakeSink, space: &Space) -> Result<(), String> {
        let result = self.run_until_stopped(sink, space);
        if result.is_err() {
            self.status.request_stop(StopReason::WriteFailed);
        }
        self.watch();
        if let Some(watcher) = &self.watcher {
            sink.set_log(watcher.log());
        }
        result
    }

    fn watch(&self) {
        if let Some(watcher) = &self.watcher {
            watcher.observe(self.status.timeline.load(Ordering::Relaxed));
        }
    }

    fn run_until_stopped(&mut self, sink: &mut impl TakeSink, space: &Space) -> Result<(), String> {
        let mut buffer = Vec::with_capacity(WRITE_FRAMES * MULTITRACK_CHANNELS);
        let mut checkpoint = Instant::now();
        let mut stopping_since = None;
        let mut space_checked: Option<Instant> = None;
        loop {
            // Read the flags before the last drain, so nothing can arrive after it.
            let closed = self.status.closed.load(Ordering::Acquire);
            if self.status.stopping() {
                stopping_since.get_or_insert_with(Instant::now);
            }
            let gave_up = stopping_since.is_some_and(|since| since.elapsed() >= TAP_CLOSE_WAIT);
            let moved = self.drain(sink, &mut buffer)?;
            self.watch();
            if closed || gave_up {
                // The gap ring was full when the tap closed. Keep the length right anyway.
                let missing = self
                    .status
                    .lost
                    .load(Ordering::Relaxed)
                    .saturating_sub(self.filled);
                if missing > 0 {
                    sink.write_gap(missing)?;
                    self.filled += missing;
                }
                return Ok(());
            }
            if space_checked.is_none_or(|at| at.elapsed() >= SPACE_INTERVAL) {
                space_checked = Some(Instant::now());
                let free = sink.free_space();
                space.set(free);
                if free.is_some_and(|free| free < MIN_FREE_BYTES) {
                    self.status.request_stop(StopReason::DiskFull);
                }
            }
            if checkpoint.elapsed() >= CHECKPOINT_INTERVAL {
                if let Some(watcher) = &self.watcher {
                    sink.set_log(watcher.log());
                }
                sink.checkpoint()?;
                checkpoint = Instant::now();
            }
            if !moved {
                std::thread::sleep(WRITER_IDLE);
            }
        }
    }
}

/// What to record and where.
pub(crate) struct RecordingOptions {
    /// The user's folder. SLKTR's own folder is used when this is empty or does not work.
    pub folder: Option<PathBuf>,
    pub multitrack: bool,
    /// How long the audience must hear a track before it is listed.
    pub track_seconds: u32,
}

/// How a take ended. `id` is empty when there is nothing to save.
#[derive(Debug)]
pub(crate) struct StoppedTake {
    pub id: Option<u64>,
    pub seconds: f64,
    pub bytes: u64,
    pub lost_seconds: f64,
    pub reason: StopReason,
    pub error: Option<String>,
}

#[derive(Debug)]
pub(crate) enum RecorderEvent {
    Stopped(StoppedTake),
    /// The take stopped, but the drive has not finished for [`DRAIN_PATIENCE`]. Sent once.
    DriveNotAnswering,
    /// The take still waits, whatever the result. Only [`Recorder::discard`] deletes it.
    Exported(Result<ExportReport, ExportError>),
}

/// The take that waits, as the export window shows it.
pub(crate) struct WaitingTake {
    pub source: TakeSource,
    pub started_unix: u64,
}

struct Written {
    take: Option<StoredTake>,
    error: Option<String>,
}

enum Phase {
    Idle,
    Running {
        status: Arc<TakeStatus>,
        format: TakeFormat,
        writer: JoinHandle<Written>,
        stopped_at: Option<Instant>,
        warned: bool,
        logger: Arc<Mutex<TracklistLogger>>,
    },
    Pending(StoredTake),
    Exporting {
        job: JoinHandle<(StoredTake, Result<ExportReport, ExportError>)>,
        control: Arc<ExportControl>,
    },
}

struct Control {
    /// Counts takes, so a late answer from a dialog cannot touch a newer one.
    id: u64,
    phase: Phase,
    /// Takes from an earlier run that wait for their turn.
    recovered: VecDeque<StoredTake>,
    outgoing: Producer<Box<CaptureTap>>,
    retired: Consumer<Box<CaptureTap>>,
}

/// The control side. The audio thread never touches it.
pub(super) struct Recorder {
    control: Mutex<Control>,
    port: Mutex<Option<TapPort>>,
    space: Arc<Space>,
    names: Arc<Mutex<DeckNames>>,
}

impl Recorder {
    pub(super) fn new() -> Self {
        let (outgoing, incoming) = RingBuffer::new(TAP_SLOTS);
        // Every queued tap and the active one fit, so a retired tap always has a place.
        let (retired_sender, retired) = RingBuffer::new(TAP_SLOTS * 2);
        Self {
            control: Mutex::new(Control {
                id: 0,
                phase: Phase::Idle,
                recovered: VecDeque::new(),
                outgoing,
                retired,
            }),
            port: Mutex::new(Some(TapPort {
                incoming,
                retired: retired_sender,
            })),
            space: Arc::new(Space::new()),
            names: Arc::default(),
        }
    }

    /// The audio thread's end. Take it once, when the mixer is built.
    pub(super) fn take_port(&self) -> Option<TapPort> {
        self.port.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn control(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `sample_rate` runs under the lock that [`Self::rate_changed`] takes, so a take never
    /// starts at an old rate. `decks` gives the load on each deck and the frames it was heard.
    pub(super) fn start(
        &self,
        manifest_dir: &Path,
        options: RecordingOptions,
        params: &ParamStore,
        sample_rate: impl Fn() -> u32,
        decks: impl Fn() -> [(u64, u64); 2] + Send + 'static,
    ) -> Result<(), String> {
        let mut control = self.control();
        if !matches!(control.phase, Phase::Idle) {
            return Err("save or discard the last recording first".into());
        }
        while control.retired.pop().is_ok() {}
        let sample_rate = sample_rate();
        let music = options
            .multitrack
            .then(|| Box::new(MusicPath::new(sample_rate, params)));
        let format = TakeFormat {
            sample_rate,
            channels: if options.multitrack {
                MULTITRACK_CHANNELS as u16
            } else {
                STEREO_CHANNELS as u16
            },
        };
        let (tap, mut reader) =
            capture_pair(sample_rate, RING_SECONDS * sample_rate as usize, music);
        if control.outgoing.is_full() {
            return Err("the audio output is not running".into());
        }
        let logger = Arc::new(Mutex::new(TracklistLogger::new(
            sample_rate,
            options.track_seconds,
        )));
        reader.watcher = Some(Watcher {
            logger: logger.clone(),
            names: self.names.clone(),
            decks: Box::new(decks),
        });
        let status = reader.status.clone();
        let space = self.space.clone();
        space.set(None);
        let manifest_dir = manifest_dir.to_path_buf();
        // The file is made on the writer thread, so a slow drive cannot freeze the window.
        let writer = std::thread::Builder::new()
            .name("recorder".into())
            .spawn(
                move || match open_take(manifest_dir, options.folder, format) {
                    Ok((mut take, own_folder)) => {
                        reader
                            .status
                            .own_folder
                            .store(own_folder, Ordering::Relaxed);
                        let stopped = reader.run(&mut take, &space).err();
                        let (take, unfinished) = take.finish();
                        Written {
                            take: Some(take),
                            error: stopped.or(unfinished),
                        }
                    }
                    Err(error) => {
                        reader.status.request_stop(StopReason::WriteFailed);
                        Written {
                            take: None,
                            error: Some(error),
                        }
                    }
                },
            )
            .map_err(|error| error.to_string())?;
        // Room was checked above, and only this side sends.
        let _ = control.outgoing.push(tap);
        control.id += 1;
        control.phase = Phase::Running {
            status,
            format,
            writer,
            stopped_at: None,
            warned: false,
            logger,
        };
        Ok(())
    }

    /// Asks the take to stop. [`Self::poll`] reports it once everything is on disk.
    pub(super) fn stop(&self) {
        Self::request_stop(&mut self.control(), StopReason::User);
    }

    fn request_stop(control: &mut Control, reason: StopReason) -> Option<Arc<TakeStatus>> {
        let Phase::Running {
            status, stopped_at, ..
        } = &mut control.phase
        else {
            return None;
        };
        status.request_stop(reason);
        stopped_at.get_or_insert_with(Instant::now);
        Some(status.clone())
    }

    /// One take holds one sample rate, so a new rate ends it. Call while no stream renders.
    pub(super) fn rate_changed(&self) {
        if let Some(status) = Self::request_stop(&mut self.control(), StopReason::RateChanged) {
            status.closed.store(true, Ordering::Release);
        }
    }

    pub(super) fn is_capturing(&self) -> bool {
        matches!(&self.control().phase, Phase::Running { status, .. } if !status.stopping())
    }

    /// Names the track of one load. The name of another load never reaches the tracklist.
    pub(super) fn name_deck(&self, deck: usize, load: u64, name: TrackName) {
        if let Some(slot) = locked(&self.names).get_mut(deck) {
            *slot = Some((load, name));
        }
    }

    /// Adds a marker at this moment. Returns its number and its time in seconds.
    pub(super) fn mark(&self, title: String) -> Result<(usize, f64), String> {
        let control = self.control();
        let Phase::Running {
            status,
            format,
            logger,
            ..
        } = &control.phase
        else {
            return Err("no recording is running".into());
        };
        if status.stopping() {
            return Err("the recording has stopped".into());
        }
        let frame = status.timeline.load(Ordering::Relaxed);
        let number = locked(logger)
            .mark(frame, title)
            .ok_or("there is already a marker here")?;
        Ok((number, frame as f64 / f64::from(format.sample_rate)))
    }

    /// How the running take is doing. Empty when none runs.
    pub(super) fn progress(&self) -> Option<RecordingProgress> {
        let control = self.control();
        let Phase::Running {
            status,
            format,
            logger,
            ..
        } = &control.phase
        else {
            return None;
        };
        let (tracks, markers) = locked(logger).counts();
        let multitrack = usize::from(format.channels) == MULTITRACK_CHANNELS;
        let rate = f64::from(format.sample_rate);
        Some(RecordingProgress {
            seconds: status.timeline.load(Ordering::Relaxed) as f64 / rate,
            lost_seconds: status.lost.load(Ordering::Relaxed) as f64 / rate,
            gaps: status.gaps.load(Ordering::Relaxed),
            free_bytes: self.space.get(),
            bytes_per_second: bytes_per_second(format.sample_rate, multitrack),
            own_folder: status.own_folder.load(Ordering::Relaxed),
            multitrack,
            tracks,
            markers,
        })
    }

    pub(super) fn space(&self) -> Option<u64> {
        self.space.get()
    }

    /// Looks up the free space for the next take on another thread.
    pub(super) fn check_space(&self, own_folder: PathBuf, folder: Option<PathBuf>) {
        if self.space.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let space = self.space.clone();
        let started = std::thread::Builder::new()
            .name("recording-space".into())
            .spawn(move || {
                // SLKTR's own folder may not exist yet, but its parent is on the same drive.
                let own = || own_folder.ancestors().find_map(free_space);
                space.set(folder.as_deref().and_then(free_space).or_else(own));
                space.busy.store(false, Ordering::Release);
            });
        if started.is_err() {
            self.space.busy.store(false, Ordering::Release);
        }
    }

    /// Deletes the waiting take. After an error it is no longer offered in this run, and the next
    /// start finds it again.
    pub(super) fn discard(&self, id: u64) -> Result<(), String> {
        let mut control = self.control();
        if control.id != id || !matches!(control.phase, Phase::Pending(_)) {
            return Err("the recording is not waiting".into());
        }
        match std::mem::replace(&mut control.phase, Phase::Idle) {
            Phase::Pending(take) => take.discard(),
            _ => Ok(()),
        }
    }

    /// The take that waits for the user.
    pub(super) fn waiting(&self, id: u64) -> Option<WaitingTake> {
        let control = self.control();
        match &control.phase {
            Phase::Pending(take) if control.id == id => Some(WaitingTake {
                source: take.source(),
                started_unix: take.started_unix(),
            }),
            _ => None,
        }
    }

    /// Makes files from the waiting take on another thread. `log` is the tracklist as the user
    /// left it, and is kept with the take.
    pub(super) fn export(
        &self,
        id: u64,
        request: ExportRequest,
        log: TakeLog,
    ) -> Result<Arc<ExportControl>, String> {
        let mut control = self.control();
        if control.id != id || !matches!(control.phase, Phase::Pending(_)) {
            return Err("recording is no longer pending".into());
        }
        let progress = Arc::new(ExportControl::gentle());
        let shared = progress.clone();
        // The take travels through this channel, so it stays here if no thread starts.
        let (sender, receiver) = std::sync::mpsc::channel::<StoredTake>();
        let job = std::thread::Builder::new()
            .name("recording-export".into())
            .spawn(move || {
                let mut take = receiver.recv().expect("the take is sent below");
                take.set_log(log);
                let result = export::export(&take.source(), &request, &shared);
                (take, result)
            })
            .map_err(|error| error.to_string())?;
        let exporting = Phase::Exporting {
            job,
            control: progress.clone(),
        };
        if let Phase::Pending(take) = std::mem::replace(&mut control.phase, exporting) {
            let _ = sender.send(take);
        }
        Ok(progress)
    }

    /// Reports a finished stop or export. Call it often from the UI.
    pub(super) fn poll(&self) -> Option<RecorderEvent> {
        let mut control = self.control();
        while control.retired.pop().is_ok() {}
        match &mut control.phase {
            Phase::Running {
                status,
                writer,
                stopped_at,
                warned,
                ..
            } => {
                if writer.is_finished() {
                    return Self::finish_capture(&mut control).map(RecorderEvent::Stopped);
                }
                if status.stopping() {
                    let since = *stopped_at.get_or_insert_with(Instant::now);
                    if !*warned && since.elapsed() >= DRAIN_PATIENCE {
                        *warned = true;
                        return Some(RecorderEvent::DriveNotAnswering);
                    }
                }
                None
            }
            Phase::Exporting { job, .. } if job.is_finished() => {
                Self::finish_export(&mut control).map(RecorderEvent::Exported)
            }
            _ => None,
        }
    }

    fn finish_capture(control: &mut Control) -> Option<StoppedTake> {
        let Phase::Running {
            status,
            format,
            writer,
            ..
        } = std::mem::replace(&mut control.phase, Phase::Idle)
        else {
            return None;
        };
        let written = writer.join().unwrap_or_else(|_| Written {
            take: None,
            error: Some("the recorder stopped unexpectedly".into()),
        });
        let mut stopped = StoppedTake {
            id: None,
            seconds: 0.0,
            bytes: 0,
            lost_seconds: status.lost.load(Ordering::Relaxed) as f64
                / f64::from(format.sample_rate),
            reason: status.reason(),
            error: written.error,
        };
        if let Some(take) = written.take {
            if take.frames() == 0 {
                let _ = take.discard();
            } else {
                stopped.id = Some(control.id);
                stopped.seconds = take.seconds();
                stopped.bytes = take_bytes(&take);
                control.phase = Phase::Pending(take);
            }
        }
        Some(stopped)
    }

    fn finish_export(control: &mut Control) -> Option<Result<ExportReport, ExportError>> {
        let Phase::Exporting { job, .. } = std::mem::replace(&mut control.phase, Phase::Idle)
        else {
            return None;
        };
        let Ok((take, result)) = job.join() else {
            // The files are untouched, so the next start offers the take again.
            return Some(Err(ExportError::Failed(
                "The export stopped unexpectedly.".into(),
            )));
        };
        control.phase = Phase::Pending(take);
        Some(result)
    }

    /// Adds takes from an earlier run. They are offered one at a time by
    /// [`Self::next_recovered`].
    pub(super) fn add_recovered(&self, takes: Vec<StoredTake>) {
        self.control().recovered.extend(takes);
    }

    /// Offers the next recovered take when nothing else needs the user.
    pub(super) fn next_recovered(&self) -> Option<RecoveredTake> {
        let mut control = self.control();
        if !matches!(control.phase, Phase::Idle) {
            return None;
        }
        let take = control.recovered.pop_front()?;
        control.id += 1;
        let offered = RecoveredTake {
            id: control.id,
            seconds: take.seconds(),
            bytes: take_bytes(&take),
            waiting: control.recovered.len(),
        };
        control.phase = Phase::Pending(take);
        Some(offered)
    }

    /// Finishes the file before SLKTR closes. Call after the output stopped. A take that is not
    /// saved stays on disk, and the next start offers it.
    pub(super) fn close(&self) {
        let mut control = self.control();
        if let Some(status) = Self::request_stop(&mut control, StopReason::User) {
            status.closed.store(true, Ordering::Release);
            let deadline = Instant::now() + DRAIN_PATIENCE;
            while matches!(&control.phase, Phase::Running { writer, .. } if !writer.is_finished()) {
                if Instant::now() >= deadline {
                    eprintln!("slktr audio: the drive did not finish a recording in time");
                    return;
                }
                std::thread::sleep(WRITER_IDLE);
            }
            Self::finish_capture(&mut control);
        }
        if let Phase::Exporting { control: job, .. } = &control.phase {
            job.cancel();
            Self::finish_export(&mut control);
        }
    }
}

/// Audio bytes of a take. The header is too small to matter to the user.
fn take_bytes(take: &StoredTake) -> u64 {
    take.frames() * u64::from(take.format().channels) * size_of::<f32>() as u64
}

/// Opens the file in the user's folder, or in SLKTR's own when that one does not work. The flag
/// says that it fell back.
fn open_take(
    manifest_dir: PathBuf,
    folder: Option<PathBuf>,
    format: TakeFormat,
) -> Result<(ActiveTake, bool), String> {
    let create = |audio_dir: PathBuf| {
        ActiveTake::create(NewTake {
            manifest_dir: manifest_dir.clone(),
            audio_dir,
            format,
        })
    };
    let mut fell_back = false;
    if let Some(folder) = folder {
        match create(folder) {
            Ok(take) => return Ok((take, false)),
            Err(error) => eprintln!("slktr audio: recording folder not used: {error}"),
        }
        fell_back = true;
    }
    create(manifest_dir.clone()).map(|take| (take, fell_back))
}

/// Reads a capture without a disk, for tests of the live mixer.
#[doc(hidden)]
pub struct CaptureProbe {
    reader: TapReader,
}

// Only the integration tests read a capture.
#[allow(dead_code)]
impl CaptureProbe {
    /// The frames that are ready, interleaved. Gaps are left out.
    pub fn read(&mut self) -> Vec<f32> {
        let mut out = Vec::new();
        let ready = self.reader.frames.slots();
        self.reader.frames.read(ready, &mut out);
        out
    }

    /// Each gap as the number of frames sent before it and its length.
    pub fn gaps(&mut self) -> Vec<(u64, u64)> {
        std::iter::from_fn(|| self.reader.gaps.pop().ok())
            .map(|gap| (gap.before, gap.frames))
            .collect()
    }

    /// Frames of the take so far and how many of them were lost.
    pub fn counts(&self) -> (u64, u64) {
        let status = &self.reader.status;
        (
            status.timeline.load(Ordering::Relaxed),
            status.lost.load(Ordering::Relaxed),
        )
    }

    pub fn stop(&self) {
        self.reader.status.request_stop(StopReason::User);
    }

    /// Whether the audio thread let go of the take.
    pub fn closed(&self) -> bool {
        self.reader.status.closed.load(Ordering::Acquire)
    }
}

impl Recorder {
    /// Starts a capture that a test reads itself. `ring_frames` sets how soon it overflows.
    pub(super) fn probe(
        &self,
        multitrack: bool,
        ring_frames: usize,
        params: &ParamStore,
        sample_rate: u32,
    ) -> CaptureProbe {
        let music = multitrack.then(|| Box::new(MusicPath::new(sample_rate, params)));
        let (tap, reader) = capture_pair(sample_rate, ring_frames, music);
        let mut control = self.control();
        while control.retired.pop().is_ok() {}
        assert!(control.outgoing.push(tap).is_ok(), "too many captures");
        CaptureProbe { reader }
    }
}

#[cfg(test)]
#[path = "recorder_tests.rs"]
mod tests;
