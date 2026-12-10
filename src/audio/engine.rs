//! The real-time dub engine: four-way isolator, per-band echo/reverb sends, tape echo, reverb,
//! resonant filter, siren and a soft limiter.
//!
//! Control values cross the UI/audio boundary through atomics; only the immutable track is
//! swapped with `arc-swap`. The render callback never allocates.

use super::biquad::{Biquad, LinkwitzRiley, Smoothed};
use super::deck::Deck;
use super::demo;
use super::filter::{DubFilter, FilterMode, SendBandpass};
use super::input::{InputBus, InputController};
use super::master::LookaheadLimiter;
use super::meter::{MeterBus, MeterFrame};
use super::reverb::Reverb;
use super::sampler::{PAD_COUNT, SampleBank, Sampler};
use super::siren::{Siren, SirenWaveform};
use super::spring_reverb::SpringReverb;
use super::tape_echo::{TapeEcho, division_seconds};
use super::track::{ENGINE_RATE, Track};
use crate::params::{GAIN_MIN_DB, ParamId, ParamStore};
use arc_swap::{ArcSwap, ArcSwapOption};
use rune::{AudioOutput, AudioOutputSpec, AudioOutputState, SampleFormat};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const NO_SEEK: u64 = u64::MAX;
const BAND_COUNT: usize = 4;
const RECORD_MAX_SECONDS: usize = 180;
const KILL_SMOOTH_COEFF: f32 = 0.035; // ~4 ms to 99.9% at 48 kHz
const PUNCH_SMOOTH_COEFF: f32 = 0.02; // ~4 ms de-click ramp at 48 kHz
const ORDER: Ordering = Ordering::Relaxed;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    Sub = 0,
    Bass = 1,
    Mids = 2,
    Tops = 3,
}

impl Band {
    pub const ALL: [Band; BAND_COUNT] = [Band::Sub, Band::Bass, Band::Mids, Band::Tops];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        match self {
            Band::Sub => "SUB",
            Band::Bass => "BASS",
            Band::Mids => "MIDS",
            Band::Tops => "TOPS",
        }
    }
}

struct Recording {
    active: bool,
    overflow: bool,
    samples: Vec<f32>,
}

impl Recording {
    fn new() -> Self {
        Self {
            active: false,
            overflow: false,
            samples: Vec::new(),
        }
    }
}

pub struct Shared {
    pub params: Arc<ParamStore>,
    pub playing: AtomicBool,
    track_ended: AtomicBool,
    position: AtomicU64,
    seek: AtomicU64,
    track: ArcSwapOption<Track>,
    loading: AtomicBool,
    load_generation: AtomicU64,
    load_error: Mutex<Option<String>>,
    meters: MeterBus,
    samples: ArcSwap<SampleBank>,
    sample_generation: AtomicU64,
    sample_loading: [AtomicBool; PAD_COUNT],
    sample_error: Mutex<Option<String>>,
    triggers: [AtomicU64; PAD_COUNT],
    recording: Mutex<Recording>,
}

impl Shared {
    pub(crate) fn new(params: Arc<ParamStore>) -> Self {
        Self {
            params,
            playing: AtomicBool::new(false),
            track_ended: AtomicBool::new(false),
            position: AtomicU64::new(0),
            seek: AtomicU64::new(NO_SEEK),
            track: ArcSwapOption::empty(),
            loading: AtomicBool::new(false),
            load_generation: AtomicU64::new(0),
            load_error: Mutex::new(None),
            meters: MeterBus::new(),
            samples: ArcSwap::from_pointee(SampleBank::empty()),
            sample_generation: AtomicU64::new(0),
            sample_loading: std::array::from_fn(|_| AtomicBool::new(false)),
            sample_error: Mutex::new(None),
            triggers: std::array::from_fn(|_| AtomicU64::new(0)),
            recording: Mutex::new(Recording::new()),
        }
    }

    #[cfg(test)]
    pub(crate) fn set_track(&self, track: Track) {
        self.track.store(Some(Arc::new(track)));
        self.position.store(0, ORDER);
        self.seek.store(NO_SEEK, ORDER);
    }

    #[cfg(test)]
    pub(crate) fn set_playing(&self, playing: bool) {
        self.playing.store(playing, ORDER);
    }

    #[cfg(test)]
    pub(crate) fn position_frames(&self) -> u64 {
        self.position.load(ORDER)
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
        let mut slots = self.samples.load().slots.clone();
        slots[slot] = Some(Arc::new(track));
        self.samples.store(Arc::new(SampleBank { slots }));
        self.sample_generation.fetch_add(1, ORDER);
    }

    #[cfg(test)]
    pub(crate) fn trigger_sample_now(&self, slot: usize) {
        if slot < PAD_COUNT {
            self.triggers[slot].fetch_add(1, ORDER);
        }
    }
}

pub struct TrackSummary {
    pub name: String,
    pub duration: f64,
}

#[derive(Clone)]
pub struct Engine {
    shared: Arc<Shared>,
    output: AudioOutput,
    input: Arc<Mutex<InputController>>,
    device_note: String,
}

impl Engine {
    pub fn new(params: Arc<ParamStore>) -> Self {
        let shared = Arc::new(Shared::new(params));
        let callback_shared = shared.clone();
        let (input_producer, input_consumer) = super::input::input_ring();
        let input_stats = Arc::new(super::input::InputStats::default());
        let input = Arc::new(Mutex::new(InputController::new(
            input_producer,
            input_stats.clone(),
        )));
        let dsp = Arc::new(Mutex::new(Dsp::new(super::input::InputBus::new(
            input_consumer,
            input_stats,
        ))));
        let spec = AudioOutputSpec::new(SampleFormat::F32, ENGINE_RATE, 2)
            .target_latency(Duration::from_millis(12))
            .app_name("SLKTR")
            .stream_name("SLKTR dub engine")
            .on_render({
                let shared = callback_shared.clone();
                let dsp = dsp.clone();
                move |output, info| {
                    let channels = usize::from(info.channels());
                    let mut dsp = dsp.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    dsp.render(&shared, output, channels);
                    output.len() / channels.max(1)
                }
            });

        let (output, device_note) = match AudioOutput::open(spec) {
            Ok(output) => {
                output.play();
                (output, "Audio engine running".to_owned())
            }
            Err(error) => match AudioOutput::open_silent(
                AudioOutputSpec::new(SampleFormat::F32, ENGINE_RATE, 2)
                    .target_latency(Duration::from_millis(12))
                    .app_name("SLKTR")
                    .stream_name("SLKTR dub engine")
                    .on_render({
                        let shared = shared.clone();
                        let dsp = dsp.clone();
                        move |output, info| {
                            let channels = usize::from(info.channels());
                            let mut dsp =
                                dsp.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                            dsp.render(&shared, output, channels);
                            output.len() / channels.max(1)
                        }
                    }),
            ) {
                Ok(output) => {
                    output.play();
                    (output, format!("Silent output: {error}"))
                }
                Err(fallback_error) => {
                    // The app still opens so the UI can explain the problem. The silent output
                    // keeps callback timing available.
                    let output = AudioOutput::open_silent(
                        AudioOutputSpec::new(SampleFormat::F32, ENGINE_RATE, 2)
                            .on_render(|output, _| output.len() / 2),
                    )
                    .expect("the silent audio sink is always available");
                    (output, format!("Audio unavailable: {fallback_error}"))
                }
            },
        };

        let engine = Self {
            shared,
            output,
            input,
            device_note,
        };
        let _ = engine.load_demo();
        eprintln!("slktr audio: {}", engine.device_note);
        engine
    }

    pub fn load_demo(&self) -> Result<TrackSummary, String> {
        let track = demo::make()?;
        let summary = TrackSummary {
            name: track.name().to_owned(),
            duration: track.duration(),
        };
        self.shared.position.store(0, ORDER);
        self.shared.seek.store(0, ORDER);
        self.shared.track_ended.store(false, ORDER);
        self.shared.track.store(Some(Arc::new(track)));
        self.shared.load_generation.fetch_add(1, ORDER);
        Ok(summary)
    }

    pub fn load_track(&self, path: impl AsRef<std::path::Path>) -> Result<TrackSummary, String> {
        let track = Track::from_file(path)?;
        let summary = TrackSummary {
            name: track.name().to_owned(),
            duration: track.duration(),
        };
        self.shared.position.store(0, ORDER);
        self.shared.seek.store(0, ORDER);
        self.shared.playing.store(true, ORDER);
        self.shared.track_ended.store(false, ORDER);
        self.shared.track.store(Some(Arc::new(track)));
        self.shared.load_generation.fetch_add(1, ORDER);
        Ok(summary)
    }

    /// Decodes a file on a worker thread and publishes it through the existing `ArcSwap`.
    pub fn load_track_async(&self, path: std::path::PathBuf) -> Result<(), String> {
        if self.shared.loading.swap(true, ORDER) {
            return Err("a track is already loading".to_owned());
        }
        *self
            .shared
            .load_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            match Track::from_file(&path) {
                Ok(track) => {
                    shared.position.store(0, ORDER);
                    shared.seek.store(0, ORDER);
                    shared.playing.store(true, ORDER);
                    shared.track_ended.store(false, ORDER);
                    shared.track.store(Some(Arc::new(track)));
                    shared.load_generation.fetch_add(1, ORDER);
                }
                Err(error) => {
                    *shared
                        .load_error
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(error);
                }
            }
            shared.loading.store(false, ORDER);
        });
        Ok(())
    }

    pub fn is_loading(&self) -> bool {
        self.shared.loading.load(ORDER)
    }

    pub fn load_generation(&self) -> u64 {
        self.shared.load_generation.load(ORDER)
    }

    pub fn take_load_error(&self) -> Option<String> {
        self.shared
            .load_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    pub fn seek_seconds(&self, seconds: f64) {
        let duration = self.duration_seconds();
        if duration <= 0.0 {
            return;
        }
        let seconds = seconds.clamp(0.0, duration);
        let frame = (seconds * f64::from(ENGINE_RATE)).round() as u64;
        self.shared.track_ended.store(false, ORDER);
        self.shared.seek.store(frame, ORDER);
    }

    pub fn input_devices(&self) -> Vec<rune::AudioInputDevice> {
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .devices()
            .to_vec()
    }

    pub fn input_selected_id(&self) -> Option<String> {
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .selected_id()
            .map(str::to_owned)
    }

    pub fn select_input_device(&self, id: Option<String>) {
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .select(id);
    }

    pub fn enable_input(&self) -> Result<(), String> {
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .enable()
    }

    pub fn disable_input(&self) {
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .disable();
    }

    pub fn input_status(&self) -> String {
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .status()
    }

    pub fn input_stats(&self) -> (u64, u64) {
        let stats = self
            .input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .stats();
        (stats.underruns(), stats.overruns())
    }

    pub fn play(&self) {
        self.shared.track_ended.store(false, ORDER);
        if self.position_seconds() + 0.01 >= self.duration_seconds()
            && self.duration_seconds() > 0.0
        {
            self.shared.seek.store(0, ORDER);
        }
        self.shared.playing.store(true, ORDER);
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, ORDER);
    }

    pub fn toggle_play(&self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(ORDER)
    }

    pub fn take_track_ended(&self) -> bool {
        self.shared.track_ended.swap(false, ORDER)
    }

    pub fn seek_fraction(&self, fraction: f32) {
        let duration = self.duration_seconds();
        if duration <= 0.0 {
            return;
        }
        let seconds = (fraction.clamp(0.0, 1.0) as f64) * duration;
        let frame = (seconds * f64::from(ENGINE_RATE)).round() as u64;
        self.shared.track_ended.store(false, ORDER);
        self.shared.seek.store(frame, ORDER);
    }

    pub fn position_seconds(&self) -> f64 {
        self.shared.position.load(ORDER) as f64 / f64::from(ENGINE_RATE)
    }

    pub fn duration_seconds(&self) -> f64 {
        self.shared
            .track
            .load()
            .as_ref()
            .map_or(0.0, |track| track.duration())
    }

    pub fn track_name(&self) -> String {
        self.shared.track.load().as_ref().map_or_else(
            || "No track loaded".to_owned(),
            |track| track.name().to_owned(),
        )
    }

    /// Decodes a sample on a worker thread and publishes it into the target pad.
    pub fn load_sample_async(&self, slot: usize, path: std::path::PathBuf) -> Result<(), String> {
        if slot >= PAD_COUNT {
            return Err("sample slot out of range".into());
        }
        if self.shared.sample_loading[slot].swap(true, ORDER) {
            return Err("this pad is already loading".into());
        }
        *self
            .shared
            .sample_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            match Track::from_file(&path) {
                Ok(track) => {
                    let mut slots = shared.samples.load().slots.clone();
                    slots[slot] = Some(Arc::new(track));
                    shared.samples.store(Arc::new(SampleBank { slots }));
                    shared.sample_generation.fetch_add(1, ORDER);
                }
                Err(error) => {
                    *shared
                        .sample_error
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(error);
                }
            }
            shared.sample_loading[slot].store(false, ORDER);
        });
        Ok(())
    }

    pub fn clear_sample(&self, slot: usize) -> Result<(), String> {
        if slot >= PAD_COUNT {
            return Err("sample slot out of range".into());
        }
        if self.shared.sample_loading[slot].load(ORDER) {
            return Err("wait for the pad to finish loading".into());
        }
        let mut slots = self.shared.samples.load().slots.clone();
        if slots[slot].take().is_none() {
            return Ok(());
        }
        self.shared.samples.store(Arc::new(SampleBank { slots }));
        self.shared.sample_generation.fetch_add(1, ORDER);
        Ok(())
    }

    pub fn sample_names(&self) -> [String; PAD_COUNT] {
        let bank = self.shared.samples.load();
        std::array::from_fn(|slot| {
            bank.slots[slot]
                .as_ref()
                .map_or_else(String::new, |track| track.name().to_owned())
        })
    }

    pub fn sample_loading_slots(&self) -> [bool; PAD_COUNT] {
        std::array::from_fn(|slot| self.shared.sample_loading[slot].load(ORDER))
    }

    pub fn sample_generation(&self) -> u64 {
        self.shared.sample_generation.load(ORDER)
    }

    pub fn take_sample_error(&self) -> Option<String> {
        self.shared
            .sample_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    pub fn trigger_sample(&self, slot: usize) {
        if slot < PAD_COUNT {
            self.shared.triggers[slot].fetch_add(1, ORDER);
        }
    }

    pub fn start_recording(&self) -> Result<(), String> {
        let mut recording = self
            .shared
            .recording
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        recording.samples.clear();
        recording
            .samples
            .reserve(RECORD_MAX_SECONDS * ENGINE_RATE as usize * 2);
        recording.active = true;
        recording.overflow = false;
        Ok(())
    }

    pub fn stop_recording(&self) -> (Vec<f32>, bool) {
        let mut recording = self
            .shared
            .recording
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        recording.active = false;
        (std::mem::take(&mut recording.samples), recording.overflow)
    }

    pub fn recording_seconds(&self) -> f64 {
        let recording = self
            .shared
            .recording
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        recording.samples.len() as f64 / 2.0 / f64::from(ENGINE_RATE)
    }

    pub fn is_recording(&self) -> bool {
        self.shared
            .recording
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .active
    }

    pub fn save_recording(
        path: impl AsRef<std::path::Path>,
        samples: &[f32],
    ) -> Result<(), String> {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: ENGINE_RATE,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer =
            hound::WavWriter::create(path, spec).map_err(|error| format!("{error}"))?;
        for sample in samples {
            writer
                .write_sample(*sample)
                .map_err(|error| format!("{error}"))?;
        }
        writer.finalize().map_err(|error| format!("{error}"))
    }

    pub fn output_status(&self) -> String {
        match self.output.state() {
            AudioOutputState::DeviceLost(reason) => {
                self.shared.playing.store(false, ORDER);
                format!("Audio device lost: {reason}")
            }
            AudioOutputState::Ended => {
                self.shared.playing.store(false, ORDER);
                "Audio ended".to_owned()
            }
            _ => self.device_note.clone(),
        }
    }

    pub fn meters(&self) -> MeterFrame {
        self.shared.meters.take()
    }

    pub fn clear_clip(&self) {
        self.shared.meters.clear_clip();
    }

    /// Closes output, input, and any recording cleanly.
    pub fn shutdown(&self) {
        self.close();
    }

    fn close(&self) {
        self.shared.playing.store(false, ORDER);
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .disable();

        let samples = {
            let mut recording = self
                .shared
                .recording
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if recording.active {
                recording.active = false;
                Some(std::mem::take(&mut recording.samples))
            } else {
                None
            }
        };
        if let Some(samples) = samples
            && !samples.is_empty()
        {
            let dir = crate::preset::config_dir();
            match write_recovery_wav(&samples, &dir) {
                Ok(path) => eprintln!("slktr audio: recovered recording to {}", path.display()),
                Err(error) => eprintln!("slktr audio: could not recover recording: {error}"),
            }
        }
        self.output.finish();
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}

fn write_recovery_wav(
    samples: &[f32],
    dir: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let path = dir.join(format!("recovery-{stamp}-{}.wav", std::process::id()));
    Engine::save_recording(&path, samples)?;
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
    sub_hz: f32,
    bass_hz: f32,
    mid_hz: f32,
}

impl Crossover {
    pub(crate) fn new() -> Self {
        let sample_rate = ENGINE_RATE as f32;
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
            sub_hz: 90.0,
            bass_hz: 300.0,
            mid_hz: 3_000.0,
        };
        crossover.set_frequencies(90.0, 300.0, 3_000.0);
        crossover
    }

    /// Updates the crossover coefficients without resetting filter state.
    ///
    /// The internal frequencies are ordered so an out-of-range modulation cannot invert the
    /// crossover tree. Coefficient updates happen at render-block boundaries.
    pub(crate) fn set_frequencies(&mut self, sub_hz: f32, bass_hz: f32, mid_hz: f32) {
        let sub = sub_hz.clamp(20.0, 1_000.0);
        let bass = bass_hz.clamp(sub * 1.2, 5_000.0);
        let mid = mid_hz.clamp(bass * 1.2, 12_000.0);
        if (sub - self.sub_hz).abs() < 0.01
            && (bass - self.bass_hz).abs() < 0.01
            && (mid - self.mid_hz).abs() < 0.01
        {
            return;
        }
        self.sub_hz = sub;
        self.bass_hz = bass;
        self.mid_hz = mid;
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

pub(crate) struct Dsp {
    crossovers: [Crossover; 2],
    deck: Deck,
    input_bus: InputBus,
    deck_gain: Smoothed,
    input_gain: Smoothed,
    gains: [Smoothed; BAND_COUNT],
    kill_gains: [Smoothed; BAND_COUNT],
    echo_sends: [Smoothed; BAND_COUNT],
    reverb_sends: [Smoothed; BAND_COUNT],
    echo: TapeEcho,
    reverb: Reverb,
    spring: SpringReverb,
    reverb_type: Smoothed,
    dub_filter_music: DubFilter,
    dub_filter_master: DubFilter,
    filter_routing: Smoothed,
    echo_send: Smoothed,
    reverb_send: Smoothed,
    echo_punch: Smoothed,
    reverb_punch: Smoothed,
    echo_punch_bp: SendBandpass,
    reverb_punch_bp: SendBandpass,
    master: Smoothed,
    limiter: LookaheadLimiter,
    siren: Siren,
    siren_dry: Smoothed,
    siren_echo: Smoothed,
    siren_reverb: Smoothed,
    sampler: Sampler,
    sampler_crossovers: [Crossover; 2],
    sampler_routing: Smoothed,
}

impl Dsp {
    pub(crate) fn new(input_bus: InputBus) -> Self {
        let mut dsp = Self {
            crossovers: [Crossover::new(), Crossover::new()],
            deck: Deck::new(),
            input_bus,
            deck_gain: Smoothed::with_coeff(1.0, 0.002),
            input_gain: Smoothed::with_coeff(1.0, 0.002),
            gains: std::array::from_fn(|_| Smoothed::with_coeff(1.0, 0.002)),
            kill_gains: std::array::from_fn(|_| Smoothed::with_coeff(1.0, KILL_SMOOTH_COEFF)),
            echo_sends: std::array::from_fn(|_| Smoothed::with_coeff(0.0, 0.002)),
            reverb_sends: std::array::from_fn(|_| Smoothed::with_coeff(0.0, 0.002)),
            echo: TapeEcho::new(ENGINE_RATE as f32),
            reverb: Reverb::new(ENGINE_RATE as f32),
            spring: SpringReverb::new(ENGINE_RATE as f32),
            reverb_type: Smoothed::with_coeff(0.0, 0.001),
            dub_filter_music: DubFilter::new(ENGINE_RATE as f32),
            dub_filter_master: DubFilter::new(ENGINE_RATE as f32),
            filter_routing: Smoothed::with_coeff(0.0, 0.002),
            echo_send: Smoothed::with_coeff(1.0, 0.002),
            reverb_send: Smoothed::with_coeff(1.0, 0.002),
            echo_punch: Smoothed::with_coeff(0.0, PUNCH_SMOOTH_COEFF),
            reverb_punch: Smoothed::with_coeff(0.0, PUNCH_SMOOTH_COEFF),
            echo_punch_bp: SendBandpass::new(ENGINE_RATE as f32),
            reverb_punch_bp: SendBandpass::new(ENGINE_RATE as f32),
            master: Smoothed::with_coeff(1.0, 0.002),
            limiter: LookaheadLimiter::new(ENGINE_RATE),
            siren: Siren::new(ENGINE_RATE as f32),
            siren_dry: Smoothed::with_coeff(1.0, 0.002),
            siren_echo: Smoothed::with_coeff(0.3, 0.002),
            siren_reverb: Smoothed::with_coeff(0.0, 0.002),
            sampler: Sampler::new(ENGINE_RATE as f32),
            sampler_crossovers: [Crossover::new(), Crossover::new()],
            sampler_routing: Smoothed::with_coeff(0.0, 0.002),
        };
        dsp.echo.set_time(0.321);
        dsp.echo.set_feedback(0.55);
        dsp.echo.set_tone(0.55);
        dsp.echo.set_modulation(0.18);
        dsp.reverb.set_size(0.62);
        dsp.reverb.set_damping(0.42);
        dsp
    }

    pub(crate) fn render(&mut self, shared: &Shared, output: &mut [f32], channels: usize) {
        let frames = output.len() / channels.max(1);
        let params = shared.params.as_ref();
        let playing = shared.playing.load(ORDER);
        let looping = params.get_bool(ParamId::DECK_LOOP);
        let looping_ab = params.get_bool(ParamId::DECK_LOOP_AB);
        let track_guard = shared.track.load();
        let track = track_guard.as_ref();
        let seek = shared.seek.swap(NO_SEEK, ORDER);
        if seek != NO_SEEK {
            self.deck
                .set_position(seek.min(track.map_or(0, |track| track.frames().saturating_sub(1))));
        }
        let loop_start = (params.get(ParamId::DECK_LOOP_START_SECONDS) * ENGINE_RATE as f32) as f64;
        let loop_end = (params.get(ParamId::DECK_LOOP_END_SECONDS) * ENGINE_RATE as f32) as f64;
        let loop_range = (looping_ab
            && loop_end > loop_start
            && loop_start >= 0.0
            && track.is_some_and(|track| loop_end <= track.frames() as f64))
        .then_some(loop_start..loop_end);

        let input_enabled = params.get_bool(ParamId::INPUT_ENABLED);
        self.input_bus.read_block(frames, input_enabled);
        self.deck.set_pitch_percent(params.get(ParamId::DECK_PITCH));
        self.deck_gain
            .set(db_to_gain(params.get(ParamId::DECK_GAIN)));
        self.input_gain
            .set(db_to_gain(params.get(ParamId::INPUT_GAIN)));

        let crossover_sub = params.get(ParamId::CROSSOVER_SUB_HZ);
        let crossover_bass = params.get(ParamId::CROSSOVER_BASS_HZ);
        let crossover_mid = params.get(ParamId::CROSSOVER_MID_HZ);
        for crossover in &mut self.crossovers {
            crossover.set_frequencies(crossover_sub, crossover_bass, crossover_mid);
        }
        for crossover in &mut self.sampler_crossovers {
            crossover.set_frequencies(crossover_sub, crossover_bass, crossover_mid);
        }

        let echo_sync = params.get_bool(ParamId::ECHO_SYNC);
        let echo_time = if echo_sync {
            division_seconds(
                params.get(ParamId::TEMPO_BPM),
                params.get_choice(ParamId::ECHO_DIVISION),
            )
        } else {
            params.get(ParamId::ECHO_TIME_MS) / 1_000.0
        };
        let echo_feedback = params.get(ParamId::ECHO_FEEDBACK);
        let echo_tone = params.get(ParamId::ECHO_TONE);
        let echo_modulation = params.get(ParamId::ECHO_MODULATION);
        let echo_return = params.get(ParamId::ECHO_RETURN);
        let echo_send = params.get(ParamId::ECHO_SEND);
        let echo_punch = params.get_bool(ParamId::ECHO_PUNCH);
        let echo_punch_hz = params.get(ParamId::ECHO_SEND_BANDPASS_HZ);
        let echo_punch_q = params.get(ParamId::ECHO_SEND_BANDPASS_Q);
        let reverb_size = params.get(ParamId::REVERB_DECAY);
        let reverb_damping = params.get(ParamId::REVERB_DAMPING);
        let reverb_tone = params.get(ParamId::REVERB_TONE);
        let reverb_return = params.get(ParamId::REVERB_RETURN);
        let reverb_send = params.get(ParamId::REVERB_SEND);
        let reverb_punch = params.get_bool(ParamId::REVERB_PUNCH);
        let reverb_punch_hz = params.get(ParamId::REVERB_SEND_BANDPASS_HZ);
        let reverb_punch_q = params.get(ParamId::REVERB_SEND_BANDPASS_Q);
        let reverb_type = params.get_choice(ParamId::REVERB_TYPE);
        let filter_cutoff = params.get(ParamId::FILTER_CUTOFF_HZ);
        let filter_resonance = params.get(ParamId::FILTER_RESONANCE);
        let filter_mode = FilterMode::from_choice(params.get_choice(ParamId::FILTER_MODE));
        let filter_enabled = params.get_bool(ParamId::FILTER_ENABLED);
        let filter_routing = params.get_choice(ParamId::DUB_FILTER_ROUTING);
        let siren_on = params.get_bool(ParamId::SIREN_TRIGGER);
        let siren_waveform = SirenWaveform::from_choice(params.get_choice(ParamId::SIREN_WAVEFORM));
        let siren_pitch = params.get(ParamId::SIREN_PITCH_HZ);
        let siren_rate = params.get(ParamId::SIREN_RATE_HZ);
        let siren_depth = params.get(ParamId::SIREN_DEPTH);
        let siren_dry = params.get(ParamId::SIREN_DRY);
        let siren_echo_send = params.get(ParamId::SIREN_ECHO_SEND);
        let siren_reverb_send = params.get(ParamId::SIREN_REVERB_SEND);
        let master = db_to_gain(params.get(ParamId::MASTER_GAIN));
        let limiter_ceiling = db_to_gain(params.get(ParamId::LIMITER_CEILING)).clamp(0.01, 1.0);
        let sample_bank = shared.samples.load();
        let mut triggers = [0u64; PAD_COUNT];
        for (slot, trigger) in triggers.iter_mut().enumerate() {
            *trigger = shared.triggers[slot].load(ORDER);
        }
        let mut recorder = shared.recording.try_lock().ok();
        self.sampler.begin_block(&sample_bank, &triggers);

        self.echo.set_time(echo_time);
        self.echo.set_feedback(echo_feedback);
        self.echo.set_tone(echo_tone);
        self.echo.set_modulation(echo_modulation);
        self.reverb.set_size(reverb_size);
        self.reverb.set_damping(reverb_damping);
        self.spring.set_decay(reverb_size);
        self.spring.set_tone(reverb_tone);
        self.reverb_type
            .set(if reverb_type == 0 { 0.0 } else { 1.0 });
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
        self.filter_routing
            .set(if filter_routing == 0 { 0.0 } else { 1.0 });
        self.echo_send.set(echo_send);
        self.reverb_send.set(reverb_send);
        self.echo_punch.set(if echo_punch { 1.0 } else { 0.0 });
        self.reverb_punch.set(if reverb_punch { 1.0 } else { 0.0 });
        self.echo_punch_bp.set(echo_punch_hz, echo_punch_q);
        self.reverb_punch_bp.set(reverb_punch_hz, reverb_punch_q);
        self.siren.set_waveform(siren_waveform);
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
        for (band, id) in Band::ALL.into_iter().enumerate() {
            let gain_db = params.get(ParamId::BAND_GAIN[id.index()]);
            let gain = db_to_gain(gain_db);
            let killed = params.get_bool(ParamId::BAND_KILL[id.index()])
                || params.get_bool(ParamId::BAND_KILL_MOMENTARY[id.index()]);
            self.gains[band].set(gain);
            self.kill_gains[band].set(if killed { 0.0 } else { 1.0 });
            self.echo_sends[band].set(params.get(ParamId::BAND_ECHO_SEND[id.index()]));
            self.reverb_sends[band].set(params.get(ParamId::BAND_REVERB_SEND[id.index()]));
        }

        let mut peaks = [0.0f32; BAND_COUNT];
        let mut siren_peak = 0.0f32;
        let mut peak_l = 0.0f32;
        let mut peak_r = 0.0f32;
        let mut sum_sq_l = 0.0f64;
        let mut sum_sq_r = 0.0f64;
        let mut gain_reduction_db = 0.0f32;
        let mut clipped = false;
        let mut ended = false;

        for frame in 0..frames {
            let sample_output = self.sampler.next_frame();
            let sample_direct = sample_output.dry;
            let sample_split_left = self.sampler_crossovers[0].split(sample_direct[0]);
            let sample_split_right = self.sampler_crossovers[1].split(sample_direct[1]);

            let deck_gain = self.deck_gain.next();
            let input_gain = self.input_gain.next();
            let live = self.input_bus.frame(frame);
            let mut input = [live[0] * input_gain, live[1] * input_gain];

            if playing && let Some(track) = track {
                let past_loop_end = loop_range
                    .as_ref()
                    .is_some_and(|range| self.deck.position() >= range.end);
                if self.deck.at_or_past_end(track) || past_loop_end {
                    if let Some(range) = &loop_range {
                        self.deck.set_position(range.start as u64);
                    } else if looping {
                        self.deck.set_position(0);
                    } else {
                        ended = true;
                    }
                }
                if !ended {
                    let deck_sample = self.deck.next_sample(track);
                    input[0] += deck_sample[0] * deck_gain;
                    input[1] += deck_sample[1] * deck_gain;
                }
            }

            let split_left = self.crossovers[0].split(input[0]);
            let split_right = self.crossovers[1].split(input[1]);

            // Punch sends tap the post-crossover music sum before band gain and kills, so a
            // punched slice can still reach the FX while the dry bands are muted.
            let music_left = split_left.iter().sum::<f32>();
            let music_right = split_right.iter().sum::<f32>();

            let mut dry = [0.0f32; 2];
            let mut echo_input = [0.0f32; 2];
            let mut reverb_input = [0.0f32; 2];
            let mut sample_filtered = [0.0f32; 2];
            let mut sample_send_gate = 0.0f32;

            for band in 0..BAND_COUNT {
                let gain = self.gains[band].next();
                let kill_gain = self.kill_gains[band].next();
                let band_echo_send = self.echo_sends[band].next();
                let band_reverb_send = self.reverb_sends[band].next();
                let left = split_left[band] * gain * kill_gain;
                let right = split_right[band] * gain * kill_gain;

                dry[0] += left;
                dry[1] += right;
                echo_input[0] += left * band_echo_send;
                echo_input[1] += right * band_echo_send;
                reverb_input[0] += left * band_reverb_send;
                reverb_input[1] += right * band_reverb_send;

                sample_filtered[0] += sample_split_left[band] * gain * kill_gain;
                sample_filtered[1] += sample_split_right[band] * gain * kill_gain;
                sample_send_gate = sample_send_gate.max((gain * kill_gain).clamp(0.0, 1.0));

                peaks[band] = peaks[band].max(left.abs().max(right.abs()));
            }

            // Direct mode bypasses the isolator; through-kills routes the sample's dry signal
            // through the same band gains and kills. Its per-pad aux sends follow the isolator
            // gate so an all-band kill also clears the sample from the FX buses.
            let sampler_routing = self.sampler_routing.next();
            let sample_dry = [
                sample_direct[0] + (sample_filtered[0] - sample_direct[0]) * sampler_routing,
                sample_direct[1] + (sample_filtered[1] - sample_direct[1]) * sampler_routing,
            ];
            let sample_send_gate =
                1.0 - sampler_routing + sampler_routing * sample_send_gate.clamp(0.0, 1.0);
            dry[0] += sample_dry[0];
            dry[1] += sample_dry[1];
            echo_input[0] += sample_output.echo[0] * sample_send_gate;
            echo_input[1] += sample_output.echo[1] * sample_send_gate;
            reverb_input[0] += sample_output.reverb[0] * sample_send_gate;
            reverb_input[1] += sample_output.reverb[1] * sample_send_gate;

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
            let echo_punch_slice = self.echo_punch_bp.process([music_left, music_right]);
            let reverb_punch_slice = self.reverb_punch_bp.process([music_left, music_right]);
            let echo_send = self.echo_send.next();
            let reverb_send = self.reverb_send.next();
            echo_input[0] = (echo_input[0] + echo_punch_slice[0] * echo_punch_gain) * echo_send;
            echo_input[1] = (echo_input[1] + echo_punch_slice[1] * echo_punch_gain) * echo_send;
            reverb_input[0] =
                (reverb_input[0] + reverb_punch_slice[0] * reverb_punch_gain) * reverb_send;
            reverb_input[1] =
                (reverb_input[1] + reverb_punch_slice[1] * reverb_punch_gain) * reverb_send;

            let echo = self.echo.process(echo_input);
            let spring = self.spring.process(reverb_input);
            let room = self.reverb.process(reverb_input);
            let reverb_mix = self.reverb_type.next();
            let reverb = [
                spring[0] + (room[0] - spring[0]) * reverb_mix,
                spring[1] + (room[1] - spring[1]) * reverb_mix,
            ];
            let wet = [
                echo[0] * echo_return + reverb[0] * reverb_return,
                echo[1] * echo_return + reverb[1] * reverb_return,
            ];

            // Music-only filters the dry bus and adds the wet returns afterwards. Master filters
            // the full post-FX sum. Both paths run continuously and the output crossfades.
            let filtered_music = self.dub_filter_music.process(dry);
            let filtered_master = self
                .dub_filter_master
                .process([dry[0] + wet[0], dry[1] + wet[1]]);
            let routing = self.filter_routing.next();
            let left = filtered_music[0]
                + wet[0]
                + (filtered_master[0] - filtered_music[0] - wet[0]) * routing;
            let right = filtered_music[1]
                + wet[1]
                + (filtered_master[1] - filtered_music[1] - wet[1]) * routing;

            let master = self.master.next();
            let (left, right, reduction_db, limited) =
                self.limiter
                    .process(left * master, right * master, limiter_ceiling);
            peak_l = peak_l.max(left.abs());
            peak_r = peak_r.max(right.abs());
            sum_sq_l += f64::from(left) * f64::from(left);
            sum_sq_r += f64::from(right) * f64::from(right);
            gain_reduction_db = gain_reduction_db.max(reduction_db);
            clipped |= limited;

            if let Some(recording) = recorder.as_mut()
                && recording.active
            {
                if recording.samples.len() + 2 <= RECORD_MAX_SECONDS * ENGINE_RATE as usize * 2 {
                    recording.samples.push(left);
                    recording.samples.push(right);
                } else {
                    recording.active = false;
                    recording.overflow = true;
                }
            }

            match channels {
                0 => {}
                1 => output[frame] = (left + right) * 0.5,
                2 => {
                    output[frame * 2] = left;
                    output[frame * 2 + 1] = right;
                }
                _ => {
                    output[frame * channels] = left;
                    output[frame * channels + 1] = right;
                    for channel in 2..channels {
                        output[frame * channels + channel] = 0.0;
                    }
                }
            }
        }

        if ended {
            shared.playing.store(false, ORDER);
            shared.track_ended.store(true, ORDER);
        }
        shared.position.store(self.deck.position_frames(), ORDER);

        let frames = frames.max(1) as f64;
        shared.meters.publish(MeterFrame {
            bands: peaks,
            pads: self.sampler.take_peaks(),
            siren: siren_peak,
            peak_l,
            peak_r,
            rms_l: (sum_sq_l / frames).sqrt() as f32,
            rms_r: (sum_sq_r / frames).sqrt() as f32,
            gain_reduction_db,
            clipped,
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

    fn test_shared() -> Shared {
        Shared::new(Arc::new(ParamStore::new()))
    }

    fn test_dsp() -> Dsp {
        let (_producer, consumer) = crate::audio::input::input_ring();
        Dsp::new(InputBus::new(
            consumer,
            Arc::new(crate::audio::input::InputStats::default()),
        ))
    }

    #[test]
    fn renders_demo_audio_without_nan() {
        let shared = test_shared();
        let track = demo::make().unwrap();
        shared.track.store(Some(Arc::new(track)));
        shared.playing.store(true, ORDER);
        let mut dsp = test_dsp();
        let mut output = vec![0.0f32; 512 * 2];
        dsp.render(&shared, &mut output, 2);
        assert!(output.iter().any(|sample| sample.abs() > 0.0001));
        assert!(output.iter().all(|sample| sample.is_finite()));
        assert!(shared.position.load(ORDER) > 0);
        let meters = shared.meters.take();
        assert!(meters.bands.iter().any(|value| *value > 0.0));
    }

    #[test]
    fn transport_pause_keeps_fx_alive_but_stops_position() {
        let shared = test_shared();
        let track = demo::make().unwrap();
        shared.track.store(Some(Arc::new(track)));
        shared.playing.store(true, ORDER);
        let mut dsp = test_dsp();
        let mut output = vec![0.0f32; 256 * 2];
        dsp.render(&shared, &mut output, 2);
        let position = shared.position.load(ORDER);
        shared.playing.store(false, ORDER);
        dsp.render(&shared, &mut output, 2);
        assert_eq!(shared.position.load(ORDER), position);
    }

    #[test]
    fn kill_and_sends_are_safe_at_extremes() {
        let shared = test_shared();
        let track = demo::make().unwrap();
        shared.track.store(Some(Arc::new(track)));
        shared.playing.store(true, ORDER);
        for band in Band::ALL {
            shared.params.set(ParamId::BAND_GAIN[band.index()], 1.5);
            shared
                .params
                .set(ParamId::BAND_ECHO_SEND[band.index()], 1.0);
            shared
                .params
                .set(ParamId::BAND_REVERB_SEND[band.index()], 1.0);
        }
        shared.params.set(ParamId::ECHO_FEEDBACK, 1.05);
        shared.params.set(ParamId::FILTER_CUTOFF_HZ, 30.0);
        shared.params.set(ParamId::FILTER_RESONANCE, 12.0);
        shared.params.set_bool(ParamId::FILTER_ENABLED, true);
        let mut dsp = test_dsp();
        let mut output = vec![0.0f32; 4096 * 2];
        dsp.render(&shared, &mut output, 2);
        assert!(output.iter().all(|sample| sample.is_finite()));
        assert!(output.iter().all(|sample| sample.abs() <= 1.0));
    }

    #[test]
    fn triggered_sample_reaches_the_master() {
        let shared = test_shared();
        let sample = Track::from_pcm("blip", 48_000, 2, &[0.6, 0.6, 0.4, 0.4, 0.2, 0.2]).unwrap();
        shared.set_sample(0, sample);
        shared.trigger_sample_now(0);

        let mut dsp = test_dsp();
        let mut output = vec![0.0f32; 1_024];
        dsp.render(&shared, &mut output, 2);
        assert!(output.iter().any(|sample| sample.abs() > 0.0001));
    }

    #[test]
    fn recording_writes_a_valid_wav() {
        let shared = test_shared();
        let track = demo::make().unwrap();
        shared.track.store(Some(Arc::new(track)));
        shared.playing.store(true, ORDER);
        {
            let mut recording = shared.recording.lock().unwrap();
            recording.active = true;
        }

        let mut dsp = test_dsp();
        let mut output = vec![0.0f32; 1024 * 2];
        dsp.render(&shared, &mut output, 2);

        let samples = {
            let mut recording = shared.recording.lock().unwrap();
            recording.active = false;
            std::mem::take(&mut recording.samples)
        };
        assert_eq!(samples.len(), 1024 * 2);

        let path = std::env::temp_dir().join("slktr-recording-test.wav");
        Engine::save_recording(&path, &samples).unwrap();
        let clip = rune::AudioClip::from_file(&path).unwrap();
        assert_eq!(clip.channels(), 2);
        assert_eq!(clip.sample_rate(), ENGINE_RATE);
        assert_eq!(clip.total_frames(), 1024);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn interrupted_recording_is_recovered_as_a_valid_wav() {
        let dir = std::env::temp_dir().join(format!(
            "slktr-recovery-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        ));
        let samples = vec![0.25f32; 2_400 * 2];
        let path = write_recovery_wav(&samples, &dir).unwrap();
        let clip = rune::AudioClip::from_file(&path).unwrap();
        assert_eq!(clip.channels(), 2);
        assert_eq!(clip.sample_rate(), ENGINE_RATE);
        assert_eq!(clip.total_frames(), 2_400);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore = "requires a real audio output device"]
    fn real_output_advances_the_transport() {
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
}
