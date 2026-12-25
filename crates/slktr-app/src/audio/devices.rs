//! Audio device discovery for outputs and inputs, through `cpal`.
//!
//! Devices are identified by the stable ID the system gives them. The display name is only used
//! when an ID is missing, so two identical interfaces stay two separate devices. Nothing here may
//! run on an audio thread: these calls ask the operating system and can take many milliseconds.
//!
//! Hosts: WASAPI on Windows (plus ASIO with the `asio` feature), CoreAudio on macOS, and
//! `cpal`'s default (ALSA unless another backend is compiled in) on Linux.

use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{SupportedBufferSize, SupportedStreamConfigRange};
use slktr_core::audio::routing::{DeviceCapabilities, DeviceRef};
use std::str::FromStr;

/// Rates offered to the user when a device supports a continuous range.
const COMMON_RATES: [u32; 8] = [
    22_050, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000,
];

/// Which directions to ask about. Each question costs time on some systems.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    Outputs,
    /// Inputs and outputs.
    #[allow(dead_code, reason = "used by the audio.devices list")]
    All,
}

/// The hosts to search, default first.
fn hosts() -> Vec<cpal::Host> {
    #[allow(unused_mut, reason = "only the asio feature adds a host")]
    let mut hosts = vec![cpal::default_host()];
    #[cfg(all(windows, feature = "asio"))]
    if let Ok(asio) = cpal::host_from_id(cpal::HostId::Asio) {
        hosts.push(asio);
    }
    hosts
}

/// The hosts that can hold `wanted`. A stable ID names its host, which avoids loading every ASIO
/// driver to find a WASAPI device.
fn hosts_for(wanted: &DeviceRef) -> Vec<cpal::Host> {
    let mut hosts = hosts();
    if let Some(id) = wanted
        .id
        .as_deref()
        .and_then(|id| cpal::DeviceId::from_str(id).ok())
    {
        hosts.retain(|host| host.id() == id.host());
    }
    hosts
}

pub(crate) fn device_name(device: &cpal::Device) -> Option<String> {
    if let Ok(description) = device.description() {
        let name = description.name().trim().to_owned();
        if !name.is_empty() {
            return Some(name);
        }
    }
    let name = device.to_string().trim().to_owned();
    (!name.is_empty()).then_some(name)
}

/// The device's stable ID in `host:device` form, when the system provides one.
pub(crate) fn device_id(device: &cpal::Device) -> Option<String> {
    device.id().ok().map(|id| id.to_string())
}

/// The saved form of a live device.
pub(crate) fn device_ref(device: &cpal::Device) -> Option<DeviceRef> {
    Some(DeviceRef {
        id: device_id(device),
        name: device_name(device)?,
    })
}

pub(crate) fn default_output_device() -> Option<cpal::Device> {
    cpal::default_host().default_output_device()
}

/// Finds a connected output. IDs decide when both sides have one; otherwise names do.
pub(crate) fn find_output_device(wanted: &DeviceRef) -> Option<cpal::Device> {
    hosts_for(wanted)
        .iter()
        .filter_map(|host| host.output_devices().ok())
        .flatten()
        .find(|device| is_wanted(device, wanted))
}

/// Finds a connected input. IDs decide when both sides have one; otherwise names do.
#[allow(dead_code, reason = "used by the cpal capture backend")]
pub(crate) fn find_input_device(wanted: &DeviceRef) -> Option<cpal::Device> {
    hosts_for(wanted)
        .iter()
        .filter_map(|host| host.input_devices().ok())
        .flatten()
        .find(|device| is_wanted(device, wanted))
}

fn is_wanted(device: &cpal::Device, wanted: &DeviceRef) -> bool {
    device_name(device).is_some_and(|name| wanted.matches(device_id(device).as_deref(), &name))
}

/// Lists connected devices with their real channel counts, rates and buffer limits.
///
/// Default devices come first, then alphabetical order. An endpoint without a stable ID has an
/// empty `id`.
pub(crate) fn enumerate(scope: Scope) -> Vec<DeviceCapabilities> {
    let mut found = Vec::new();
    for (index, host) in hosts().iter().enumerate() {
        // Only the main host's defaults are what System Default means.
        let main_host = index == 0;
        for device in host.devices().into_iter().flatten() {
            if let Some(device) = describe(host, &device, scope) {
                merge(&mut found, device);
            }
        }
        // Merging the defaults marks them, and adds one that the host does not list.
        if let Some(mut device) = host
            .default_output_device()
            .and_then(|device| describe(host, &device, scope))
        {
            device.default_output = main_host;
            merge(&mut found, device);
        }
        if scope == Scope::All
            && let Some(mut device) = host
                .default_input_device()
                .and_then(|device| describe(host, &device, scope))
        {
            device.default_input = main_host;
            merge(&mut found, device);
        }
    }
    found.retain(|device| device.output_channels > 0 || device.input_channels > 0);
    found.sort_by_cached_key(|device| {
        (
            !(device.default_output || device.default_input),
            device.name.to_ascii_lowercase(),
            device.name.clone(),
            device.id.clone(),
        )
    });
    found
}

fn describe(host: &cpal::Host, device: &cpal::Device, scope: Scope) -> Option<DeviceCapabilities> {
    let mut capabilities = DeviceCapabilities {
        id: device_id(device).unwrap_or_default(),
        name: device_name(device)?,
        host: host.id().name().to_owned(),
        input_channels: 0,
        output_channels: 0,
        default_input: false,
        default_output: false,
        sample_rates: Vec::new(),
        buffer_frames_min: None,
        buffer_frames_max: None,
    };
    let outputs = device.supported_output_configs().into_iter().flatten();
    capabilities.output_channels = absorb(&mut capabilities, outputs);
    if scope == Scope::All {
        let inputs = device.supported_input_configs().into_iter().flatten();
        capabilities.input_channels = absorb(&mut capabilities, inputs);
    }
    Some(capabilities)
}

/// Adds the rates and buffer limits of `ranges` and returns their highest channel count.
fn absorb(
    capabilities: &mut DeviceCapabilities,
    ranges: impl Iterator<Item = SupportedStreamConfigRange>,
) -> u16 {
    let mut channels = 0;
    for range in ranges {
        channels = channels.max(range.channels());
        let (min, max) = (range.min_sample_rate(), range.max_sample_rate());
        let mut rates: Vec<u32> = COMMON_RATES
            .into_iter()
            .filter(|rate| (min..=max).contains(rate))
            .collect();
        if min == max {
            rates.push(min);
        }
        add_rates(&mut capabilities.sample_rates, &rates);
        if let SupportedBufferSize::Range { min, max } = *range.buffer_size() {
            widen(capabilities, Some(min), Some(max));
        }
    }
    channels
}

fn add_rates(rates: &mut Vec<u32>, more: &[u32]) {
    rates.extend_from_slice(more);
    rates.sort_unstable();
    rates.dedup();
}

fn widen(capabilities: &mut DeviceCapabilities, min: Option<u32>, max: Option<u32>) {
    capabilities.buffer_frames_min = [capabilities.buffer_frames_min, min]
        .into_iter()
        .flatten()
        .min();
    capabilities.buffer_frames_max = capabilities.buffer_frames_max.max(max);
}

/// Adds `device`, joining it to an entry for the same endpoint. Two devices with different IDs
/// are never joined, even when their names are equal.
fn merge(devices: &mut Vec<DeviceCapabilities>, device: DeviceCapabilities) {
    let same = devices.iter_mut().find(|known| {
        known.host == device.host
            && if known.id.is_empty() || device.id.is_empty() {
                known.name == device.name
            } else {
                known.id == device.id
            }
    });
    let Some(known) = same else {
        devices.push(device);
        return;
    };
    if known.id.is_empty() {
        known.id = device.id;
    }
    known.input_channels = known.input_channels.max(device.input_channels);
    known.output_channels = known.output_channels.max(device.output_channels);
    known.default_input |= device.default_input;
    known.default_output |= device.default_output;
    add_rates(&mut known.sample_rates, &device.sample_rates);
    widen(known, device.buffer_frames_min, device.buffer_frames_max);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(id: &str, name: &str, inputs: u16, outputs: u16) -> DeviceCapabilities {
        DeviceCapabilities {
            id: id.to_owned(),
            name: name.to_owned(),
            host: "test".to_owned(),
            input_channels: inputs,
            output_channels: outputs,
            default_input: false,
            default_output: false,
            sample_rates: vec![48_000],
            buffer_frames_min: Some(64),
            buffer_frames_max: None,
        }
    }

    #[test]
    fn identical_interfaces_stay_separate_and_full_duplex_halves_join() {
        let mut devices = Vec::new();
        merge(&mut devices, endpoint("a", "Interface", 0, 4));
        merge(&mut devices, endpoint("b", "Interface", 0, 4));
        assert_eq!(devices.len(), 2, "different IDs were merged by name");

        let mut input = endpoint("a", "Interface", 6, 0);
        input.sample_rates = vec![44_100];
        input.buffer_frames_min = Some(32);
        input.buffer_frames_max = Some(1_024);
        merge(&mut devices, input);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].input_channels, 6);
        assert_eq!(devices[0].output_channels, 4);
        assert_eq!(devices[0].sample_rates, [44_100, 48_000]);
        assert_eq!(devices[0].buffer_frames_min, Some(32));
        assert_eq!(devices[0].buffer_frames_max, Some(1_024));
        assert_eq!(devices[1].input_channels, 0);

        // Without an ID, the name is all there is.
        merge(&mut devices, endpoint("", "Other", 0, 2));
        merge(&mut devices, endpoint("", "Other", 2, 0));
        assert_eq!(devices.len(), 3);
    }

    #[test]
    fn listed_outputs_are_found_by_id_after_a_rename() {
        for device in enumerate(Scope::Outputs) {
            if device.id.is_empty() {
                continue;
            }
            let wanted = DeviceRef::with_id(device.id.clone(), "an older name");
            // The device may be unplugged between the two calls, but must never be another one.
            if let Some(found) = find_output_device(&wanted) {
                assert_eq!(device_id(&found), Some(device.id));
            }
        }
    }
}
