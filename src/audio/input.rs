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
    source_rate: u32,
    channels: u16,
    phase: f32,
    last: [f32; 2],
    primed: bool,
}

impl FeedState {
    fn push_samples(&mut self, samples: &[f32]) {
        let channels = usize::from(self.channels.max(1));
        if samples.len() < channels {
            return;
        }
        let frame_count = samples.len() / channels;
        let step = self.source_rate as f32 / ENGINE_RATE as f32;

        for frame in 0..frame_count {
            let offset = frame * channels;
            let left = samples[offset];
            let right = if channels > 1 {
                samples[offset + 1]
            } else {
                left
            };

            if !self.primed {
                self.last = [left, right];
                self.primed = true;
            }

            while self.phase < 1.0 {
                let l = self.last[0] + (left - self.last[0]) * self.phase;
                let r = self.last[1] + (right - self.last[1]) * self.phase;
                if self.producer.slots() < 2 {
                    self.stats.record_overrun();
                    break;
                }
                let _ = self.producer.push(l);
                let _ = self.producer.push(r);
                self.phase += step;
            }
            self.phase -= 1.0;
            self.last = [left, right];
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
                source_rate: ENGINE_RATE,
                channels: 2,
                phase: 0.0,
                last: [0.0, 0.0],
                primed: false,
            })),
            Arc::new(Mutex::new(FeedState {
                producer: producer_b,
                stats: stats_b.clone(),
                source_rate: ENGINE_RATE,
                channels: 2,
                phase: 0.0,
                last: [0.0, 0.0],
                primed: false,
            })),
        ];
        Self {
            feeds,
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
        for feed in &self.feeds {
            feed.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .reset_resampler();
        }

        for (id, name, decks, fallback) in groups {
            let deck_count = decks.len();
            let stream_id = id.clone();
            let feeds = decks
                .iter()
                .map(|&deck| (deck, self.feeds[deck].clone()))
                .collect::<Vec<_>>();
            let callback_feeds = feeds.clone();
            let config = AudioInputConfig::new(ENGINE_RATE, 2)
                .device_id(id)
                .buffer_duration(Duration::from_millis(80))
                .on_samples(move |samples| {
                    for (_, feed) in &callback_feeds {
                        let mut feed = feed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        feed.push_samples(samples);
                    }
                });

            match AudioInputStream::open(config) {
                Ok(stream) => {
                    for (deck, feed) in feeds {
                        let mut feed = feed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        feed.source_rate = stream.sample_rate();
                        feed.channels = stream.channels();
                        feed.reset_resampler();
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
