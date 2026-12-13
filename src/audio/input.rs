//! Per-deck live input capture: lock-free SPSC transport, same-device fan-out and stream health.
//!
//! Each deck owns an SPSC ring and an `InputBus`. Capture streams are opened only for decks whose
//! source is `LIVE`; when both decks point at the same endpoint, one stream fans the resampled
//! frames into both rings so WASAPI/CoreAudio never sees a duplicate capture open.

use rtrb::{Consumer, Producer, RingBuffer};
use rune::{
    AudioInputConfig, AudioInputDevice, AudioInputState, AudioInputStream, list_audio_input_devices,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::track::ENGINE_RATE;

pub const MAX_INPUT_BLOCK_FRAMES: usize = 4_096;
pub const INPUT_RING_SAMPLES: usize = ENGINE_RATE as usize * 2 * 4; // 4 seconds stereo

const ORDER: Ordering = Ordering::Relaxed;

#[derive(Default)]
pub struct InputStats {
    underruns: AtomicU64,
    overruns: AtomicU64,
}

impl InputStats {
    pub fn underruns(&self) -> u64 {
        self.underruns.load(ORDER)
    }

    pub fn overruns(&self) -> u64 {
        self.overruns.load(ORDER)
    }

    fn record_underrun(&self) {
        self.underruns.fetch_add(1, ORDER);
    }

    fn record_overrun(&self) {
        self.overruns.fetch_add(1, ORDER);
    }
}

/// A stereo live-input ring drained by the render callback at block boundaries.
pub struct InputBus {
    consumer: Consumer<f32>,
    stats: Arc<InputStats>,
    buffer: Box<[f32]>,
    frames: usize,
}

impl InputBus {
    pub fn new(consumer: Consumer<f32>, stats: Arc<InputStats>) -> Self {
        Self {
            consumer,
            stats,
            buffer: vec![0.0; MAX_INPUT_BLOCK_FRAMES * 2].into_boxed_slice(),
            frames: 0,
        }
    }

    /// Drains up to `frames` stereo frames. Missing samples are clean silence.
    ///
    /// A deck in FILE mode passes `enabled = false` so stale capture frames are discarded rather
    /// than replayed when it switches back to LIVE.
    pub fn read_block(&mut self, frames: usize, enabled: bool) {
        self.frames = frames.min(MAX_INPUT_BLOCK_FRAMES);
        let needed = self.frames * 2;
        self.buffer[..needed].fill(0.0);

        if !enabled {
            while self.consumer.pop().is_ok() {}
            return;
        }

        let mut read = 0;
        while read < needed {
            match self.consumer.pop() {
                Ok(sample) => {
                    self.buffer[read] = sample;
                    read += 1;
                }
                Err(_) => break,
            }
        }
        if read < needed {
            self.stats.record_underrun();
        }
    }

    #[inline]
    pub fn frame(&self, index: usize) -> [f32; 2] {
        if index >= self.frames {
            return [0.0, 0.0];
        }
        let offset = index * 2;
        [self.buffer[offset], self.buffer[offset + 1]]
    }
}

struct FeedState {
    producer: Producer<f32>,
    stats: Arc<InputStats>,
    phase: f32,
    last: [f32; 2],
    primed: bool,
    seen_reset: u64,
}

#[inline]
fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

#[inline]
fn pack_stream_format(sample_rate: u32, channels: u16) -> u64 {
    ((u64::from(sample_rate)) << 16) | u64::from(channels)
}

#[inline]
fn unpack_stream_format(packed: u64) -> Option<(u32, u16)> {
    if packed == 0 {
        return None;
    }
    let sample_rate = (packed >> 16) as u32;
    let channels = (packed & 0xFFFF) as u16;
    if sample_rate == 0 || channels == 0 {
        return None;
    }
    Some((sample_rate, channels))
}

impl FeedState {
    fn push_samples(&mut self, samples: &[f32], source_rate: u32, channels: u16) {
        let channels = usize::from(channels.max(1));
        if samples.len() < channels {
            return;
        }
        let frame_count = samples.len() / channels;
        let step = source_rate as f32 / ENGINE_RATE as f32;

        for frame in 0..frame_count {
            let offset = frame * channels;
            let left = sanitize_sample(samples[offset]);
            let right = if channels > 1 {
                sanitize_sample(samples[offset + 1])
            } else {
                left
            };

            if !self.primed {
                self.last = [left, right];
                self.primed = true;
            }

            let mut overrun = false;
            while self.phase < 1.0 {
                let l = self.last[0] + (left - self.last[0]) * self.phase;
                let r = self.last[1] + (right - self.last[1]) * self.phase;
                if self.producer.slots() < 2 {
                    self.stats.record_overrun();
                    overrun = true;
                    break;
                }
                let _ = self.producer.push(l);
                let _ = self.producer.push(r);
                self.phase += step;
            }
            if overrun {
                // Keep phase non-negative after an overrun so subsequent frames never extrapolate.
                self.phase = 0.0;
                self.primed = false;
            } else {
                self.phase -= 1.0;
                self.last = [left, right];
            }
        }
    }

    fn reset_resampler(&mut self) {
        self.phase = 0.0;
        self.last = [0.0, 0.0];
        self.primed = false;
    }
}

struct LiveStream {
    stream: AudioInputStream,
    decks: Vec<usize>,
    id: String,
    name: String,
}

#[derive(Default)]
struct CaptureSignature {
    deck_ids: Vec<(usize, String)>,
}

impl CaptureSignature {
    fn same_as(&self, other: &Self) -> bool {
        self.deck_ids == other.deck_ids
    }
}

pub struct LiveInputController {
    feeds: [Arc<Mutex<FeedState>>; 2],
    feed_formats: [Arc<AtomicU64>; 2],
    feed_resets: [Arc<AtomicU64>; 2],
    stats: [Arc<InputStats>; 2],
    devices: Vec<AudioInputDevice>,
    desired: [Option<String>; 2],
    live: [bool; 2],
    streams: Vec<LiveStream>,
    applied: Option<CaptureSignature>,
    status: [String; 2],
}

impl LiveInputController {
    pub fn new(producers: [Producer<f32>; 2], stats: [Arc<InputStats>; 2]) -> Self {
        let [producer_a, producer_b] = producers;
        let [stats_a, stats_b] = stats;
        let feeds = [
            Arc::new(Mutex::new(FeedState {
                producer: producer_a,
                stats: stats_a.clone(),
                phase: 0.0,
                last: [0.0, 0.0],
                primed: false,
                seen_reset: 0,
            })),
            Arc::new(Mutex::new(FeedState {
                producer: producer_b,
                stats: stats_b.clone(),
                phase: 0.0,
                last: [0.0, 0.0],
                primed: false,
                seen_reset: 0,
            })),
        ];
        Self {
            feeds,
            feed_formats: [Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0))],
            feed_resets: [Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0))],
            stats: [stats_a, stats_b],
            devices: list_audio_input_devices(),
            desired: [None, None],
            live: [false, false],
            streams: Vec::new(),
            applied: None,
            status: ["Input off".to_owned(), "Input off".to_owned()],
        }
    }

    pub fn devices(&self) -> &[AudioInputDevice] {
        &self.devices
    }

    pub fn refresh_devices(&mut self) {
        self.devices = list_audio_input_devices();
        self.applied = None;
    }

    pub fn set_device(&mut self, deck: usize, name: Option<String>) {
        if deck < 2 && self.desired[deck] != name {
            self.desired[deck] = name;
            self.applied = None;
        }
    }

    pub fn device(&self, deck: usize) -> Option<&str> {
        self.desired.get(deck).and_then(Option::as_deref)
    }

    pub fn set_live(&mut self, deck: usize, live: bool) {
        if deck < 2 {
            if self.live[deck] == live {
                return;
            }
            self.live[deck] = live;
            self.applied = None;
            if !live {
                self.status[deck] = "Input off".to_owned();
            }
        }
    }

    pub fn status(&self, deck: usize) -> &str {
        self.status.get(deck).map_or("Input off", String::as_str)
    }

    pub fn stats(&self, deck: usize) -> Option<Arc<InputStats>> {
        self.stats.get(deck).cloned()
    }

    /// Opens exactly one stream per physical endpoint. Decks sharing an endpoint fan out from the
    /// same capture callback into their independent rings.
    pub fn sync(&mut self) {
        let mut groups: Vec<(String, String, Vec<usize>, bool)> = Vec::new();
        let mut signature = CaptureSignature::default();

        for deck in 0..2 {
            if !self.live[deck] {
                self.status[deck] = "Input off".to_owned();
                continue;
            }
            let Some((id, name, fallback)) = self.resolve(deck) else {
                self.status[deck] = "No audio input devices".to_owned();
                continue;
            };
            signature.deck_ids.push((deck, id.clone()));
            if let Some((_, _, decks, _)) = groups.iter_mut().find(|group| group.0 == id) {
                decks.push(deck);
            } else {
                groups.push((id, name, vec![deck], fallback));
            }
        }

        if self
            .applied
            .as_ref()
            .is_some_and(|applied| applied.same_as(&signature))
        {
            return;
        }

        self.streams.clear();
        for deck in 0..2 {
            self.feed_formats[deck].store(0, Ordering::Release);
            self.feed_resets[deck].fetch_add(1, Ordering::Release);
        }

        for (id, name, decks, fallback) in groups {
            let deck_count = decks.len();
            let stream_id = id.clone();
            let callback_feeds = decks
                .iter()
                .map(|&deck| {
                    (
                        self.feeds[deck].clone(),
                        self.feed_formats[deck].clone(),
                        self.feed_resets[deck].clone(),
                    )
                })
                .collect::<Vec<_>>();
            let config = AudioInputConfig::new(ENGINE_RATE, 2)
                .device_id(id)
                .buffer_duration(Duration::from_millis(80))
                .on_samples(move |samples| {
                    for (feed, format_atomic, reset_atomic) in &callback_feeds {
                        let Some((source_rate, channels)) =
                            unpack_stream_format(format_atomic.load(Ordering::Acquire))
                        else {
                            continue;
                        };
                        let Ok(mut feed) = feed.try_lock() else {
                            continue;
                        };
                        let reset_gen = reset_atomic.load(Ordering::Acquire);
                        if feed.seen_reset != reset_gen {
                            feed.reset_resampler();
                            feed.seen_reset = reset_gen;
                        }
                        feed.push_samples(samples, source_rate, channels);
                    }
                });

            match AudioInputStream::open(config) {
                Ok(stream) => {
                    let packed = pack_stream_format(stream.sample_rate(), stream.channels());
                    for &deck in &decks {
                        self.feed_resets[deck].fetch_add(1, Ordering::Release);
                        self.feed_formats[deck].store(packed, Ordering::Release);
                        self.status[deck] = status_for(&name, deck_count, fallback);
                    }
                    self.streams.push(LiveStream {
                        stream,
                        decks,
                        id: stream_id,
                        name,
                    });
                }
                Err(error) => {
                    for deck in decks {
                        self.status[deck] = format!("Input error: {error}");
                    }
                }
            }
        }

        self.applied = Some(signature);
    }

    fn resolve(&self, deck: usize) -> Option<(String, String, bool)> {
        let requested = self.desired.get(deck).cloned().flatten();
        if let Some(name) = requested.as_deref()
            && let Some(device) = self
                .devices
                .iter()
                .find(|device| device.name() == name || device.id() == name)
        {
            return Some((device.id.clone(), device.name.clone(), false));
        }
        self.devices
            .iter()
            .find(|device| device.is_default())
            .or_else(|| self.devices.first())
            .map(|device| (device.id.clone(), device.name.clone(), requested.is_some()))
    }

    /// Reports streams that stopped or lost their device. The affected deck is taken out of LIVE
    /// mode; a separate stream for the other deck remains untouched.
    pub fn poll(&mut self) -> [Option<String>; 2] {
        let mut messages = [None, None];
        let mut dead = Vec::new();
        for (index, live) in self.streams.iter().enumerate() {
            if live.stream.is_running() {
                continue;
            }
            let status = match live.stream.state() {
                AudioInputState::Stopped => "Input stopped".to_owned(),
                AudioInputState::DeviceLost(reason) => format!("Input lost: {reason}"),
                AudioInputState::Running => continue,
                _ => "Input unavailable".to_owned(),
            };
            dead.push((index, status));
        }

        for (index, status) in dead.into_iter().rev() {
            let stream = self.streams.remove(index);
            for deck in stream.decks {
                self.live[deck] = false;
                self.status[deck] = status.clone();
                messages[deck] = Some(status.clone());
                eprintln!(
                    "slktr input: Deck {} {} ({})",
                    deck + 1,
                    status,
                    stream.name
                );
            }
        }

        if messages.iter().any(Option::is_some) {
            // Remember the remaining healthy groups so the next 30 Hz sync does not tear down
            // and reopen the deck that is still capturing.
            let mut applied = CaptureSignature::default();
            for stream in &self.streams {
                for &deck in &stream.decks {
                    if self.live[deck] {
                        applied.deck_ids.push((deck, stream.id.clone()));
                    }
                }
            }
            applied.deck_ids.sort();
            self.applied = Some(applied);
        }
        messages
    }

    pub fn disable_all(&mut self) {
        self.live = [false, false];
        self.streams.clear();
        self.applied = None;
        self.status = ["Input off".to_owned(), "Input off".to_owned()];
    }
}

fn status_for(name: &str, deck_count: usize, fallback: bool) -> String {
    let suffix = if fallback { " (fallback)" } else { "" };
    if deck_count > 1 {
        format!("Input: {name} (shared){suffix}")
    } else {
        format!("Input: {name}{suffix}")
    }
}

/// Creates the SPSC ring shared by one capture callback and one deck's render path.
pub fn input_ring() -> (Producer<f32>, Consumer<f32>) {
    RingBuffer::new(INPUT_RING_SAMPLES)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_feed(capacity: usize) -> (FeedState, Consumer<f32>, Arc<InputStats>) {
        let (producer, consumer) = RingBuffer::new(capacity);
        let stats = Arc::new(InputStats::default());
        let feed = FeedState {
            producer,
            stats: stats.clone(),
            phase: 0.0,
            last: [0.0, 0.0],
            primed: false,
            seen_reset: 0,
        };
        (feed, consumer, stats)
    }

    #[test]
    fn feed_sanitizes_non_finite_samples() {
        let (mut feed, mut consumer, _) = test_feed(64);
        feed.push_samples(
            &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.5, 0.25, 0.5],
            ENGINE_RATE,
            2,
        );
        let mut out = Vec::new();
        while let Ok(sample) = consumer.pop() {
            assert!(sample.is_finite(), "non-finite sample leaked: {sample}");
            out.push(sample);
        }
        assert_eq!(out, vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.5]);
    }

    #[test]
    fn feed_overrun_keeps_phase_non_negative() {
        // Tiny ring (4 samples = 2 stereo frames) forces immediate overrun.
        let (mut feed, mut consumer, stats) = test_feed(4);
        let input = vec![0.25f32; 32];
        feed.push_samples(&input, ENGINE_RATE, 2);
        assert!(stats.overruns() > 0);
        assert!(
            feed.phase >= 0.0,
            "phase must stay non-negative after overrun, got {}",
            feed.phase
        );
        // Drain and verify next push produces clean bounded frames.
        while consumer.pop().is_ok() {}
        feed.push_samples(&[0.5, -0.5, 0.5, -0.5], ENGINE_RATE, 2);
        while let Ok(sample) = consumer.pop() {
            assert!(sample.is_finite() && sample.abs() <= 0.5 + 1.0e-6);
        }
    }

    #[test]
    fn input_bus_drains_and_records_underrun_when_enabled() {
        let (mut producer, consumer) = RingBuffer::new(32);
        let stats = Arc::new(InputStats::default());
        let mut bus = InputBus::new(consumer, stats.clone());
        let _ = producer.push(0.25);
        let _ = producer.push(-0.25);

        bus.read_block(2, true);
        assert_eq!(bus.frame(0), [0.25, -0.25]);
        assert_eq!(bus.frame(1), [0.0, 0.0]);
        assert_eq!(stats.underruns(), 1);

        // Disabled mode discards queued samples without recording underruns.
        let _ = producer.push(0.9);
        let _ = producer.push(0.9);
        bus.read_block(2, false);
        assert_eq!(bus.frame(0), [0.0, 0.0]);
        assert_eq!(stats.underruns(), 1);
    }
}
