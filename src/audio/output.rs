//! Master output device discovery and hot-swap.
//!
//! The pinned Rune revision exposes input-device listing but no output-device listing, so named
//! outputs are enumerated and opened through `cpal` while the existing Rune output remains the
//! System Default path (including its silent/headless fallback). Both backends drive the same
//! `Shared` state and `Dsp` graph, so changing the output never resets parameters or playheads.

use super::engine::{Dsp, Shared};
use super::track::ENGINE_RATE;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rune::{AudioOutput, AudioOutputSpec, AudioOutputState, SampleFormat};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A physical or virtual output endpoint advertised by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    pub name: String,
    pub is_default: bool,
}

impl OutputDevice {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_default(&self) -> bool {
        self.is_default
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
        });
    }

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
    devices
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

pub(crate) struct OutputHealth {
    pub note: String,
    pub lost: bool,
}

enum Backend {
    Rune(AudioOutput),
    Cpal { _stream: cpal::Stream },
}

pub(crate) struct OutputController {
    backend: Option<Backend>,
    selected: Option<String>,
    note: String,
    lost: Option<Arc<Mutex<Option<String>>>>,
}

impl OutputController {
    /// Opens `device_name`, or System Default when `None`.
    ///
    /// A named device that is missing or fails to open falls back to System Default with a clear
    /// note; the System Default path itself falls back to Rune's clocked silent sink.
    pub(crate) fn open(
        shared: Arc<Shared>,
        dsp: Arc<Mutex<Dsp>>,
        device_name: Option<String>,
    ) -> Self {
        if let Some(name) = device_name
            && !rune::is_headless()
        {
            match Self::open_named(shared.clone(), dsp.clone(), &name) {
                Ok(controller) => return controller,
                Err(error) => {
                    let mut controller = Self::open_default(shared, dsp);
                    controller.note =
                        format!("OUT {name} unavailable ({error}); using System Default");
                    return controller;
                }
            }
        }
        Self::open_default(shared, dsp)
    }

    fn open_default(shared: Arc<Shared>, dsp: Arc<Mutex<Dsp>>) -> Self {
        let (output, note) = open_rune_default(shared, dsp);
        Self {
            backend: Some(Backend::Rune(output)),
            selected: None,
            note,
            lost: None,
        }
    }

    fn open_named(shared: Arc<Shared>, dsp: Arc<Mutex<Dsp>>, name: &str) -> Result<Self, String> {
        let host = cpal::default_host();
        let endpoint = host
            .output_devices()
            .map_err(|error| format!("{error}"))?
            .find(|device| device_name(device).as_deref() == Some(name))
            .ok_or_else(|| "device not found".to_owned())?;

        let config = cpal::StreamConfig {
            channels: 2,
            sample_rate: ENGINE_RATE,
            buffer_size: cpal::BufferSize::Default,
        };
        let lost = Arc::new(Mutex::new(None));
        let error_lost = lost.clone();
        let render_shared = shared;
        let render_dsp = dsp;
        let stream = endpoint
            .build_output_stream::<f32, _, _>(
                config,
                move |output: &mut [f32], _| {
                    let mut dsp = render_dsp
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    dsp.render(&render_shared, output, 2);
                },
                move |error| {
                    let mut slot = error_lost
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if slot.is_none() {
                        *slot = Some(format!("{error}"));
                    }
                    eprintln!("slktr output: {error}");
                },
                None,
            )
            .map_err(|error| format!("{error}"))?;
        stream.play().map_err(|error| format!("{error}"))?;

        Ok(Self {
            backend: Some(Backend::Cpal { _stream: stream }),
            selected: Some(name.to_owned()),
            note: format!("OUT {name}"),
            lost: Some(lost),
        })
    }

    pub(crate) fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub(crate) fn note(&self) -> String {
        self.note.clone()
    }

    pub(crate) fn health(&self) -> OutputHealth {
        if let Some(lost) = &self.lost
            && let Some(message) = lost
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        {
            return OutputHealth {
                note: format!("Audio device lost: {message}"),
                lost: true,
            };
        }
        if let Some(Backend::Rune(output)) = &self.backend {
            match output.state() {
                AudioOutputState::DeviceLost(reason) => {
                    return OutputHealth {
                        note: format!("Audio device lost: {reason}"),
                        lost: true,
                    };
                }
                AudioOutputState::Ended => {
                    return OutputHealth {
                        note: "Audio ended".to_owned(),
                        lost: true,
                    };
                }
                _ => {}
            }
        }
        OutputHealth {
            note: self.note.clone(),
            lost: false,
        }
    }

    pub(crate) fn stop(&mut self) {
        if let Some(Backend::Rune(output)) = &self.backend {
            output.finish();
        }
        self.backend = None;
        self.lost = None;
    }
}

impl Drop for OutputController {
    fn drop(&mut self) {
        self.stop();
    }
}

fn open_rune_default(shared: Arc<Shared>, dsp: Arc<Mutex<Dsp>>) -> (AudioOutput, String) {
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
}
