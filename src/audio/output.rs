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
use std::sync::mpsc::{self, Receiver, SyncSender};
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

type DspReturn = Receiver<StreamDsp>;

/// Exclusive DSP ownership for one live output stream. While a stream is active the controller
/// holds no handle to this value, so render callbacks never contend on a control-side DSP lock
/// and can never fall back to silent output when another thread replaces a stream.
struct StreamDsp {
    shared: Arc<Shared>,
    dsp: Mutex<Dsp>,
}

impl StreamDsp {
    fn new(shared: Arc<Shared>, dsp: Dsp) -> Self {
        Self {
            shared,
            dsp: Mutex::new(dsp),
        }
    }

    fn render(&self, output: &mut [f32], channels: usize) {
        // Only the sole owning stream enters here, so this lock is uncontended and cannot
        // fail into silence. Recovery from a poisoned lock keeps teardown/reconfiguration sane.
        let mut dsp = self
            .dsp
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        dsp.render(&self.shared, output, channels);
    }

    fn into_dsp(self) -> Dsp {
        self.dsp
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Moves the exclusive DSP ownership back to the controller when a stream callback closure is
/// dropped. Sending a reference through the pre-allocated handoff channel avoids freeing DSP
/// buffers on the audio/driver worker thread during teardown.
struct RenderLease {
    stream: Option<StreamDsp>,
    retire: Option<SyncSender<StreamDsp>>,
}

impl RenderLease {
    fn new(stream: StreamDsp, retire: SyncSender<StreamDsp>) -> Self {
        Self {
            stream: Some(stream),
            retire: Some(retire),
        }
    }

    fn render(&self, output: &mut [f32], channels: usize) {
        if let Some(stream) = &self.stream {
            stream.render(output, channels);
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

fn recover_returned_dsp(retire: &DspReturn) -> Option<Dsp> {
    retire
        .recv_timeout(Duration::from_secs(1))
        .ok()
        .map(StreamDsp::into_dsp)
}

enum Backend {
    Rune(AudioOutput),
    Cpal { _stream: cpal::Stream },
}

type OpenedMain = (Backend, LostFlag, DspReturn);
type OpenMainError = (String, Option<Box<Dsp>>);

fn open_cpal_backend(
    key: StreamKey,
    shared: Arc<Shared>,
    dsp: Dsp,
    endpoint: &cpal::Device,
    config: cpal::StreamConfig,
) -> Result<OpenedMain, OpenMainError> {
    let channels = usize::from(config.channels);
    let lost = Arc::new(Mutex::new(None));
    let error_lost = lost.clone();
    let (retire_tx, retire_rx) = mpsc::sync_channel(1);
    let lease = RenderLease::new(StreamDsp::new(shared, dsp), retire_tx);
    let stream = match endpoint.build_output_stream::<f32, _, _>(
        config,
        move |output: &mut [f32], _| {
            lease.render(output, channels);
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
    ) {
        Ok(stream) => stream,
        Err(error) => {
            return Err((
                format!("{error}"),
                recover_returned_dsp(&retire_rx).map(Box::new),
            ));
        }
    };
    if let Err(error) = stream.play() {
        drop(stream);
        return Err((
            format!("{error}"),
            recover_returned_dsp(&retire_rx).map(Box::new),
        ));
    }
    Ok((Backend::Cpal { _stream: stream }, lost, retire_rx))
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
    /// Idle DSP ownership. `None` while a live main stream owns the DSP through `RenderLease`.
    dsp: Option<Dsp>,
    /// Handoff receiver for the DSP owned by the most recently retired main stream.
    main_retire: Option<DspReturn>,
}

impl OutputController {
    /// Opens `device_name` (or System Default) and applies the requested phone route.
    ///
    /// A named main device that is missing or fails to open falls back to System Default with a
    /// clear note; the System Default path itself falls back to Rune's clocked silent sink. A
    /// failed dedicated phone route falls back to Off/Split while the main stream keeps playing.
    pub(crate) fn open(
        shared: Arc<Shared>,
        dsp: Dsp,
        device_name: Option<String>,
        phones: PhonesOutput,
    ) -> Self {
        let mut controller = Self::closed(dsp);
        controller.reopen(shared, device_name, phones);
        controller
    }

    fn closed(mut dsp: Dsp) -> Self {
        let (cue_cmd_tx, cue_retire_rx) = dsp.take_cue_channels();
        let cue_route = dsp.cue_route_handle();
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
            dsp: Some(dsp),
            main_retire: None,
        }
    }

    #[cfg(test)]
    fn idle_dsp_mut(&mut self) -> &mut Dsp {
        self.dsp
            .as_mut()
            .expect("test controller has no live main stream")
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

    fn take_dsp(&mut self) -> Result<Dsp, String> {
        self.dsp
            .take()
            .ok_or_else(|| "previous output stream is still retiring".to_owned())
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
                let dsp = self.take_dsp()?;
                let (backend, lost, retire) =
                    match open_cpal_backend(key, shared, dsp, &endpoint, config) {
                        Ok(opened) => opened,
                        Err((error, dsp)) => {
                            self.dsp = dsp.map(|dsp| *dsp);
                            return Err(error);
                        }
                    };
                self.backend = Some(backend);
                self.main_retire = Some(retire);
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
                let dsp = self.take_dsp()?;
                let (backend, lost, retire) =
                    match open_cpal_backend(key, shared, dsp, &endpoint, config) {
                        Ok(opened) => opened,
                        Err((error, dsp)) => {
                            self.dsp = dsp.map(|dsp| *dsp);
                            return Err(error);
                        }
                    };
                self.backend = Some(backend);
                self.main_retire = Some(retire);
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
        let Some(dsp) = self.dsp.take() else {
            self.backend = None;
            self.selected = None;
            self.endpoint_name = endpoint_name;
            self.main_channels = 0;
            self.note = "Audio unavailable: previous output stream is still retiring".to_owned();
            self.lost = None;
            return;
        };
        let opened = open_rune_default(shared, dsp);
        self.backend = Some(Backend::Rune(opened.output));
        self.main_retire = opened.retire;
        self.dsp = opened.idle_dsp;
        self.streams.main = Some(key);
        self.selected = None;
        self.endpoint_name = endpoint_name;
        self.main_channels = 2;
        self.note = opened.note;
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
        let failure = self
            .lost
            .as_ref()
            .and_then(|lost| lost.lock().unwrap_or_else(|e| e.into_inner()).take());
        if let Some((key, message)) = failure {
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

    fn reclaim_main_dsp(&mut self) {
        if self.dsp.is_some() {
            self.main_retire = None;
            return;
        }
        let Some(retire) = self.main_retire.take() else {
            return;
        };
        match retire.recv_timeout(Duration::from_secs(2)) {
            Ok(stream) => self.dsp = Some(stream.into_dsp()),
            Err(mpsc::RecvTimeoutError::Timeout) => self.main_retire = Some(retire),
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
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
                // Reclaim the exclusive DSP only after the old backend's callback closure has
                // been dropped and handed ownership back, so old and new streams never render
                // concurrently and the next stream starts with the existing DSP state.
                self.reclaim_main_dsp();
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
        } else {
            self.reclaim_main_dsp();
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

struct RuneOpened {
    output: AudioOutput,
    note: String,
    retire: Option<DspReturn>,
    idle_dsp: Option<Dsp>,
}

fn open_rune_default(shared: Arc<Shared>, dsp: Dsp) -> RuneOpened {
    let (retire_tx, retire_rx) = mpsc::sync_channel(1);
    let lease = RenderLease::new(StreamDsp::new(shared.clone(), dsp), retire_tx);
    let render = move |output: &mut [f32], info: rune::AudioRenderInfo| {
        let channels = usize::from(info.channels());
        lease.render(output, channels);
        output.len() / channels.max(1)
    };
    let spec = AudioOutputSpec::new(SampleFormat::F32, ENGINE_RATE, 2)
        .target_latency(Duration::from_millis(12))
        .app_name("SLKTR")
        .stream_name("SLKTR dub engine")
        .on_render(render);

    match AudioOutput::open(spec) {
        Ok(output) => {
            output.play();
            RuneOpened {
                output,
                note: "Audio engine running".to_owned(),
                retire: Some(retire_rx),
                idle_dsp: None,
            }
        }
        Err(error) => {
            let Some(dsp) = recover_returned_dsp(&retire_rx) else {
                let output = AudioOutput::open_silent(
                    AudioOutputSpec::new(SampleFormat::F32, ENGINE_RATE, 2)
                        .on_render(|output, _| output.len() / 2),
                )
                .expect("the silent audio sink is always available");
                return RuneOpened {
                    output,
                    note: format!("Audio unavailable: {error}"),
                    retire: None,
                    idle_dsp: None,
                };
            };
            let (retire_tx, retire_rx) = mpsc::sync_channel(1);
            let lease = RenderLease::new(StreamDsp::new(shared, dsp), retire_tx);
            let render = move |output: &mut [f32], info: rune::AudioRenderInfo| {
                let channels = usize::from(info.channels());
                lease.render(output, channels);
                output.len() / channels.max(1)
            };
            let silent_spec = AudioOutputSpec::new(SampleFormat::F32, ENGINE_RATE, 2)
                .target_latency(Duration::from_millis(12))
                .app_name("SLKTR")
                .stream_name("SLKTR dub engine")
                .on_render(render);
            match AudioOutput::open_silent(silent_spec) {
                Ok(output) => {
                    output.play();
                    RuneOpened {
                        output,
                        note: format!("Silent output: {error}"),
                        retire: Some(retire_rx),
                        idle_dsp: None,
                    }
                }
                Err(fallback_error) => {
                    let idle_dsp = recover_returned_dsp(&retire_rx);
                    let output = AudioOutput::open_silent(
                        AudioOutputSpec::new(SampleFormat::F32, ENGINE_RATE, 2)
                            .on_render(|output, _| output.len() / 2),
                    )
                    .expect("the silent audio sink is always available");
                    RuneOpened {
                        output,
                        note: format!("Audio unavailable: {fallback_error}"),
                        retire: None,
                        idle_dsp,
                    }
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
        OutputController::closed(Dsp::new(buses))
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
        let dsp = Dsp::new(buses);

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

        let (retire_tx, retire_rx) = mpsc::sync_channel(1);
        let lease = RenderLease::new(StreamDsp::new(shared.clone(), dsp), retire_tx);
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

        let (retire_tx, retire_rx) = mpsc::sync_channel(1);
        let lease = RenderLease::new(returned, retire_tx);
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
        output.idle_dsp_mut().set_cue_producer(Some(producer));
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
        output.idle_dsp_mut().render(&shared, &mut [0.0; 8], 2);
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
    fn phones_devices_exclude_main_and_default_endpoints() {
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
