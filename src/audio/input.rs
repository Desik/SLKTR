//! Live input capture, lock-free SPSC transport, source summing and input statistics.
//!
//! The capture callback converts to stereo and resamples to 48 kHz, then pushes interleaved f32
//! samples into an `rtrb` SPSC ring. The render callback drains that ring once per block and fills
//! missing frames with silence, so an underrun cannot produce NaN or a click.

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
///
/// Deck summing, crossfading and routing happen in the engine after each deck's isolator.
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
    pub fn read_block(&mut self, frames: usize, enabled: bool) {
        self.frames = frames.min(MAX_INPUT_BLOCK_FRAMES);
        let needed = self.frames * 2;
        self.buffer[..needed].fill(0.0);

        // Always drain stale samples when disabled, but do not feed them to the graph.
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

    /// Returns one raw stereo live-input frame. Gain and routing are applied in the engine.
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

pub struct InputController {
    feed: Arc<Mutex<FeedState>>,
    stream: Option<AudioInputStream>,
    devices: Vec<AudioInputDevice>,
    selected: Option<String>,
    status: String,
}

impl InputController {
    pub fn new(producer: Producer<f32>, stats: Arc<InputStats>) -> Self {
        let devices = list_audio_input_devices();
        let selected = devices
            .iter()
            .find(|device| device.is_default)
            .or_else(|| devices.first())
            .map(|device| device.id.clone());
        let status = if devices.is_empty() {
            "No audio input devices".to_owned()
        } else {
            "Input off".to_owned()
        };
        Self {
            feed: Arc::new(Mutex::new(FeedState {
                producer,
                stats,
                source_rate: ENGINE_RATE,
                channels: 2,
                phase: 0.0,
                last: [0.0, 0.0],
                primed: false,
            })),
            stream: None,
            devices,
            selected,
            status,
        }
    }

    pub fn refresh_devices(&mut self) {
        self.devices = list_audio_input_devices();
        if !self
            .devices
            .iter()
            .any(|device| Some(&device.id) == self.selected.as_ref())
        {
            self.selected = self
                .devices
                .iter()
                .find(|device| device.is_default)
                .or_else(|| self.devices.first())
                .map(|device| device.id.clone());
        }
        if self.devices.is_empty() && self.stream.is_none() {
            self.status = "No audio input devices".to_owned();
        }
    }

    pub fn devices(&self) -> &[AudioInputDevice] {
        &self.devices
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn select(&mut self, id: Option<String>) {
        self.selected = id;
    }

    pub fn enable(&mut self) -> Result<(), String> {
        self.stream = None;
        self.refresh_devices();
        let Some(selected) = self.selected.clone() else {
            self.status = "No audio input device selected".to_owned();
            return Err(self.status.clone());
        };
        let name = self
            .devices
            .iter()
            .find(|device| device.id == selected)
            .map(|device| device.name.clone())
            .unwrap_or_else(|| selected.clone());

        let feed = self.feed.clone();
        let config = AudioInputConfig::new(ENGINE_RATE, 2)
            .device_id(selected.clone())
            .buffer_duration(Duration::from_millis(80))
            .on_samples(move |samples| {
                let mut feed = feed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                feed.push_samples(samples);
            });

        match AudioInputStream::open(config) {
            Ok(stream) => {
                {
                    let mut feed = self
                        .feed
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    feed.source_rate = stream.sample_rate();
                    feed.channels = stream.channels();
                    feed.reset_resampler();
                }
                self.stream = Some(stream);
                self.status = format!("Input: {name}");
                Ok(())
            }
            Err(error) => {
                self.status = format!("Input error: {error}");
                Err(self.status.clone())
            }
        }
    }

    pub fn disable(&mut self) {
        self.stream = None;
        self.status = "Input off".to_owned();
        if let Ok(mut feed) = self.feed.lock() {
            feed.reset_resampler();
        }
    }

    pub fn status(&mut self) -> String {
        if let Some(stream) = &self.stream
            && !stream.is_running()
        {
            self.status = match stream.state() {
                AudioInputState::Running => self.status.clone(),
                AudioInputState::Stopped => "Input stopped".to_owned(),
                AudioInputState::DeviceLost(reason) => format!("Input lost: {reason}"),
                _ => "Input unavailable".to_owned(),
            };
        }
        self.status.clone()
    }

    pub fn stats(&self) -> Arc<InputStats> {
        self.feed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stats
            .clone()
    }
}

/// Creates the SPSC ring shared by the capture callback and the render callback.
pub fn input_ring() -> (Producer<f32>, Consumer<f32>) {
    RingBuffer::new(INPUT_RING_SAMPLES)
}
