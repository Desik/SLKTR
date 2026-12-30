//! Native multi-channel capture through `cpal`.
//!
//! One hardware stream feeds up to [`CAPTURE_SLOTS`] slots, each from its own [`ChannelPair`]. The
//! callback owns every ring producer it writes to: producers arrive through a bounded command ring
//! and go back through a bounded retire ring, so the callback never locks, allocates or frees.
//!
//! LIVE, THRU and Mic slots feed their `InputBus` through [`FeedState`]. DVS slots get the raw pair
//! at the device's own sample rate in a separate ring, because anything that bends time or tone
//! would read as record movement.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use rtrb::{Consumer, Producer, PushError, RingBuffer};
use slktr_core::audio::routing::{ChannelPair, StreamErrorKind};
use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

use super::input::{CAPTURE_SLOTS, FeedState, InputDeviceInfo};

/// Length of each raw DVS ring at the capture device's native rate.
const DVS_RING_MS: usize = 250;
const COMMAND_SLOTS: usize = 32;
/// Holds every command in flight plus every attached slot, so teardown can hand all of them back.
const RETIRE_SLOTS: usize = COMMAND_SLOTS + CAPTURE_SLOTS;
const MAX_COMMANDS_PER_BLOCK: usize = 8;
/// Larger host buffers are processed in slices of this many frames.
const SCRATCH_FRAMES: usize = 1_024;
/// ALSA plug devices advertise thousands of channels that do not exist.
const MAX_LISTED_CHANNELS: u16 = 32;

/// Native format of an open capture stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CaptureFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

/// Whether a device with `channels` inputs can feed `pair`. A mono device feeds both sides of 1/2.
pub(crate) const fn pair_available(pair: ChannelPair, channels: u16) -> bool {
    pair.fits(channels) || (channels == 1 && pair.first == 0)
}

/// Stream errors, stored by the error callback and collected by the control side.
#[derive(Default)]
pub(crate) struct StreamHealth {
    fatal: AtomicU8,
    xrun_count: AtomicU64,
    realtime_denied: AtomicBool,
    device_changed: AtomicBool,
}

impl StreamHealth {
    /// Atomics only: runs inside the `cpal` error callback. The first fatal error stands.
    pub(crate) fn record(&self, kind: StreamErrorKind) {
        match kind {
            StreamErrorKind::None => {}
            StreamErrorKind::Xrun => {
                self.xrun_count.fetch_add(1, Ordering::Release);
            }
            StreamErrorKind::RealtimeDenied => self.realtime_denied.store(true, Ordering::Release),
            StreamErrorKind::DeviceChanged => self.device_changed.store(true, Ordering::Release),
            StreamErrorKind::DeviceNotAvailable
            | StreamErrorKind::StreamInvalidated
            | StreamErrorKind::Backend => {
                let _ =
                    self.fatal
                        .compare_exchange(0, kind as u8, Ordering::AcqRel, Ordering::Acquire);
            }
        }
    }

    /// The error that ended the stream, if any.
    pub(crate) fn fatal(&self) -> Option<StreamErrorKind> {
        let kind = StreamErrorKind::from_u8(self.fatal.load(Ordering::Acquire));
        kind.is_fatal().then_some(kind)
    }

    pub(crate) fn xrun_count(&self) -> u64 {
        self.xrun_count.load(Ordering::Acquire)
    }

    pub(crate) fn take_realtime_denied(&self) -> bool {
        self.realtime_denied.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn take_device_changed(&self) -> bool {
        self.device_changed.swap(false, Ordering::AcqRel)
    }
}

/// Maps a `cpal` error onto the kinds the recovery policy knows. Anything unknown is fatal.
pub(crate) fn classify_error(kind: cpal::ErrorKind) -> StreamErrorKind {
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

#[derive(Default)]
struct DvsRingStats {
    dropped_frames: AtomicU64,
    discontinuity: AtomicBool,
}

/// Callback half of a raw DVS ring.
pub(crate) struct DvsFeed {
    producer: Producer<f32>,
    stats: Arc<DvsRingStats>,
}

/// Decoder half of a raw DVS ring: interleaved stereo at the capture device's own rate.
pub struct DvsCapture {
    consumer: Consumer<f32>,
    stats: Arc<DvsRingStats>,
    sample_rate: u32,
}

#[allow(dead_code)] // Read by the DVS decoder.
impl DvsCapture {
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn available_frames(&self) -> usize {
        self.consumer.slots() / 2
    }

    /// Fills `out` with as many whole stereo frames as are waiting and returns that frame count.
    pub fn read(&mut self, out: &mut [f32]) -> usize {
        let frames = (out.len() / 2).min(self.available_frames());
        let popped = out
            .get_mut(..frames * 2)
            .is_some_and(|block| self.consumer.pop_entire_slice(block).is_ok());
        if popped { frames } else { 0 }
    }

    /// Frames lost because the decoder did not keep up.
    pub fn dropped_frames(&self) -> u64 {
        self.stats.dropped_frames.load(Ordering::Relaxed)
    }

    /// True once after samples went missing, from a full ring or a hardware overrun.
    pub fn take_discontinuity(&self) -> bool {
        self.stats.discontinuity.swap(false, Ordering::AcqRel)
    }

    /// True once the capture side has let go of this ring.
    pub fn is_abandoned(&self) -> bool {
        self.consumer.is_abandoned()
    }
}

/// Creates a raw stereo ring for one DVS deck at the capture device's native rate.
pub(crate) fn dvs_ring(sample_rate: u32) -> (DvsFeed, DvsCapture) {
    let frames = (sample_rate as usize * DVS_RING_MS / 1_000).max(1);
    let (producer, consumer) = RingBuffer::new(frames * 2);
    let stats = Arc::new(DvsRingStats::default());
    (
        DvsFeed {
            producer,
            stats: stats.clone(),
        },
        DvsCapture {
            consumer,
            stats,
            sample_rate,
        },
    )
}

/// Where a slot's extracted stereo pair goes.
pub(crate) enum CaptureSink {
    Bus(FeedState),
    Dvs(DvsFeed),
}

impl CaptureSink {
    /// Decides whether this callback block may be written at all.
    fn begin_block(&mut self, frames: usize, xrun: bool) -> bool {
        match self {
            Self::Bus(feed) => feed.is_current(),
            Self::Dvs(feed) => {
                let fits = feed.producer.slots() / 2 >= frames;
                if !fits {
                    feed.stats
                        .dropped_frames
                        .fetch_add(frames as u64, Ordering::Relaxed);
                }
                if xrun || !fits {
                    feed.stats.discontinuity.store(true, Ordering::Release);
                }
                fits
            }
        }
    }

    fn push(&mut self, stereo: &[f32], sample_rate: u32) {
        match self {
            Self::Bus(feed) => feed.push_samples(stereo, sample_rate, 2),
            Self::Dvs(feed) => {
                // `begin_block` made sure the whole callback block fits.
                let _ = feed.producer.push_entire_slice(stereo);
            }
        }
    }
}

/// Sent from the control side to the capture callback.
pub(crate) enum CaptureCommand {
    /// Feeds `sink` from `pair`. A sink already in the slot is retired.
    Attach {
        slot: usize,
        pair: ChannelPair,
        sink: CaptureSink,
    },
    Detach {
        slot: usize,
    },
}

/// A sink on its way back to the control side, to be reused or freed there.
pub(crate) struct RetiredCaptureResource {
    pub slot: usize,
    pub sink: CaptureSink,
}

struct AttachedSlot {
    pair: ChannelPair,
    sink: CaptureSink,
}

/// Everything the capture callback owns.
pub(crate) struct CaptureProcessor {
    format: CaptureFormat,
    slots: [Option<AttachedSlot>; CAPTURE_SLOTS],
    scratch: [f32; SCRATCH_FRAMES * 2],
    seen_xruns: u64,
    health: Arc<StreamHealth>,
    commands: Consumer<CaptureCommand>,
    /// Dropped last: once this end is gone, the control side frees everything they shared.
    retired: Producer<RetiredCaptureResource>,
}

/// Control half of one capture stream.
pub(crate) struct CaptureControl {
    pub format: CaptureFormat,
    pub health: Arc<StreamHealth>,
    commands: Producer<CaptureCommand>,
    retired: Consumer<RetiredCaptureResource>,
}

impl CaptureControl {
    /// Queues a command. A full ring hands the command back instead of waiting.
    #[allow(clippy::result_large_err)] // The caller must get the ring producer back.
    pub(crate) fn send(&mut self, command: CaptureCommand) -> Result<(), CaptureCommand> {
        self.commands
            .push(command)
            .map_err(|PushError::Full(command)| command)
    }

    pub(crate) fn take_retired(&mut self) -> Option<RetiredCaptureResource> {
        self.retired.pop().ok()
    }

    /// True once the callback is gone and everything it held has been collected.
    pub(crate) fn is_finished(&self) -> bool {
        self.retired.is_abandoned() && self.retired.is_empty()
    }
}

impl CaptureProcessor {
    pub(crate) fn new(format: CaptureFormat) -> (Self, CaptureControl) {
        let health = Arc::new(StreamHealth::default());
        let (command_tx, command_rx) = RingBuffer::new(COMMAND_SLOTS);
        let (retire_tx, retire_rx) = RingBuffer::new(RETIRE_SLOTS);
        (
            Self {
                format,
                slots: std::array::from_fn(|_| None),
                scratch: [0.0; SCRATCH_FRAMES * 2],
                seen_xruns: 0,
                health: health.clone(),
                commands: command_rx,
                retired: retire_tx,
            },
            CaptureControl {
                format,
                health,
                commands: command_tx,
                retired: retire_rx,
            },
        )
    }

    fn apply_commands(&mut self) {
        for _ in 0..MAX_COMMANDS_PER_BLOCK {
            // Each command retires at most one sink. Without room for it, the command waits.
            if self.retired.is_full() {
                return;
            }
            let Ok(command) = self.commands.pop() else {
                return;
            };
            let (slot, next) = match command {
                CaptureCommand::Attach { slot, pair, sink } => {
                    (slot, Some(AttachedSlot { pair, sink }))
                }
                CaptureCommand::Detach { slot } => (slot, None),
            };
            let previous = match self.slots.get_mut(slot) {
                Some(current) => std::mem::replace(current, next),
                None => next,
            };
            if let Some(AttachedSlot { sink, .. }) = previous {
                let _ = self.retired.push(RetiredCaptureResource { slot, sink });
            }
        }
    }
}

impl Drop for CaptureProcessor {
    /// The backend drops its callback on its own thread, so hand every ring back first.
    fn drop(&mut self) {
        for (slot, attached) in self.slots.iter_mut().enumerate() {
            if let Some(AttachedSlot { sink, .. }) = attached.take() {
                let _ = self.retired.push(RetiredCaptureResource { slot, sink });
            }
        }
        while let Ok(command) = self.commands.pop() {
            if let CaptureCommand::Attach { slot, sink, .. } = command {
                let _ = self.retired.push(RetiredCaptureResource { slot, sink });
            }
        }
    }
}

#[inline]
fn finite_sample<T>(frame: &[T], channel: usize) -> f32
where
    T: Sample,
    f32: FromSample<T>,
{
    let sample = frame
        .get(channel)
        .map_or(0.0, |sample| sample.to_sample::<f32>());
    if sample.is_finite() { sample } else { 0.0 }
}

/// The whole capture callback, free of hardware so tests can drive it. `data` holds interleaved
/// frames in the stream's native format; a trailing partial frame is ignored.
pub(crate) fn process_capture_block<T>(processor: &mut CaptureProcessor, data: &[T])
where
    T: Sample,
    f32: FromSample<T>,
{
    processor.apply_commands();
    let channels = usize::from(processor.format.channels);
    if channels == 0 {
        return;
    }
    let frames = data.len() / channels;
    let xruns = processor.health.xrun_count();
    let xrun = xruns != processor.seen_xruns;
    processor.seen_xruns = xruns;

    for attached in processor.slots.iter_mut().flatten() {
        if !attached.sink.begin_block(frames, xrun) {
            continue;
        }
        let left = usize::from(attached.pair.first);
        let right = if channels == 1 { left } else { left + 1 };
        for block in data.chunks(SCRATCH_FRAMES * channels) {
            let mut used = 0;
            for (frame, stereo) in block
                .chunks_exact(channels)
                .zip(processor.scratch.as_chunks_mut::<2>().0)
            {
                stereo[0] = finite_sample(frame, left);
                stereo[1] = finite_sample(frame, right);
                used += 2;
            }
            if let Some(stereo) = processor.scratch.get(..used) {
                attached.sink.push(stereo, processor.format.sample_rate);
            }
        }
    }
}

/// What the control side asks a capture host to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CaptureRequest {
    pub device_id: String,
    /// Channels needed by every slot that will share the stream.
    pub min_channels: u16,
    /// Used only when the device does not name a rate of its own.
    pub engine_rate: u32,
}

/// A running capture stream. Dropping `stream` stops it and returns every ring through `control`.
pub(crate) struct OpenCapture {
    pub stream: Box<dyn Any + Send>,
    pub control: CaptureControl,
}

/// Lists active capture endpoints, default first and then alphabetically.
#[cfg_attr(test, allow(dead_code))] // Tests never touch real hardware.
pub(crate) fn list_input_devices() -> Vec<InputDeviceInfo> {
    let host = cpal::default_host();
    let default_id = host
        .default_input_device()
        .and_then(|device| device.id().ok());
    let Ok(endpoints) = host.input_devices() else {
        return Vec::new();
    };
    let mut devices: Vec<InputDeviceInfo> = endpoints
        .filter_map(|device| {
            let id = device.id().ok()?;
            let config = device.default_input_config().ok()?;
            let most_channels = device
                .supported_input_configs()
                .ok()
                .and_then(|ranges| ranges.map(|range| range.channels()).max())
                .unwrap_or(0)
                .min(MAX_LISTED_CHANNELS);
            let name = device
                .description()
                .map(|description| description.name().trim().to_owned())
                .ok()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| id.to_string());
            Some(InputDeviceInfo {
                name,
                is_default: default_id.as_ref() == Some(&id),
                id: Some(id.to_string()),
                channels: config.channels().max(most_channels),
                sample_rate: config.sample_rate(),
            })
        })
        .collect();
    devices.sort_by_cached_key(|device| {
        (
            !device.is_default,
            device.name.to_lowercase(),
            device.id.clone(),
        )
    });
    devices
}

fn is_supported_format(format: SampleFormat) -> bool {
    matches!(
        format,
        SampleFormat::F32 | SampleFormat::I32 | SampleFormat::I16 | SampleFormat::U16
    )
}

/// The device's own format when it has enough channels, otherwise the smallest format that does.
///
/// The device's own rate comes first, not the engine's. Windows offers every common rate and
/// converts it out of sight, which would blur timecode; the feed resamples to the engine rate.
fn select_input_config(
    device: &cpal::Device,
    min_channels: u16,
    engine_rate: u32,
) -> Result<(cpal::StreamConfig, SampleFormat), String> {
    let default = device
        .default_input_config()
        .map_err(|error| error.to_string());
    if let Ok(config) = &default
        && config.channels() >= min_channels
        && is_supported_format(config.sample_format())
    {
        return Ok((config.config(), config.sample_format()));
    }
    let native_rate = default
        .as_ref()
        .map_or(engine_rate, |config| config.sample_rate());
    device
        .supported_input_configs()
        .map_err(|error| error.to_string())?
        .filter(|range| {
            range.channels() >= min_channels
                && is_supported_format(range.sample_format())
                && range.min_sample_rate() <= range.max_sample_rate()
        })
        .map(|range| {
            let rate = native_rate.clamp(range.min_sample_rate(), range.max_sample_rate());
            let config = cpal::StreamConfig {
                channels: range.channels(),
                sample_rate: rate,
                buffer_size: cpal::BufferSize::Default,
            };
            (config, range.sample_format())
        })
        .min_by_key(|(config, _)| (config.channels, config.sample_rate.abs_diff(native_rate)))
        .ok_or_else(|| match default {
            Ok(_) => format!("no usable format with {min_channels} input channels"),
            Err(error) => error,
        })
}

/// Opens a device by ID. A stream built from the default device would end whenever the system
/// default moves, so the default is opened by its ID too.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn open_capture(request: &CaptureRequest) -> Result<OpenCapture, String> {
    let id: cpal::DeviceId = request
        .device_id
        .parse()
        .map_err(|error: cpal::Error| error.to_string())?;
    let device = cpal::default_host()
        .device_by_id(&id)
        .ok_or("the device is not connected")?;
    let (config, sample_format) =
        select_input_config(&device, request.min_channels, request.engine_rate)?;
    match sample_format {
        SampleFormat::F32 => build_stream::<f32>(&device, config),
        SampleFormat::I32 => build_stream::<i32>(&device, config),
        SampleFormat::I16 => build_stream::<i16>(&device, config),
        SampleFormat::U16 => build_stream::<u16>(&device, config),
        other => Err(format!("unsupported sample format {other}")),
    }
}

fn build_stream<T>(device: &cpal::Device, config: cpal::StreamConfig) -> Result<OpenCapture, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let (mut processor, control) = CaptureProcessor::new(CaptureFormat {
        sample_rate: config.sample_rate,
        channels: config.channels,
    });
    let health = control.health.clone();
    let block_health = control.health.clone();
    let stream = device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], info: &cpal::CallbackInfo| {
                if info.xrun() {
                    block_health.record(StreamErrorKind::Xrun);
                }
                process_capture_block(&mut processor, data);
            },
            move |error| health.record(classify_error(error.kind())),
            None,
        )
        .map_err(|error| error.to_string())?;
    stream.start().map_err(|error| error.to_string())?;
    Ok(OpenCapture {
        stream: Box::new(stream),
        control,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::input::{InputStats, input_ring};

    fn processor(sample_rate: u32, channels: u16) -> (CaptureProcessor, CaptureControl) {
        CaptureProcessor::new(CaptureFormat {
            sample_rate,
            channels,
        })
    }

    fn attach_dvs(control: &mut CaptureControl, slot: usize, pair: ChannelPair) -> DvsCapture {
        let (feed, capture) = dvs_ring(control.format.sample_rate);
        let sink = CaptureSink::Dvs(feed);
        let attach = CaptureCommand::Attach { slot, pair, sink };
        assert!(control.send(attach).is_ok());
        capture
    }

    fn read_all(capture: &mut DvsCapture) -> Vec<f32> {
        let mut out = vec![0.0; capture.available_frames() * 2];
        assert_eq!(capture.read(&mut out) * 2, out.len());
        out
    }

    #[test]
    fn shared_interface_feeds_slot_pairs_and_silences_bad_input() {
        // Every slot hears its own pair, bit for bit, in each supported sample format.
        {
            fn check<T>(level: impl Fn(usize) -> T)
            where
                T: Sample,
                f32: FromSample<T>,
            {
                let (mut processor, mut control) = processor(96_000, 6);
                let mut captures = [0, 1, 2]
                    .map(|slot| attach_dvs(&mut control, slot, ChannelPair::new(slot as u16 * 2)));
                // More frames than the scratch block holds, plus a torn frame at the end.
                let frames = SCRATCH_FRAMES + 7;
                let data: Vec<T> = (0..frames * 6 + 3).map(|index| level(index % 6)).collect();
                process_capture_block(&mut processor, &data);
                for (slot, capture) in captures.iter_mut().enumerate() {
                    let expected = [slot * 2, slot * 2 + 1].map(|ch| level(ch).to_sample::<f32>());
                    let heard = read_all(capture);
                    assert_eq!(heard.len(), frames * 2);
                    assert!(heard.as_chunks().0.iter().all(|frame| *frame == expected));
                    assert_eq!(capture.sample_rate(), 96_000, "never resampled");
                    assert!(!capture.take_discontinuity());
                }
            }
            check::<f32>(|channel| channel as f32 * 0.1 - 0.25);
            check::<i16>(|channel| channel as i16 * 4_000 - 9_000);
            check::<i32>(|channel| channel as i32 * 300_000_000 - 700_000_000);
            check::<u16>(|channel| channel as u16 * 9_000 + 1_000);
        }

        // Bad samples and channel layouts stay silent.
        {
            let (mut stereo, mut control) = processor(48_000, 2);
            let mut good = attach_dvs(&mut control, 0, ChannelPair::CH_1_2);
            let mut outside = attach_dvs(&mut control, 1, ChannelPair::new(u16::MAX));
            process_capture_block(
                &mut stereo,
                &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.5],
            );
            assert_eq!(read_all(&mut good), [0.0, 0.0, 0.0, 0.5]);
            assert_eq!(read_all(&mut outside), [0.0; 4]);

            let (mut mono, mut control) = processor(48_000, 1);
            let mut both = attach_dvs(&mut control, 0, ChannelPair::CH_1_2);
            process_capture_block(&mut mono, &[0.25_f32, -0.5]);
            assert_eq!(read_all(&mut both), [0.25, 0.25, -0.5, -0.5]);

            let (mut empty, _control) = processor(48_000, 0);
            process_capture_block(&mut empty, &[0.5_f32; 8]);
        }
    }

    #[test]
    fn input_rings_drop_whole_blocks_and_always_retire() {
        // Dvs ring wraps and drops whole blocks when full.
        {
            let (mut processor, mut control) = processor(8_000, 2); // 2,000-frame ring
            let mut capture = attach_dvs(&mut control, 0, ChannelPair::CH_1_2);
            let block = |start: usize| -> Vec<f32> {
                (start..start + 300)
                    .flat_map(|frame| [frame as f32, -(frame as f32)])
                    .collect()
            };
            for index in 0..20 {
                process_capture_block(&mut processor, &block(index * 300));
                assert_eq!(read_all(&mut capture), block(index * 300), "block {index}");
            }
            assert_eq!(
                capture.read(&mut [0.0; 64]),
                0,
                "an empty ring reads nothing"
            );

            for index in 0..7 {
                process_capture_block(&mut processor, &block(index * 300));
            }
            assert_eq!(capture.dropped_frames(), 300);
            assert!(capture.take_discontinuity());
            assert!(!capture.take_discontinuity());
            let kept: Vec<f32> = (0..6).flat_map(|index| block(index * 300)).collect();
            assert_eq!(read_all(&mut capture), kept, "no partial block is written");

            // The device lost samples itself: the next block carries the flag.
            control.health.record(StreamErrorKind::Xrun);
            process_capture_block(&mut processor, &block(0));
            assert!(capture.take_discontinuity());
            assert_eq!(capture.dropped_frames(), 300);
        }

        // Rings always return through the retire ring.
        {
            let (mut processor, mut control) = processor(48_000, 2);
            let first = attach_dvs(&mut control, 0, ChannelPair::CH_1_2);
            process_capture_block(&mut processor, &[0.1_f32; 8]);

            // A swap retires the ring it replaces; nothing is freed until the control side pops it.
            let second = attach_dvs(&mut control, 0, ChannelPair::CH_1_2);
            process_capture_block(&mut processor, &[0.2_f32; 8]);
            assert!(!first.is_abandoned());
            assert_eq!(control.take_retired().map(|retired| retired.slot), Some(0));
            assert!(first.is_abandoned());
            assert_eq!(second.available_frames(), 4);

            // With no room to retire, commands wait instead of dropping a ring in the callback.
            let mut captures = Vec::new();
            for _ in 0..RETIRE_SLOTS + 1 {
                captures.push(attach_dvs(&mut control, 0, ChannelPair::CH_1_2));
                process_capture_block(&mut processor, &[0.3_f32; 2]);
            }
            assert!(processor.retired.is_full());
            assert!(!second.is_abandoned() && captures.iter().all(|ring| !ring.is_abandoned()));
            while control.take_retired().is_some() {}
            process_capture_block(&mut processor, &[0.3_f32; 2]);
            while control.take_retired().is_some() {}

            // Teardown returns the attached ring and one whose command never ran.
            let (producer, consumer) = input_ring();
            let attach = CaptureCommand::Attach {
                slot: 2,
                pair: ChannelPair::CH_1_2,
                sink: CaptureSink::Bus(FeedState::new(producer, Arc::new(InputStats::default()))),
            };
            assert!(control.send(attach).is_ok());
            drop(processor);
            assert!(!control.is_finished());
            let slots: Vec<usize> =
                std::iter::from_fn(|| control.take_retired().map(|retired| retired.slot)).collect();
            assert_eq!(slots, [0, 2]);
            assert!(control.is_finished());
            assert!(consumer.is_abandoned());
        }
    }

    #[test]
    fn recoverable_errors_never_end_a_stream_or_hide_a_fatal_one() {
        let health = StreamHealth::default();
        health.record(StreamErrorKind::Xrun);
        for kind in [
            cpal::ErrorKind::RealtimeDenied,
            cpal::ErrorKind::DeviceChanged,
        ] {
            health.record(classify_error(kind));
        }
        assert_eq!(health.fatal(), None);
        assert_eq!(health.xrun_count(), 1);
        assert!(health.take_realtime_denied() && health.take_device_changed());

        health.record(classify_error(cpal::ErrorKind::DeviceNotAvailable));
        health.record(classify_error(cpal::ErrorKind::BackendError));
        health.record(StreamErrorKind::Xrun);
        assert_eq!(health.fatal(), Some(StreamErrorKind::DeviceNotAvailable));
    }
}
