//! Master and headphone output device discovery and hot-swap.
//!
//! The pinned Rune revision exposes input-device listing but no output-device listing, so named
//! outputs are enumerated and opened through `cpal` while the existing Rune output remains the
//! System Default stereo path (including its silent/headless fallback). Both backends drive the
//! same `Shared` state and `Dsp` graph, so changing the output never resets parameters or
//! playheads.
//!
//! A dedicated phone route has two forms. `MainCh34` opens the main interface's stream with four
//! (or more) output channels and writes master to 1/2 and cue to 3/4 on one clock. A second
//! `Device` opens its own cpal stream and drains a lock-free stereo cue ring filled by the main
//! callback; the receiver's fill servo and linear resampler absorb clock drift and different
//! sample rates.

use super::engine::{CUE_ROUTE_MAIN_CH34, CUE_ROUTE_OFF, CUE_ROUTE_SEPARATE, Dsp, Shared};
use super::graph::{CueReceiver, cue_ring};
use super::track::ENGINE_RATE;
use crate::preset::PhonesOutput;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rtrb::Consumer;
use rune::{AudioOutput, AudioOutputSpec, AudioOutputState, SampleFormat};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ORDER: Ordering = Ordering::Relaxed;

type LostFlag = Arc<Mutex<Option<(StreamKey, String)>>>;

/// A physical or virtual output endpoint advertised by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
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

/// Lists active output endpoints, default first and then alphabetically.
///
/// `None` is the System Default selector; it is not returned in this list.
pub fn output_devices() -> Vec<OutputDevice> {
    let host = cpal::default_host();
    let default_name = host
        .default_output_device()
        .and_then(|device| device_name(&device));

    let mut devices = Vec::new();
    if let Ok(endpoints) = host.output_devices() {
        for endpoint in endpoints {
            let Some(name) = device_name(&endpoint) else {
                continue;
            };
            if name.is_empty()
                || devices
                    .iter()
                    .any(|device: &OutputDevice| device.name == name)
            {
                continue;
            }
            devices.push(OutputDevice {
                is_default: default_name.as_deref() == Some(name.as_str()),
                channels: output_channels(&endpoint),
                name,
            });
        }
    }

    if let Some(name) = default_name
        && !name.is_empty()
        && !devices.iter().any(|device| device.name == name)
    {
        devices.push(OutputDevice {
            name,
            is_default: true,
            channels: host
                .default_output_device()
                .map_or(0, |device| output_channels(&device)),
        });
    }

    sort_devices(&mut devices);
    devices
}

/// Lists endpoints that can be used as a separate PHONES OUT. The current main endpoint is
/// excluded because opening the same stereo endpoint twice is not portable: use Main Ch 3/4 for
/// an interface that exposes four or more outputs.
pub fn phones_output_devices(main_device: Option<&str>) -> Vec<OutputDevice> {
    let host = cpal::default_host();
    let excluded = main_device.map(str::to_owned).or_else(|| {
        host.default_output_device()
            .and_then(|device| device_name(&device))
    });
    let mut devices = output_devices();
    if let Some(excluded) = excluded {
        devices.retain(|device| device.name != excluded);
    }
    devices
}

/// Whether the current main endpoint can open four or more output channels at the engine rate.
pub fn supports_main_ch34(device_name: Option<&str>) -> bool {
    if rune::is_headless() {
        return false;
    }
    let Some(device) = resolve_endpoint(device_name) else {
        return false;
    };
    select_main_config(&device, 4).is_ok()
}

fn sort_devices(devices: &mut [OutputDevice]) {
    devices.sort_by(|left, right| {
        right
            .is_default
            .cmp(&left.is_default)
            .then_with(|| {
                left.name
                    .to_ascii_lowercase()
                    .cmp(&right.name.to_ascii_lowercase())
            })
            .then_with(|| left.name.cmp(&right.name))
    });
}

fn device_name(device: &cpal::Device) -> Option<String> {
    if let Ok(description) = device.description() {
        let name = description.name().trim().to_owned();
        if !name.is_empty() {
            return Some(name);
        }
    }
    let name = device.to_string();
    (!name.trim().is_empty()).then(|| name.trim().to_owned())
}

fn output_channels(device: &cpal::Device) -> u16 {
    device
        .supported_output_configs()
        .map(|configs| configs.map(|range| range.channels()).max().unwrap_or(0))
        .unwrap_or(0)
}

fn resolve_endpoint(name: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    match name {
        Some(name) => host
            .output_devices()
            .ok()?
            .find(|device| device_name(device).as_deref() == Some(name)),
        None => host.default_output_device(),
    }
}

/// Selects a stream configuration whose sample-rate range contains the engine rate. A four- or
/// higher-channel request prefers exactly four channels, then the smallest larger count.
fn select_main_config(
    device: &cpal::Device,
    min_channels: u16,
) -> Result<cpal::StreamConfig, String> {
    let mut best: Option<(u32, u16)> = None;
    let configs = device
        .supported_output_configs()
        .map_err(|error| format!("{error}"))?;
    for range in configs {
        let channels = range.channels();
        if channels < min_channels {
            continue;
        }
        if range.min_sample_rate() > ENGINE_RATE || range.max_sample_rate() < ENGINE_RATE {
            continue;
        }
        let score = u32::from(channels != min_channels) * 1_000 + u32::from(channels);
        if best.is_none_or(|(best_score, _)| score < best_score) {
            best = Some((score, channels));
        }
    }
    let Some((_, channels)) = best else {
        return Err(format!(
            "no {min_channels}-channel configuration at {ENGINE_RATE} Hz"
        ));
    };
    Ok(cpal::StreamConfig {
        channels,
        sample_rate: ENGINE_RATE,
        buffer_size: cpal::BufferSize::Default,
    })
}

/// Chooses the most convenient stereo-capable configuration for a secondary endpoint. Unlike the
/// main stream this may run at any rate; `CueReceiver` resamples from the engine rate.
fn select_phone_config(device: &cpal::Device) -> Result<(u16, u32), String> {
    let mut best: Option<(u64, u16, u32)> = None;
    let configs = device
        .supported_output_configs()
        .map_err(|error| format!("{error}"))?;
    for range in configs {
        let min = range.min_sample_rate();
        let max = range.max_sample_rate();
        if min > max {
            continue;
        }
        let channels = range.channels();
        if channels == 0 {
            continue;
        }
        let rate = ENGINE_RATE.clamp(min, max);
        let channel_penalty: u64 = match channels {
            2 => 0,
            value if value > 2 => 1,
            _ => 2,
        };
        let rate_penalty = u64::from(rate.abs_diff(ENGINE_RATE));
        let score = channel_penalty * 1_000_000_000 + rate_penalty;
        if best.is_none_or(|(best_score, _, _)| score < best_score) {
            best = Some((score, channels, rate));
        }
    }
    if let Some((_, channels, rate)) = best {
        return Ok((channels, rate));
    }
    let default = device
        .default_output_config()
        .map_err(|error| format!("{error}"))?;
    Ok((default.channels(), default.sample_rate()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamKey {
    Main(u64),
    Phones(u64),
}

// One sequence survives backend replacements. A phones-only switch must not
// invalidate the main stream's error mailbox (or vice versa).
#[derive(Default)]
struct Streams {
    last_issued: u64,
    main: Option<StreamKey>,
    phones: Option<StreamKey>,
}

impl Streams {
    fn issue(&mut self) -> u64 {
        self.last_issued = self
            .last_issued
            .checked_add(1)
            .expect("output generation exhausted");
        self.last_issued
    }

    fn revoke(&mut self, key: StreamKey) -> bool {
        let binding = match key {
            StreamKey::Main(_) => &mut self.main,
            StreamKey::Phones(_) => &mut self.phones,
        };
        binding.take_if(|current| *current == key).is_some()
    }
}

pub(crate) enum OutputFailure {
    MainLost(String),
    MainEnded,
    PhonesLost(String),
}

impl OutputFailure {
    pub fn pauses_transport(&self) -> bool {
        !matches!(self, Self::PhonesLost(_))
    }

    pub fn message(&self) -> String {
        match self {
            Self::MainLost(reason) => format!("Audio device lost: {reason}"),
            Self::MainEnded => "Audio ended".into(),
            Self::PhonesLost(reason) => reason.clone(),
        }
    }
}

enum Backend {
    Rune(AudioOutput),
    Cpal { _stream: cpal::Stream },
}

fn open_cpal_backend(
    key: StreamKey,
    shared: Arc<Shared>,
    dsp: Arc<Mutex<Dsp>>,
    endpoint: &cpal::Device,
    config: cpal::StreamConfig,
) -> Result<(Backend, LostFlag), String> {
    let channels = usize::from(config.channels);
    let lost = Arc::new(Mutex::new(None));
    let error_lost = lost.clone();
    let render_shared = shared;
    let render_dsp = dsp;
    let stream = endpoint
        .build_output_stream::<f32, _, _>(
            config,
            move |output: &mut [f32], _| {
                if let Ok(mut dsp) = render_dsp.try_lock() {
                    dsp.render(&render_shared, output, channels);
                } else {
                    output.fill(0.0);
                }
            },
            move |error| {
                let mut slot = error_lost
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if slot.is_none() {
                    *slot = Some((key, error.to_string()));
                }
            },
            None,
        )
        .map_err(|error| format!("{error}"))?;
    stream.play().map_err(|error| format!("{error}"))?;
    Ok((Backend::Cpal { _stream: stream }, lost))
}

fn open_phone_stream(
    key: StreamKey,
    endpoint: &cpal::Device,
    consumer: Consumer<f32>,
    channels: u16,
    sample_rate: u32,
) -> Result<(cpal::Stream, LostFlag), String> {
    let lost = Arc::new(Mutex::new(None));
    let error_lost = lost.clone();
    let channel_count = usize::from(channels);
    let mut receiver = CueReceiver::new(consumer, ENGINE_RATE, sample_rate);
    let stream = endpoint
        .build_output_stream::<f32, _, _>(
            cpal::StreamConfig {
                channels,
                sample_rate,
                buffer_size: cpal::BufferSize::Default,
            },
            move |output: &mut [f32], _| receiver.render(output, channel_count),
            move |error| {
                let mut slot = error_lost
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if slot.is_none() {
                    *slot = Some((key, error.to_string()));
                }
            },
            None,
        )
        .map_err(|error| format!("{error}"))?;
    stream.play().map_err(|error| format!("{error}"))?;
    Ok((stream, lost))
}

pub(crate) struct OutputController {
    streams: Streams,
    automatic_fallback: bool,
    backend: Option<Backend>,
    selected: Option<String>,
    endpoint_name: Option<String>,
    main_channels: u16,
    note: String,
    lost: Option<LostFlag>,
    phones_backend: Option<Backend>,
    phones_selected: PhonesOutput,
    phones_endpoint: Option<String>,
    phones_note: String,
    phones_lost: Option<LostFlag>,
    cue_route: Arc<AtomicU8>,
    cue_cmd_tx: Option<rtrb::Producer<Option<rtrb::Producer<f32>>>>,
    cue_retire_rx: Option<rtrb::Consumer<rtrb::Producer<f32>>>,
    dsp: Arc<Mutex<Dsp>>,
}

impl OutputController {
    /// Opens `device_name` (or System Default) and applies the requested phone route.
    ///
    /// A named main device that is missing or fails to open falls back to System Default with a
    /// clear note; the System Default path itself falls back to Rune's clocked silent sink. A
    /// failed dedicated phone route falls back to Off/Split while the main stream keeps playing.
    pub(crate) fn open(
        shared: Arc<Shared>,
        dsp: Arc<Mutex<Dsp>>,
        device_name: Option<String>,
        phones: PhonesOutput,
    ) -> Self {
        let mut controller = Self::closed(dsp);
        controller.reopen(shared, device_name, phones);
        controller
    }

    fn closed(dsp: Arc<Mutex<Dsp>>) -> Self {
        let (cue_route, cue_cmd_tx, cue_retire_rx) = {
            let mut guard = dsp.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let (tx, rx) = guard.take_cue_channels();
            (guard.cue_route_handle(), tx, rx)
        };
        Self {
            streams: Streams::default(),
            automatic_fallback: false,
            backend: None,
            selected: None,
            endpoint_name: None,
            main_channels: 0,
            note: String::new(),
            lost: None,
            phones_backend: None,
            phones_selected: PhonesOutput::Off,
            phones_endpoint: None,
            phones_note: "PHONES OFF / SPLIT".to_owned(),
            phones_lost: None,
            cue_route,
            cue_cmd_tx,
            cue_retire_rx,
            dsp,
        }
    }

    fn send_cue_producer(&mut self, producer: Option<rtrb::Producer<f32>>) {
        if let Some(rx) = self.cue_retire_rx.as_mut() {
            while rx.pop().is_ok() {}
        }
        if let Some(tx) = self.cue_cmd_tx.as_mut() {
            let _ = tx.push(producer);
        }
    }

    pub(crate) fn reopen(
        &mut self,
        shared: Arc<Shared>,
        device_name: Option<String>,
        phones: PhonesOutput,
    ) {
        self.stop();
        self.automatic_fallback = false;
        if phones == PhonesOutput::MainCh34 {
            // play() can invoke render before open_main returns.
            self.cue_route.store(CUE_ROUTE_MAIN_CH34, ORDER);
            match self.open_main(shared.clone(), device_name.clone(), true) {
                Ok(()) => {
                    self.phones_selected = PhonesOutput::MainCh34;
                    self.phones_note = "PHONES OUT MAIN CH 3/4".to_owned();
                    self.note = main_note(&self.selected, true);
                    return;
                }
                Err(error) => {
                    self.cue_route.store(CUE_ROUTE_OFF, ORDER);
                    self.phones_note =
                        format!("PHONES OUT MAIN CH 3/4 unavailable ({error}); using OFF / SPLIT");
                }
            }
        }

        if matches!(phones, PhonesOutput::Device(_)) {
            // Keep split cue off the master during second endpoint startup.
            self.cue_route.store(CUE_ROUTE_SEPARATE, ORDER);
        }
        self.open_main_fallback(shared, device_name);
        if matches!(phones, PhonesOutput::Device(_)) {
            self.set_phones(phones);
        }
    }

    fn open_main(
        &mut self,
        shared: Arc<Shared>,
        device_name: Option<String>,
        multichannel: bool,
    ) -> Result<(), String> {
        let key = StreamKey::Main(self.streams.issue());
        match device_name.as_deref() {
            Some(name) if !rune::is_headless() => {
                let endpoint =
                    resolve_endpoint(Some(name)).ok_or_else(|| "device not found".to_owned())?;
                let config = select_main_config(&endpoint, if multichannel { 4 } else { 2 })?;
                let (backend, lost) =
                    open_cpal_backend(key, shared, self.dsp.clone(), &endpoint, config)?;
                self.backend = Some(backend);
                self.streams.main = Some(key);
                self.selected = Some(name.to_owned());
                self.endpoint_name = Some(name.to_owned());
                self.main_channels = config.channels;
                self.lost = Some(lost);
                self.note = if multichannel {
                    format!("OUT {name} (Main Ch 3/4)")
                } else {
                    format!("OUT {name}")
                };
                Ok(())
            }
            Some(_) => Err("named output unavailable in headless mode".to_owned()),
            None if multichannel && !rune::is_headless() => {
                let endpoint = cpal::default_host()
                    .default_output_device()
                    .ok_or_else(|| "no System Default output".to_owned())?;
                let name = self::device_name(&endpoint);
                let config = select_main_config(&endpoint, 4)?;
                let (backend, lost) =
                    open_cpal_backend(key, shared, self.dsp.clone(), &endpoint, config)?;
                self.backend = Some(backend);
                self.streams.main = Some(key);
                self.selected = None;
                self.endpoint_name = name;
                self.main_channels = config.channels;
                self.lost = Some(lost);
                self.note = "OUT System Default (Main Ch 3/4)".to_owned();
                Ok(())
            }
            None if multichannel => Err("Main Ch 3/4 unavailable in headless mode".to_owned()),
            None => {
                self.open_default(shared);
                Ok(())
            }
        }
    }

    fn open_main_fallback(&mut self, shared: Arc<Shared>, device_name: Option<String>) {
        if let Some(name) = device_name
            && !rune::is_headless()
        {
            match self.open_main(shared.clone(), Some(name.clone()), false) {
                Ok(()) => return,
                Err(error) => {
                    self.open_default(shared);
                    self.note = format!("OUT {name} unavailable ({error}); using System Default");
                    return;
                }
            }
        }
        self.open_default(shared);
    }

    fn open_default(&mut self, shared: Arc<Shared>) {
        let key = StreamKey::Main(self.streams.issue());
        let endpoint_name = cpal::default_host()
            .default_output_device()
            .and_then(|device| device_name(&device));
        let (output, note) = open_rune_default(shared, self.dsp.clone());
        self.backend = Some(Backend::Rune(output));
        self.streams.main = Some(key);
        self.selected = None;
        self.endpoint_name = endpoint_name;
        self.main_channels = 2;
        self.note = note;
        self.lost = None;
    }

    fn detach_phones(&mut self) {
        if let Some(key) = self.streams.phones {
            self.retire(key);
        }
        self.phones_selected = PhonesOutput::Off;
        self.phones_endpoint = None;
        self.phones_note = "PHONES OFF / SPLIT".to_owned();
        self.phones_lost = None;
    }

    fn attach_phones(&mut self, name: String) -> Result<(), String> {
        let key = StreamKey::Phones(self.streams.issue());
        if rune::is_headless() {
            return Err("unavailable in headless mode".into());
        }
        if self
            .endpoint_name
            .as_deref()
            .is_some_and(|main| main == name.as_str())
        {
            return Err("current main OUT; choose Main Ch 3/4 or another device".into());
        }
        let host = cpal::default_host();
        let endpoint = host
            .output_devices()
            .map_err(|error| format!("{error}"))?
            .find(|device| device_name(device).as_deref() == Some(name.as_str()))
            .ok_or_else(|| "device not found".to_owned())?;
        let (channels, sample_rate) = select_phone_config(&endpoint)?;
        let (producer, consumer) = cue_ring();
        let (stream, lost) = open_phone_stream(key, &endpoint, consumer, channels, sample_rate)?;
        self.send_cue_producer(Some(producer));
        self.cue_route.store(CUE_ROUTE_SEPARATE, ORDER);
        self.phones_backend = Some(Backend::Cpal { _stream: stream });
        self.streams.phones = Some(key);
        self.phones_selected = PhonesOutput::Device(name.clone());
        self.phones_endpoint = Some(name.clone());
        self.phones_lost = Some(lost);
        self.phones_note = format!("PHONES OUT {name} ({sample_rate} Hz)");
        Ok(())
    }

    /// Records a rejected phone choice without touching the main stream.
    pub(crate) fn fall_back_phones(&mut self, note: String) {
        self.detach_phones();
        self.phones_note = note;
    }

    /// Switches only the phone route. The main stream is untouched.
    pub(crate) fn set_phones(&mut self, phones: PhonesOutput) {
        if let PhonesOutput::Device(name) = phones {
            // Stage replacement while the old route is still dedicated. Otherwise
            // the cue can leak onto the master during endpoint discovery.
            if let Err(error) = self.attach_phones(name.clone()) {
                self.fall_back_phones(format!(
                    "PHONES OUT {name} unavailable ({error}); using OFF / SPLIT"
                ));
                self.cue_route.store(CUE_ROUTE_OFF, ORDER);
            }
        } else {
            self.detach_phones();
        }
    }

    pub(crate) fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub(crate) fn endpoint_name(&self) -> Option<&str> {
        self.endpoint_name.as_deref()
    }

    pub(crate) fn main_channels(&self) -> u16 {
        self.main_channels
    }

    pub(crate) fn phones_output(&self) -> PhonesOutput {
        self.phones_selected.clone()
    }

    pub(crate) fn phones_note(&self) -> String {
        self.phones_note.clone()
    }

    /// Main-only note, used by the startup diagnostics line.
    pub(crate) fn note(&self) -> String {
        self.note.clone()
    }

    /// Combined footer status: main endpoint plus dedicated phone route.
    pub(crate) fn status(&self) -> String {
        if self.note.is_empty() {
            self.phones_note.clone()
        } else {
            format!("{} · {}", self.note, self.phones_note)
        }
    }

    // Each backend owns a fresh mailbox. Poll it together with its binding
    // under the controller lock; callbacks never look up the current key.
    fn failure(&self) -> Option<(StreamKey, OutputFailure)> {
        if let Some(lost) = &self.lost
            && let Some((key, message)) = lost.lock().unwrap_or_else(|e| e.into_inner()).take()
        {
            return Some((key, OutputFailure::MainLost(message)));
        }
        if let (Some(key), Some(Backend::Rune(output))) = (self.streams.main, &self.backend) {
            match output.state() {
                AudioOutputState::DeviceLost(reason) => {
                    return Some((key, OutputFailure::MainLost(reason.to_string())));
                }
                AudioOutputState::Ended => {
                    return Some((key, OutputFailure::MainEnded));
                }
                _ => {}
            }
        }
        let (key, message) = self
            .phones_lost
            .as_ref()?
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        let name = self.phones_endpoint.as_deref().unwrap_or("device");
        Some((
            key,
            OutputFailure::PhonesLost(format!(
                "PHONES OUT {name} lost ({message}); using OFF / SPLIT"
            )),
        ))
    }

    pub(crate) fn poll_failure(&mut self) -> Option<OutputFailure> {
        let (key, failure) = self.failure()?;
        if !self.retire(key) {
            return None;
        }
        Some(failure)
    }

    pub(crate) fn recover(&mut self, shared: Arc<Shared>, failure: &OutputFailure) {
        match failure {
            OutputFailure::PhonesLost(message) => self.fall_back_phones(message.clone()),
            _ if self.automatic_fallback => {
                self.stop();
                self.note = "System Default stopped; select an output to retry".into();
            }
            _ => {
                self.reopen(shared, None, self.phones_output());
                self.automatic_fallback = true;
            }
        }
    }

    fn retire(&mut self, key: StreamKey) -> bool {
        if !self.streams.revoke(key) {
            return false;
        }
        match key {
            StreamKey::Main(_) => {
                if let Some(Backend::Rune(output)) = &self.backend {
                    output.finish();
                }
                self.backend = None;
                self.lost = None;
                if self.phones_selected == PhonesOutput::MainCh34 {
                    self.cue_route.store(CUE_ROUTE_OFF, ORDER);
                }
            }
            StreamKey::Phones(_) => {
                self.cue_route.store(CUE_ROUTE_OFF, ORDER);
                self.send_cue_producer(None);
                self.phones_backend = None;
                self.phones_lost = None;
            }
        }
        true
    }

    pub(crate) fn stop(&mut self) {
        if let Some(key) = self.streams.main {
            self.retire(key);
        }
        self.detach_phones();
    }
}

impl Drop for OutputController {
    fn drop(&mut self) {
        self.stop();
    }
}

fn main_note(selected: &Option<String>, multichannel: bool) -> String {
    match (selected, multichannel) {
        (Some(name), true) => format!("OUT {name} (Main Ch 3/4)"),
        (Some(name), false) => format!("OUT {name}"),
        (None, true) => "OUT System Default (Main Ch 3/4)".to_owned(),
        (None, false) => "Audio engine running".to_owned(),
    }
}

fn open_rune_default(shared: Arc<Shared>, dsp: Arc<Mutex<Dsp>>) -> (AudioOutput, String) {
    let render = {
        let shared = shared.clone();
        let dsp = dsp.clone();
        move |output: &mut [f32], info: rune::AudioRenderInfo| {
            let channels = usize::from(info.channels());
            if let Ok(mut dsp) = dsp.try_lock() {
                dsp.render(&shared, output, channels);
            } else {
                output.fill(0.0);
            }
            output.len() / channels.max(1)
        }
    };
    let spec = AudioOutputSpec::new(SampleFormat::F32, ENGINE_RATE, 2)
        .target_latency(Duration::from_millis(12))
        .app_name("SLKTR")
        .stream_name("SLKTR dub engine")
        .on_render(render);

    match AudioOutput::open(spec) {
        Ok(output) => {
            output.play();
            (output, "Audio engine running".to_owned())
        }
        Err(error) => {
            let render = {
                let shared = shared.clone();
                let dsp = dsp.clone();
                move |output: &mut [f32], info: rune::AudioRenderInfo| {
                    let channels = usize::from(info.channels());
                    let mut dsp = dsp.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    dsp.render(&shared, output, channels);
                    output.len() / channels.max(1)
                }
            };
            let silent_spec = AudioOutputSpec::new(SampleFormat::F32, ENGINE_RATE, 2)
                .target_latency(Duration::from_millis(12))
                .app_name("SLKTR")
                .stream_name("SLKTR dub engine")
                .on_render(render);
            match AudioOutput::open_silent(silent_spec) {
                Ok(output) => {
                    output.play();
                    (output, format!("Silent output: {error}"))
                }
                Err(fallback_error) => {
                    let output = AudioOutput::open_silent(
                        AudioOutputSpec::new(SampleFormat::F32, ENGINE_RATE, 2)
                            .on_render(|output, _| output.len() / 2),
                    )
                    .expect("the silent audio sink is always available");
                    (output, format!("Audio unavailable: {fallback_error}"))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controller() -> OutputController {
        use crate::audio::input::{InputBus, InputStats, input_ring};
        let buses =
            std::array::from_fn(|_| InputBus::new(input_ring().1, Arc::new(InputStats::default())));
        OutputController::closed(Arc::new(Mutex::new(Dsp::new(buses))))
    }

    #[test]
    fn stale_teardown_cannot_clear_a_replacement_route_or_producer() {
        let mut output = controller();
        let old = StreamKey::Main(output.streams.issue());
        output.streams.main = Some(old);
        output.stop();
        let main = StreamKey::Main(output.streams.issue());
        output.streams.main = Some(main);
        output.phones_selected = PhonesOutput::MainCh34;
        output.cue_route.store(CUE_ROUTE_MAIN_CH34, ORDER);
        assert!(!output.retire(old));
        assert_eq!(output.cue_route.load(ORDER), CUE_ROUTE_MAIN_CH34);
        output.stop();
        assert_eq!(output.cue_route.load(ORDER), CUE_ROUTE_OFF);

        let main = StreamKey::Main(output.streams.issue());
        output.streams.main = Some(main);
        let stale = StreamKey::Phones(output.streams.issue());
        output.streams.phones = Some(stale);
        let old_errors = Arc::new(Mutex::new(None));
        output.phones_lost = Some(old_errors.clone());
        output.detach_phones();
        let new = StreamKey::Phones(output.streams.issue());
        output.streams.phones = Some(new);
        let (producer, consumer) = cue_ring();
        output.dsp.lock().unwrap().set_cue_producer(Some(producer));
        output.cue_route.store(CUE_ROUTE_SEPARATE, ORDER);
        *old_errors.lock().unwrap() = Some((stale, "old endpoint".into()));
        output.phones_lost = Some(old_errors);
        assert!(output.poll_failure().is_none());
        assert!(!output.retire(stale));
        assert!(!consumer.is_abandoned());
        assert_eq!(output.cue_route.load(ORDER), CUE_ROUTE_SEPARATE);
        output.phones_lost = Some(Arc::new(Mutex::new(Some((new, "disconnected".into())))));
        let failure = output.poll_failure().unwrap();
        assert!(!failure.pauses_transport());
        // Simulate one render tick draining the lock-free cue detach command and UI retirement.
        let shared = Arc::new(Shared::new(Arc::new(crate::params::ParamStore::new())));
        output.dsp.lock().unwrap().render(&shared, &mut [0.0; 8], 2);
        if let Some(rx) = output.cue_retire_rx.as_mut() {
            while rx.pop().is_ok() {}
        }
        assert!(consumer.is_abandoned());
        assert_eq!(output.streams.main, Some(main));
        output.lost = Some(Arc::new(Mutex::new(Some((
            main,
            "arbitrary backend error".into(),
        )))));
        assert!(output.poll_failure().unwrap().pauses_transport());
        assert!(output.poll_failure().is_none());
    }

    #[test]
    fn ended_fallback_stays_stopped_until_manual_retry() {
        let mut output = controller();
        output.automatic_fallback = true;
        let shared = Arc::new(Shared::new(Arc::new(crate::params::ParamStore::new())));
        let failure = OutputFailure::MainEnded;
        assert!(failure.pauses_transport());
        output.recover(shared, &failure);
        assert!(output.streams.main.is_none());
        assert!(output.poll_failure().is_none());
        assert!(output.status().contains("select an output to retry"));
    }

    #[test]
    fn output_devices_are_named_unique_and_ordered_default_first() {
        let devices = output_devices();
        let mut names = std::collections::HashSet::new();
        let mut seen_non_default = false;
        for device in &devices {
            assert!(!device.name().trim().is_empty());
            assert!(names.insert(device.name().to_owned()), "duplicate output");
            if device.is_default() {
                assert!(
                    !seen_non_default,
                    "the default output must sort before named endpoints"
                );
            } else {
                seen_non_default = true;
            }
        }
    }

    #[test]
    fn phones_devices_exclude_the_main_endpoint_when_it_is_known() {
        let devices = output_devices();
        let Some(main) = devices.iter().find(|device| !device.is_default()) else {
            return;
        };
        let phones = phones_output_devices(Some(&main.name));
        assert!(
            phones.iter().all(|device| device.name != main.name),
            "the main OUT endpoint must not also be offered as a second stereo stream"
        );
    }

    #[test]
    fn phones_devices_exclude_the_system_default_when_main_is_default() {
        let devices = output_devices();
        let Some(default) = devices.iter().find(|device| device.is_default()) else {
            return;
        };
        let phones = phones_output_devices(None);
        assert!(
            phones.iter().all(|device| device.name != default.name),
            "System Default is already open as the main stereo endpoint"
        );
    }
}
