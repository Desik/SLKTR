//! Audio device discovery for outputs and inputs, through `cpal`.
//!
//! Devices are identified by the stable ID the system gives them. The display name is only used
//! when an ID is missing, so two identical interfaces stay two separate devices. Nothing here may
//! run on an audio thread: these calls ask the operating system and can take many milliseconds.
//!
//! Hosts: WASAPI on Windows, CoreAudio on macOS, and `cpal`'s default (ALSA unless another backend
//! is compiled in) on Linux.
//!
//! ASIO is different. Asking `cpal` to list ASIO devices loads every installed driver into this
//! process, and a driver whose hardware is missing can hang or open its own window. So ASIO
//! drivers are listed from the Windows registry, and only the one the user picks is ever loaded.

use super::track::ENGINE_RATES;
use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{SupportedBufferSize, SupportedStreamConfigRange};
use slktr_core::asio_detect::{AudioBackend, installed_asio_drivers};
use slktr_core::audio::routing::{DeviceCapabilities, DeviceRef};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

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

/// The backend a saved or listed device belongs to. A device known only by name is never ASIO.
pub(crate) fn backend_of(wanted: &DeviceRef) -> AudioBackend {
    wanted
        .id
        .as_deref()
        .map_or(AudioBackend::Wasapi, AudioBackend::from_device_id)
}

/// The one `cpal` host for an ASIO backend, or `None` when it is not compiled in.
///
/// It is shared because many drivers refuse to be loaded twice in one process: the same host hands
/// out the driver that is already running.
fn asio_host(backend: AudioBackend) -> Option<&'static cpal::Host> {
    #[cfg(all(windows, any(feature = "asio-new", feature = "asio")))]
    {
        use std::sync::OnceLock;
        #[cfg(feature = "asio-new")]
        static NEW: OnceLock<Option<cpal::Host>> = OnceLock::new();
        #[cfg(feature = "asio")]
        static LEGACY: OnceLock<Option<cpal::Host>> = OnceLock::new();
        match backend {
            #[cfg(feature = "asio-new")]
            AudioBackend::AsioNew => NEW
                .get_or_init(|| cpal::host_from_id(cpal::HostId::AsioNew).ok())
                .as_ref(),
            #[cfg(feature = "asio")]
            AudioBackend::AsioLegacy => LEGACY
                .get_or_init(|| cpal::host_from_id(cpal::HostId::Asio).ok())
                .as_ref(),
            _ => None,
        }
    }
    #[cfg(not(all(windows, any(feature = "asio-new", feature = "asio"))))]
    {
        let _ = backend;
        None
    }
}

/// What each ASIO driver that works here reported when it was loaded, by device ID.
static ASIO_KNOWN: Mutex<Option<HashMap<String, DeviceCapabilities>>> = Mutex::new(None);

fn asio_known() -> MutexGuard<'static, Option<HashMap<String, DeviceCapabilities>>> {
    ASIO_KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this is an ASIO driver that has not been loaded yet, so its channels are a guess.
pub(crate) fn is_unchecked_asio(host: &str, sample_rates: &[u32]) -> bool {
    AudioBackend::from_host(host).is_asio() && sample_rates.is_empty()
}

/// Every installed ASIO driver, without loading any. A driver not used yet is listed as stereo
/// with no sample rates.
fn asio_entries() -> Vec<DeviceCapabilities> {
    let backends: Vec<AudioBackend> = AudioBackend::compiled()
        .iter()
        .copied()
        .filter(|backend| backend.is_asio())
        .collect();
    if backends.is_empty() {
        return Vec::new();
    }
    let drivers = installed_asio_drivers();
    let mut entries: Vec<DeviceCapabilities> = drivers
        .iter()
        .flat_map(|driver| backends.iter().map(move |backend| (driver, *backend)))
        .filter_map(|(driver, backend)| {
            Some(DeviceCapabilities {
                id: driver.device_id(backend)?,
                name: driver.name.clone(),
                host: match backend {
                    AudioBackend::AsioLegacy => "ASIO",
                    _ => "ASIOnew",
                }
                .to_owned(),
                input_channels: 0,
                output_channels: 2,
                default_input: false,
                default_output: false,
                sample_rates: Vec::new(),
                buffer_frames_min: None,
                buffer_frames_max: None,
            })
        })
        .collect();
    fill_known_asio(&mut entries);
    entries
}

/// Why SLKTR cannot play through an ASIO driver that did load, if it cannot.
fn asio_problem(capabilities: &DeviceCapabilities) -> Option<String> {
    if capabilities.output_channels == 0 {
        return Some("it has no outputs, or its hardware is not connected".to_owned());
    }
    (!ENGINE_RATES
        .iter()
        .any(|rate| capabilities.sample_rates.contains(rate)))
    .then(|| "it does not run at 44.1 or 48 kHz".to_owned())
}

/// Fills in what loaded ASIO drivers reported. A list made before a driver was loaded still has
/// the stereo guess for it.
pub(crate) fn fill_known_asio(devices: &mut [DeviceCapabilities]) {
    if let Some(known) = asio_known().as_ref() {
        fill_from(devices, known);
    }
}

fn fill_from(devices: &mut [DeviceCapabilities], known: &HashMap<String, DeviceCapabilities>) {
    for device in devices {
        if is_unchecked_asio(&device.host, &device.sample_rates)
            && let Some(known) = known.get(&device.id)
        {
            let name = std::mem::take(&mut device.name);
            *device = DeviceCapabilities {
                name,
                ..known.clone()
            };
        }
    }
}

/// Loads one ASIO driver, and remembers what it can do when SLKTR can play through it.
fn open_asio_device(wanted: &DeviceRef) -> Option<(cpal::Device, Option<DeviceCapabilities>)> {
    let id = wanted.id.as_deref()?;
    let host = asio_host(backend_of(wanted))?;
    let device = host.device_by_id(&cpal::DeviceId::from_str(id).ok()?)?;
    let capabilities = describe(host, &device, Scope::Outputs);
    let mut known = asio_known();
    let known = known.get_or_insert_default();
    match &capabilities {
        Some(capabilities) if asio_problem(capabilities).is_none() => {
            known.insert(id.to_owned(), capabilities.clone());
        }
        // It may have worked before its hardware was unplugged.
        _ => {
            known.remove(id);
        }
    }
    Some((device, capabilities))
}

/// Loads the chosen ASIO driver to see whether it works here, then lets it go. This can take
/// seconds, or hang with a faulty driver, so it runs on its own thread.
pub(crate) fn check_asio_device(wanted: &DeviceRef) -> Result<DeviceCapabilities, String> {
    let (_, capabilities) = open_asio_device(wanted).ok_or("the driver did not start")?;
    let capabilities = capabilities.ok_or("the driver did not describe itself")?;
    if let Some(problem) = asio_problem(&capabilities) {
        return Err(problem);
    }
    Ok(DeviceCapabilities {
        name: wanted.name.clone(),
        ..capabilities
    })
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
    if backend_of(wanted).is_asio() {
        return open_asio_device(wanted).map(|(device, _)| device);
    }
    cpal::default_host()
        .output_devices()
        .ok()?
        .find(|device| is_wanted(device, wanted))
}

/// Finds a connected input. IDs decide when both sides have one; otherwise names do.
#[allow(dead_code, reason = "used by the cpal capture backend")]
pub(crate) fn find_input_device(wanted: &DeviceRef) -> Option<cpal::Device> {
    cpal::default_host()
        .input_devices()
        .ok()?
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
    let mut found = asio_entries();
    let host = cpal::default_host();
    for device in host.devices().into_iter().flatten() {
        if let Some(device) = describe(&host, &device, scope) {
            merge(&mut found, device);
        }
    }
    // Merging the defaults marks them, and adds one that the host does not list.
    if let Some(mut device) = host
        .default_output_device()
        .and_then(|device| describe(&host, &device, scope))
    {
        device.default_output = true;
        merge(&mut found, device);
    }
    if scope == Scope::All
        && let Some(mut device) = host
            .default_input_device()
            .and_then(|device| describe(&host, &device, scope))
    {
        device.default_input = true;
        merge(&mut found, device);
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

/// One host enumeration, run off the UI thread.
pub(crate) type DeviceLister = Arc<dyn Fn() -> Vec<DeviceCapabilities> + Send + Sync>;

/// Runs host device enumeration on a background thread and keeps the newest completed result.
///
/// `request` and `poll` only touch the channel and cache, so callers never wait for `cpal`.
/// While a scan is running, further requests are coalesced into it instead of starting more
/// host enumerations.
pub(crate) struct DeviceScan {
    list: Option<DeviceLister>,
    running: Option<mpsc::Receiver<Vec<DeviceCapabilities>>>,
    devices: Vec<DeviceCapabilities>,
    generation: u64,
}

impl DeviceScan {
    pub(crate) fn new(list: Option<DeviceLister>) -> Self {
        Self {
            list,
            running: None,
            devices: Vec::new(),
            generation: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn seeded(devices: Vec<DeviceCapabilities>) -> Self {
        Self {
            list: None,
            running: None,
            devices,
            generation: 1,
        }
    }

    pub(crate) fn devices(&self) -> &[DeviceCapabilities] {
        &self.devices
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Starts a background enumeration when idle. Returns whether a new worker was started.
    pub(crate) fn request(&mut self) -> bool {
        if self.running.is_some() {
            return false;
        }
        let Some(list) = self.list.clone() else {
            return false;
        };
        let (send, receive) = mpsc::channel();
        match std::thread::Builder::new()
            .name("slktr-device-scan".into())
            .spawn(move || {
                let devices = list();
                let _ = send.send(devices);
            }) {
            Ok(_) => {
                self.running = Some(receive);
                true
            }
            Err(_) => false,
        }
    }

    /// Checks for a finished scan without waiting. Returns true when the cache was replaced.
    pub(crate) fn poll(&mut self) -> bool {
        let Some(running) = self.running.as_ref() else {
            return false;
        };
        match running.try_recv() {
            Ok(devices) => {
                self.running = None;
                self.devices = devices;
                self.generation = self.generation.saturating_add(1);
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.running = None;
                false
            }
        }
    }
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
    fn device_identity_survives_twins_and_renames() {
        // Identical interfaces stay separate and full duplex halves join.
        {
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

        // Listed outputs are found by id after a rename.
        {
            for device in enumerate(Scope::Outputs) {
                // Finding an ASIO device would load its driver.
                if device.id.is_empty() || AudioBackend::from_host(&device.host).is_asio() {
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

    #[test]
    fn older_saved_lists_and_backends_are_not_guessed() {
        // Only working asio drivers replace the guess in an older list.
        {
            let asio = |id: &str, outputs: u16, rates: &[u32]| DeviceCapabilities {
                host: "ASIOnew".to_owned(),
                sample_rates: rates.to_vec(),
                ..endpoint(id, "Reported name", 0, outputs)
            };
            // These must never be remembered: they would vanish from the list, or look ready.
            assert!(asio_problem(&asio("a", 0, &[48_000])).is_some());
            assert!(asio_problem(&asio("a", 2, &[96_000])).is_some());
            assert_eq!(asio_problem(&asio("a", 2, &[44_100])), None);
            assert_eq!(asio_problem(&asio("a", 8, &[44_100, 48_000])), None);

            // The list was made before the check, as when a scan overlaps it.
            let mut devices = [
                asio("a", 2, &[]),
                asio("b", 2, &[]),
                endpoint("a", "Speakers", 0, 2),
            ];
            devices[0].name = "Installed name".to_owned();
            let known = HashMap::from([("a".to_owned(), asio("a", 8, &[48_000]))]);
            fill_from(&mut devices, &known);
            assert_eq!(devices[0].output_channels, 8);
            assert_eq!(devices[0].name, "Installed name");
            assert!(!is_unchecked_asio(
                &devices[0].host,
                &devices[0].sample_rates
            ));
            assert!(is_unchecked_asio(
                &devices[1].host,
                &devices[1].sample_rates
            ));
            assert_eq!(devices[2], endpoint("a", "Speakers", 0, 2));
        }

        // A saved backend this build lacks is not found instead of guessed.
        {
            // `asio:` needs the opt-in SDK feature, and `asio_future:` no build has at all.
            #[cfg(not(all(windows, feature = "asio")))]
            assert!(find_output_device(&DeviceRef::with_id("asio:Gone", "Gone")).is_none());
            assert!(
                find_output_device(&DeviceRef::with_id("asionew:not-a-guid", "Broken")).is_none(),
                "a damaged driver ID must not load anything"
            );
            assert_eq!(
                backend_of(&DeviceRef::from_name("Voicemeeter Virtual ASIO")),
                AudioBackend::Wasapi,
                "a bare name never loads an ASIO driver"
            );
        }
    }

    #[test]
    fn background_scan_requests_are_non_blocking_coalesced_and_update_the_cache() {
        use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
        use std::sync::{Arc, Mutex, mpsc};
        use std::time::{Duration, Instant};

        let calls = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let scan_calls = calls.clone();
        let list: DeviceLister = Arc::new(move || {
            scan_calls.fetch_add(1, AtomicOrdering::SeqCst);
            let _ = started_tx.send(());
            let _ = release_rx
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .recv_timeout(Duration::from_secs(2));
            vec![endpoint("scanned", "Scanned Interface", 2, 4)]
        });
        let mut scan = DeviceScan::new(Some(list));

        let requested = Instant::now();
        assert!(scan.request(), "the first request starts a worker");
        assert!(
            requested.elapsed() < Duration::from_millis(250),
            "request blocked on host enumeration"
        );
        started_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("worker did not start");

        // Requests that overlap the blocked scan are folded into the one in flight.
        assert!(!scan.request());
        assert!(!scan.request());
        let polled = Instant::now();
        assert!(!scan.poll(), "poll must not wait for the running scan");
        assert!(polled.elapsed() < Duration::from_millis(50));
        assert!(scan.devices().is_empty());
        assert_eq!(scan.generation(), 0);
        assert_eq!(
            calls.load(AtomicOrdering::SeqCst),
            1,
            "overlapping requests started more than one scan"
        );

        release_tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !scan.poll() {
            assert!(Instant::now() < deadline, "background scan did not finish");
            std::thread::yield_now();
        }
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 1);
        assert_eq!(scan.generation(), 1);
        assert_eq!(scan.devices().len(), 1);
        assert_eq!(scan.devices()[0].name, "Scanned Interface");
    }
}
