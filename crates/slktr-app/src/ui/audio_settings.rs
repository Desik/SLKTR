//! The Audio Routing draft: output device, buffer size, and which channel pair every bus and
//! capture slot uses. `settings/audio_tab.rs` draws it.
//!
//! Edits stay in a draft until APPLY. Only fields that differ from the baseline are sent, so a
//! change made elsewhere meanwhile (quick selectors, CLI, MCP) is not reverted.

#![forbid(unsafe_code)]

use crate::State;
use slktr_core::asio_detect::AudioBackend;
use slktr_core::audio::routing::{AudioRoutingConfig, ChannelPair, DeviceRef, OutputAssignment};
use slktr_core::audio::track::{ENGINE_RATE, ENGINE_RATES};
use slktr_core::i18n::Text;
use slktr_core::i18n::reason;
use slktr_core::i18n::{TextKey, say};
use slktr_ipc::protocol::{
    AudioDevice, AudioDevicesParams, AudioDevicesResult, AudioSetParams, AudioStatusResult,
    HotplugState,
};

pub(super) const STANDARD_RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];
pub(super) const BUFFER_SIZES: [u32; 5] = [64, 128, 256, 512, 1024];

/// One row of the matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioMatrixSlot {
    Master,
    Cue,
    Booth,
    DeckA,
    DeckB,
    Mic,
}

impl AudioMatrixSlot {
    pub(super) const OUTPUTS: [Self; 3] = [Self::Master, Self::Cue, Self::Booth];
    pub(super) const INPUTS: [Self; 3] = [Self::DeckA, Self::DeckB, Self::Mic];

    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Master => 0,
            Self::Cue => 1,
            Self::Booth => 2,
            Self::DeckA => 3,
            Self::DeckB => 4,
            Self::Mic => 5,
        }
    }

    /// Matches `InputRoute::slot` for the capture slots.
    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Master => "master",
            Self::Cue => "cue",
            Self::Booth => "booth",
            Self::DeckA => "deck_a",
            Self::DeckB => "deck_b",
            Self::Mic => "mic",
        }
    }

    /// The name of the slot in both languages.
    pub(crate) fn name(self) -> Text {
        match self {
            Self::DeckA => TextKey::CommonDeckACaps.into(),
            Self::DeckB => TextKey::CommonDeckBCaps.into(),
            _ => self.caption().into(),
        }
    }

    pub(crate) const fn caption(self) -> &'static str {
        match self {
            Self::Master => "MASTER",
            Self::Cue => "CUE",
            Self::Booth => "BOOTH",
            Self::DeckA => "DECK A",
            Self::DeckB => "DECK B",
            Self::Mic => "MIC",
        }
    }

    pub(super) const fn is_input(self) -> bool {
        matches!(self, Self::DeckA | Self::DeckB | Self::Mic)
    }
}

pub(super) type Slot = AudioMatrixSlot;

/// The background check of a chosen ASIO driver. A driver that passed has its real channels and
/// rates in the device list, and no entry here.
#[derive(Clone, Debug, PartialEq, Eq)]
enum AsioCheck {
    Running,
    Failed(String),
}

/// What a slot's device selector can be set to.
#[derive(Clone, Debug, PartialEq, Eq)]
enum DeviceChoice {
    Off,
    /// The system default, or the master's device for Cue and Booth.
    Default,
    Device(DeviceRef),
}

#[derive(Clone, Debug)]
pub(crate) struct AudioRoutingUiState {
    pub(crate) draft: AudioRoutingConfig,
    /// The saved routing the draft started from. Changes are measured against this, not against the
    /// live status, which shows the substitute device during a fallback.
    baseline: AudioRoutingConfig,
    pub(super) devices: AudioDevicesResult,
    /// Slots moved off a pair that their device does not have: the old pair, then the new one.
    clamped: Vec<(Slot, ChannelPair, ChannelPair)>,
    /// Windows audio backend for the master output.
    pub(super) backend: AudioBackend,
    /// ASIO drivers being checked, or that failed, by device ID.
    asio_checks: Vec<(String, AsioCheck)>,
    pub(crate) error: Option<Text>,
    pub(crate) notice: Option<Text>,
}

/// Every stereo pair of a device. A mono device still has 1/2, which plays or feeds both sides.
fn channel_pairs(channels: u16) -> Vec<ChannelPair> {
    (0..(channels / 2).max(1))
        .map(|index| ChannelPair::new(index * 2))
        .collect()
}

fn pair_available(pair: ChannelPair, channels: u16) -> bool {
    pair.fits(channels) || (channels == 1 && pair == ChannelPair::CH_1_2)
}

fn device_ref(device: &AudioDevice) -> DeviceRef {
    if device.id.is_empty() {
        DeviceRef::from_name(&device.name)
    } else {
        DeviceRef::with_id(&device.id, &device.name)
    }
}

/// Compares by stable ID when both have one, so an old name-only setting equals the same device
/// picked from the list.
fn same_device(a: Option<&DeviceRef>, b: Option<&DeviceRef>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.matches(b.id.as_deref(), &b.name),
        _ => false,
    }
}

fn capitalized(message: &str) -> String {
    let mut chars = message.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

impl AudioRoutingUiState {
    /// A draft of `routing` with nothing edited. An empty device list is filled on first use.
    pub(crate) fn new(routing: AudioRoutingConfig, devices: AudioDevicesResult) -> Self {
        let mut ui = Self {
            draft: routing.clone(),
            baseline: routing,
            devices,
            clamped: Vec::new(),
            backend: AudioBackend::Wasapi,
            asio_checks: Vec::new(),
            error: None,
            notice: None,
        };
        ui.backend = ui.master_backend();
        ui.clamp_pairs();
        ui
    }

    /// Follows a routing change made elsewhere. Fields the user has not edited take the new value.
    pub(crate) fn sync(&mut self, current: &AudioRoutingConfig) {
        if self.baseline == *current {
            return;
        }
        let master_edited = self.draft.master != self.baseline.master;
        macro_rules! follow {
            ($($($field:ident).+ $([$index:literal])?),*) => {$(
                if self.draft.$($field).+ $([$index])? == self.baseline.$($field).+ $([$index])? {
                    self.draft.$($field).+ $([$index])? = current.$($field).+ $([$index])?.clone();
                }
            )*};
        }
        follow!(
            master,
            cue,
            booth,
            sample_rate,
            buffer_frames,
            decks[0],
            decks[1],
            mic
        );
        self.draft.booth_gain_tenth_db = current.booth_gain_tenth_db;
        self.baseline = current.clone();
        if !master_edited {
            self.backend = self.master_backend();
        }
    }

    /// Drops every edit and starts again from `routing`. Driver checks already made are kept.
    fn reset(&mut self, routing: AudioRoutingConfig, devices: AudioDevicesResult) {
        let checks = std::mem::take(&mut self.asio_checks);
        *self = Self::new(routing, devices);
        self.asio_checks = checks;
    }

    fn backend_of(device: &AudioDevice) -> AudioBackend {
        AudioBackend::from_host(&device.host)
    }

    /// The backend of the chosen master device, also while that device is not in the list.
    pub(super) fn master_backend(&self) -> AudioBackend {
        self.device(Slot::Master).map_or_else(
            || {
                self.draft
                    .master
                    .device
                    .as_ref()
                    .map_or(AudioBackend::Wasapi, crate::audio::devices::backend_of)
                    .or_available(AudioBackend::compiled())
            },
            Self::backend_of,
        )
    }

    /// An ASIO driver that was never loaded, so its channels are not known yet.
    pub(super) fn is_unchecked(device: &AudioDevice) -> bool {
        crate::audio::devices::is_unchecked_asio(&device.host, &device.sample_rates)
    }

    /// ASIO is selected, but no ASIO driver has been picked yet.
    pub(super) fn needs_driver(&self) -> bool {
        self.backend.is_asio() && self.master_backend() != self.backend
    }

    fn asio_check(&self, id: &str) -> Option<&AsioCheck> {
        self.asio_checks
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, check)| check)
    }

    pub(super) fn is_checking(&self) -> bool {
        self.device(Slot::Master)
            .is_some_and(|device| self.asio_check(&device.id) == Some(&AsioCheck::Running))
    }

    /// The chosen ASIO driver when it still has to be checked. Marks the check as running.
    fn begin_asio_check(&mut self) -> Option<DeviceRef> {
        let device = self.device(Slot::Master)?;
        if !Self::is_unchecked(device) || self.asio_check(&device.id).is_some() {
            return None;
        }
        let device = device_ref(device);
        self.asio_checks
            .push((device.id.clone()?, AsioCheck::Running));
        Some(device)
    }

    /// Takes the result of a driver check: real channels and rates, or why it does not work.
    pub(crate) fn finish_asio_check(
        &mut self,
        id: &str,
        result: Result<slktr_core::audio::routing::DeviceCapabilities, String>,
    ) {
        self.asio_checks.retain(|(known, _)| known != id);
        match result {
            Ok(checked) => {
                if let Some(device) = self.devices.devices.iter_mut().find(|known| known.id == id) {
                    device.output_channels = checked.output_channels;
                    device.sample_rates = checked.sample_rates;
                    device.buffer_frames_min = checked.buffer_frames_min;
                    device.buffer_frames_max = checked.buffer_frames_max;
                }
                self.clamp_pairs();
            }
            Err(error) => self
                .asio_checks
                .push((id.to_owned(), AsioCheck::Failed(error))),
        }
    }

    /// Moves every slot whose connected device lacks the chosen pair to one it has. A bus with no
    /// free pair stays as it is, and `channel_warning` explains it.
    fn clamp_pairs(&mut self) {
        for slot in Slot::OUTPUTS.into_iter().chain(Slot::INPUTS) {
            if self.missing_pair(slot).is_none() {
                continue;
            }
            let Some((_, old)) = Self::route(&self.draft, slot) else {
                continue;
            };
            let clash = self.resolved().validate().is_err();
            self.settle_pair(slot);
            if !clash && self.resolved().validate().is_err() {
                self.set_pair(slot, old);
            } else if let Some((_, new)) = Self::route(&self.draft, slot) {
                self.clamped.retain(|(known, ..)| *known != slot);
                self.clamped.push((slot, old, new));
            }
        }
    }

    /// Set when a slot's connected device lacks the chosen pair.
    fn missing_pair(&self, slot: Slot) -> Option<Text> {
        let (_, pair) = Self::route(&self.draft, slot)?;
        let device = self.device(slot)?;
        if Self::is_unchecked(device) {
            return None;
        }
        let channels = Self::channels_of(device, slot);
        (!pair_available(pair, channels)).then(|| {
            let (pair, device) = (pair.to_string(), &device.name);
            let slot_name = slot.name();
            if slot.is_input() {
                say::AudioPairMissingInput {
                    slot: slot_name,
                    pair,
                    device,
                    channels,
                }
                .say()
            } else {
                say::AudioPairMissingOutput {
                    slot: slot_name,
                    pair,
                    device,
                    channels,
                }
                .say()
            }
        })
    }

    /// The moved slots whose new pair the user has not changed since.
    fn still_clamped(&self) -> impl Iterator<Item = (Slot, ChannelPair, ChannelPair)> + '_ {
        self.clamped.iter().copied().filter(|(slot, _, new)| {
            Self::route(&self.draft, *slot).is_some_and(|(_, pair)| pair == *new)
        })
    }

    pub(super) fn draft_rate(&self) -> u32 {
        self.draft.sample_rate.unwrap_or(ENGINE_RATE)
    }

    fn device_supports_rate(device: &AudioDevice, rate: u32) -> bool {
        device.sample_rates.is_empty() || device.sample_rates.contains(&rate)
    }

    /// The chosen main device when it lists its rates and does not list `rate`.
    fn master_device_lacking_rate(&self, rate: u32) -> Option<&AudioDevice> {
        self.device(Slot::Master)
            .filter(|device| !Self::device_supports_rate(device, rate))
    }

    /// Why a rate chip cannot be chosen. A saved choice stays available so it can be seen.
    pub(super) fn rate_blocked_reason(&self, candidate: u32, current: u32) -> Option<Text> {
        if !ENGINE_RATES.contains(&candidate) {
            return Some(TextKey::AudioEngineRates.into());
        }
        if candidate == current {
            return None;
        }
        self.master_device_lacking_rate(candidate).map(|_| {
            say::AudioRateNotSupported {
                rate: rate_label(candidate),
            }
            .say()
        })
    }

    /// What the user should know about the chosen rate before APPLY. It does not stop APPLY.
    pub(super) fn rate_warning(&self) -> Option<Text> {
        let rate = self.draft_rate();
        if !ENGINE_RATES.contains(&rate) {
            return None;
        }
        let device = self.master_device_lacking_rate(rate)?;
        let other = ENGINE_RATES
            .iter()
            .copied()
            .find(|candidate| *candidate != rate)?;
        if !Self::device_supports_rate(device, other) {
            return None;
        }
        Some(
            say::AudioRateFallback {
                device: &device.name,
                rate: rate_label(rate),
                other: rate_label(other),
            }
            .say(),
        )
    }

    /// A main device that supports neither engine rate stops APPLY.
    fn device_rate_error(&self) -> Option<Text> {
        let device = self.device(Slot::Master)?;
        if device.sample_rates.is_empty()
            || ENGINE_RATES
                .iter()
                .any(|rate| device.sample_rates.contains(rate))
        {
            return None;
        }
        Some(
            say::AudioRateNoneSupported {
                device: &device.name,
            }
            .say(),
        )
    }

    /// What the user should know about channels before APPLY. It does not stop APPLY.
    pub(super) fn channel_warning(&self) -> Option<Text> {
        let moved: Vec<Text> = self
            .still_clamped()
            .map(|(slot, old, new)| {
                say::AudioPairMoved {
                    slot: slot.name(),
                    old: old.to_string(),
                    new: new.to_string(),
                }
                .say()
            })
            .collect();
        let mut lines = Vec::new();
        if !moved.is_empty() {
            lines.push(
                say::AudioPairsMoved {
                    pairs: Text::join(&moved, ", "),
                }
                .say(),
            );
        }
        lines.extend(
            Slot::OUTPUTS
                .into_iter()
                .chain(Slot::INPUTS)
                .filter(|slot| !self.touched(*slot))
                .filter_map(|slot| self.missing_pair(slot)),
        );
        (!lines.is_empty()).then(|| Text::join(&lines, " "))
    }

    /// Takes the latest device list after a background scan. The draft and any error stay, and
    /// the notice changes only when a device came or went.
    pub(crate) fn refresh_devices(&mut self, state: &State) {
        if let Some((summary, true)) = self.load_devices(state) {
            self.notice = Some(summary);
        }
    }

    /// The user's own RESCAN: clears the error and always says what the scan found.
    pub(crate) fn rescan_devices(&mut self, state: &State) {
        self.error = None;
        if let Some((summary, _)) = self.load_devices(state) {
            self.notice = Some(summary);
        }
    }

    /// Scans the hardware again. Returns what to say about it, and whether a device came or went.
    /// The first list is not a change to report.
    fn load_devices(&mut self, state: &State) -> Option<(Text, bool)> {
        let next = state.ipc_audio_devices(AudioDevicesParams { refresh: true });
        let missing_from = |from: &[AudioDevice], other: &[AudioDevice]| -> Vec<String> {
            from.iter()
                .filter(|device| {
                    !other
                        .iter()
                        .any(|known| known.id == device.id && known.name == device.name)
                })
                .map(|device| device.name.clone())
                .collect()
        };
        if self.devices.devices.is_empty() {
            self.devices = next;
            self.clamp_pairs();
            return None;
        }
        let added = missing_from(&next.devices, &self.devices.devices);
        let removed = missing_from(&self.devices.devices, &next.devices);
        let changed = !added.is_empty() || !removed.is_empty();
        let mut summary = Text::default();
        if !added.is_empty() {
            summary = say::AudioConnectedText {
                devices: added.join(", "),
            }
            .say();
        }
        if !removed.is_empty() {
            summary.push(
                say::AudioDisconnected {
                    devices: removed.join(", "),
                }
                .say(),
            );
        }
        if !changed {
            summary.push(TextKey::AudioNoDeviceChanges);
        }
        let count = |channels: fn(&AudioDevice) -> u16| {
            next.devices
                .iter()
                .filter(|device| channels(device) > 0)
                .count()
        };
        summary.push(
            say::AudioDevicesAvailable {
                outputs: count(|device| device.output_channels),
                inputs: count(|device| device.input_channels),
            }
            .say(),
        );
        self.devices = next;
        self.clamp_pairs();
        Some((summary, changed))
    }

    /// Pairs moved by `clamp_pairs` are not the user's edits, so losing them needs no warning.
    pub(crate) fn has_unapplied_edits(&self) -> bool {
        let mut modal = self.clone();
        for (slot, old, _) in self.still_clamped() {
            modal.set_pair(slot, old);
        }
        !modal.changed_params().is_empty()
    }

    // ── Reading the draft ───────────────────────────────────────────────────────────────

    /// A slot's device and pair, or `None` when the bus is off.
    pub(super) fn route(
        config: &AudioRoutingConfig,
        slot: Slot,
    ) -> Option<(Option<&DeviceRef>, ChannelPair)> {
        match slot {
            Slot::Master => Some((config.master.device.as_ref(), config.master.pair)),
            Slot::Cue => config
                .cue
                .as_ref()
                .map(|cue| (cue.device.as_ref(), cue.pair)),
            Slot::Booth => config
                .booth
                .as_ref()
                .map(|booth| (booth.device.as_ref(), booth.pair)),
            Slot::DeckA => Some((config.decks[0].device.as_ref(), config.decks[0].pair)),
            Slot::DeckB => Some((config.decks[1].device.as_ref(), config.decks[1].pair)),
            Slot::Mic => Some((config.mic.device.as_ref(), config.mic.pair)),
        }
    }

    /// The connected device a slot would use, following the master's device and system defaults.
    pub(super) fn device(&self, slot: Slot) -> Option<&AudioDevice> {
        let (wanted, _) = Self::route(&self.draft, slot)?;
        if wanted.is_none() && matches!(slot, Slot::Cue | Slot::Booth) {
            return self.device(Slot::Master);
        }
        self.devices
            .devices
            .iter()
            .filter(|device| Self::channels_of(device, slot) > 0)
            .find(|device| match wanted {
                Some(wanted) => wanted.matches(Some(&device.id), &device.name),
                None if slot.is_input() => device.default_input,
                None => device.default_output,
            })
    }

    /// The connected device the system picks for a slot that uses the system default.
    fn default_device(&self, slot: Slot) -> Option<&AudioDevice> {
        self.devices
            .devices
            .iter()
            .filter(|device| Self::channels_of(device, slot) > 0)
            .find(|device| {
                if slot.is_input() {
                    device.default_input
                } else {
                    device.default_output
                }
            })
    }

    const fn channels_of(device: &AudioDevice, slot: Slot) -> u16 {
        if slot.is_input() {
            device.input_channels
        } else {
            device.output_channels
        }
    }

    fn channels(&self, slot: Slot) -> Option<u16> {
        self.device(slot)
            .filter(|device| !Self::is_unchecked(device))
            .map(|device| Self::channels_of(device, slot))
    }

    /// The pairs to offer. A chosen pair the device lacks stays in the list, so it can be seen.
    pub(super) fn pair_options(&self, slot: Slot) -> Vec<ChannelPair> {
        let mut pairs = channel_pairs(self.channels(slot).unwrap_or(2));
        if let Some((_, pair)) = Self::route(&self.draft, slot)
            && !pairs.contains(&pair)
        {
            pairs.push(pair);
        }
        pairs
    }

    fn device_options(&self, slot: Slot) -> Vec<DeviceChoice> {
        let follows_master = matches!(slot, Slot::Cue | Slot::Booth);
        let master = self.device(Slot::Master);
        let mut options = Vec::new();
        if follows_master {
            options.push(DeviceChoice::Off);
        }
        // Only the master can use ASIO. Cue and Booth reach the same driver with Same as Master.
        let backend = if slot == Slot::Master {
            self.backend
        } else {
            AudioBackend::Wasapi
        };
        // System Default is a Windows Audio device.
        if !backend.is_asio() {
            options.push(DeviceChoice::Default);
        }
        options.extend(
            self.devices
                .devices
                .iter()
                .filter(|device| Self::channels_of(device, slot) > 0)
                .filter(|device| !(follows_master && master == Some(*device)))
                .filter(|device| Self::backend_of(device) == backend)
                .map(|device| DeviceChoice::Device(device_ref(device))),
        );
        options
    }

    /// Dropdown rows for a slot: each label in option order, and whether it is the active choice.
    pub(crate) fn dropdown_options(&self, slot: AudioMatrixSlot) -> Vec<(Text, bool)> {
        let current = Self::route(&self.draft, slot);
        self.device_options(slot)
            .into_iter()
            .map(|choice| match choice {
                DeviceChoice::Off => (TextKey::AudioOff.into(), current.is_none()),
                DeviceChoice::Default => {
                    let label = if matches!(slot, Slot::Cue | Slot::Booth) {
                        TextKey::AudioSameAsMaster.into()
                    } else {
                        match self.default_device(slot) {
                            Some(device) => say::AudioSystemDefaultIs {
                                device: &device.name,
                                channels: Self::channels_of(device, slot),
                            }
                            .say(),
                            None => TextKey::CommonSystemDefault.into(),
                        }
                    };
                    (label, matches!(current, Some((None, _))))
                }
                DeviceChoice::Device(device) => {
                    let connected = self
                        .devices
                        .devices
                        .iter()
                        .find(|known| device.matches(Some(&known.id), &known.name));
                    let label = match connected {
                        Some(known) => self.describe(known, slot),
                        None => device.name.clone().into(),
                    };
                    let active = matches!(
                        current,
                        Some((Some(selected), _))
                            if same_device(Some(&device), Some(selected))
                    );
                    (label, active)
                }
            })
            .collect()
    }

    /// Chooses one dropdown row by its position in `device_options`.
    pub(crate) fn select_device_option(&mut self, slot: AudioMatrixSlot, index: usize) {
        if let Some(choice) = self.device_options(slot).get(index).cloned() {
            if let DeviceChoice::Device(DeviceRef { id: Some(id), .. }) = &choice {
                // Picking a failed driver again tries it again.
                self.asio_checks
                    .retain(|(known, check)| known != id || *check == AsioCheck::Running);
            }
            self.set_device(slot, choice);
        }
        self.error = None;
        self.notice = None;
    }

    /// The draft with System Default replaced by the device it means today, so a bus that names
    /// that device outright counts as sharing it.
    fn resolved(&self) -> AudioRoutingConfig {
        let mut config = self.draft.clone();
        if config.master.device.is_none() {
            config.master.device = self.device(Slot::Master).map(device_ref);
        }
        config
    }

    /// Whether the user changed what this slot plays or records.
    fn touched(&self, slot: Slot) -> bool {
        let unchanged = match (
            Self::route(&self.draft, slot),
            Self::route(&self.baseline, slot),
        ) {
            (Some((device, pair)), Some((old_device, old_pair))) => {
                pair == old_pair
                    && same_device(device, old_device)
                    && (device.is_some()
                        || !matches!(slot, Slot::Cue | Slot::Booth)
                        || !self.touched(Slot::Master))
            }
            (None, None) => true,
            _ => false,
        };
        !unchanged
    }

    /// What stops APPLY, in words for the user.
    ///
    /// A pair the device lacks is only reported for slots the user changed: saved routing for an
    /// unplugged interface must not block an unrelated edit, and the engine handles it.
    pub(crate) fn validation_error(&self) -> Option<Text> {
        let rate = self.draft_rate();
        if !ENGINE_RATES.contains(&rate) {
            return Some(TextKey::AudioChooseEngineRate.into());
        }
        if self.needs_driver() {
            return Some(TextKey::AudioChooseAsioRow.into());
        }
        if self.touched(Slot::Master)
            && let Some(device) = self.device(Slot::Master)
            && Self::is_unchecked(device)
        {
            return Some(match self.asio_check(&device.id) {
                Some(AsioCheck::Failed(error)) => say::AudioDriverUnusable {
                    device: &device.name,
                    error: reason(error),
                }
                .say(),
                _ => say::AudioCheckingDevice {
                    device: &device.name,
                }
                .say(),
            });
        }
        if let Some(problem) = self.device_rate_error() {
            return Some(problem);
        }
        for slot in Slot::OUTPUTS.into_iter().chain(Slot::INPUTS) {
            if self.touched(slot)
                && let Some(problem) = self.missing_pair(slot)
            {
                return Some(problem);
            }
        }
        self.resolved()
            .validate()
            .err()
            .map(|error| reason(&format!("{}.", capitalized(&error))))
    }

    /// How `audio.set` should be told about a device. It looks names and IDs up in the same list,
    /// and keeps an unknown value as the name, so the name is used unless it is ambiguous or
    /// reads as "use the default".
    fn device_param(&self, device: Option<&DeviceRef>) -> String {
        let Some(device) = device else {
            return "default".to_owned();
        };
        let name = device.name.trim();
        let ambiguous = name.is_empty()
            || name != device.name
            || name.eq_ignore_ascii_case("default")
            || name.eq_ignore_ascii_case("system default")
            || self
                .devices
                .devices
                .iter()
                .filter(|known| known.name == device.name)
                .count()
                > 1;
        match &device.id {
            Some(id) if ambiguous => id.clone(),
            _ => device.name.clone(),
        }
    }

    /// The changed fields, or `None` when there is nothing to do.
    ///
    /// With no edits but an output that is not `Ready`, this resends the master pair as it is.
    /// That changes no setting and makes the engine try the wanted devices again.
    pub(crate) fn build_audio_set_params(
        &self,
        status: &AudioStatusResult,
    ) -> Option<AudioSetParams> {
        let mut params = self.changed_params();
        if params.is_empty() && status.hotplug != HotplugState::Ready {
            params.master_pair = Some(self.draft.master.pair.label());
        }
        (!params.is_empty()).then_some(params)
    }

    pub(super) fn changed_params(&self) -> AudioSetParams {
        let changes = |slot: Slot| -> (Option<String>, Option<String>) {
            let old = Self::route(&self.baseline, slot);
            let Some((device, pair)) = Self::route(&self.draft, slot) else {
                return (None, old.map(|_| "off".to_owned()));
            };
            let device_changed = match old {
                Some((old_device, _)) => !same_device(device, old_device),
                None => device.is_some(),
            };
            let pair_changed = old.is_none_or(|(_, old_pair)| old_pair != pair);
            (
                device_changed.then(|| self.device_param(device)),
                pair_changed.then(|| pair.label()),
            )
        };
        let (output_device, master_pair) = changes(Slot::Master);
        let (cue_device, cue_pair) = changes(Slot::Cue);
        let (booth_device, booth_pair) = changes(Slot::Booth);
        let (deck_a_input_device, deck_a_input_pair) = changes(Slot::DeckA);
        let (deck_b_input_device, deck_b_input_pair) = changes(Slot::DeckB);
        let (mic_input_device, mic_input_pair) = changes(Slot::Mic);
        let draft_rate = self.draft_rate();
        let baseline_rate = self.baseline.sample_rate.unwrap_or(ENGINE_RATE);
        AudioSetParams {
            output_device,
            sample_rate: (draft_rate != baseline_rate).then_some(draft_rate),
            buffer_frames: self
                .draft
                .buffer_frames
                .filter(|_| self.draft.buffer_frames != self.baseline.buffer_frames),
            master_pair,
            cue_pair,
            cue_device,
            booth_pair,
            booth_device,
            deck_a_input_device,
            deck_a_input_pair,
            deck_b_input_device,
            deck_b_input_pair,
            mic_input_device,
            mic_input_pair,
            ..Default::default()
        }
    }

    // ── Editing the draft ───────────────────────────────────────────────────────────────

    /// Switches the master output between WASAPI and ASIO. Leaving ASIO returns to System Default.
    /// Entering it only picks a driver when there is just one: each driver is loaded when chosen,
    /// so SLKTR does not guess which one the user wants.
    pub(crate) fn set_backend(&mut self, backend: AudioBackend) {
        if self.backend == backend {
            self.error = None;
            self.notice = None;
            return;
        }
        self.backend = backend;
        self.error = None;
        self.notice = None;
        if self.master_backend() == backend {
            return;
        }
        if !backend.is_asio() {
            self.set_device(Slot::Master, DeviceChoice::Default);
            return;
        }
        if let [only] = self.device_options(Slot::Master).as_slice() {
            let only = only.clone();
            self.set_device(Slot::Master, only);
        }
    }

    fn set_route(&mut self, slot: Slot, device: Option<DeviceRef>, pair: ChannelPair) {
        let draft = &mut self.draft;
        match slot {
            Slot::Master => draft.master = OutputAssignment { device, pair },
            Slot::Cue => draft.cue = Some(OutputAssignment { device, pair }),
            Slot::Booth => draft.booth = Some(OutputAssignment { device, pair }),
            Slot::DeckA | Slot::DeckB | Slot::Mic => {
                let input = match slot {
                    Slot::DeckA => &mut draft.decks[0],
                    Slot::DeckB => &mut draft.decks[1],
                    _ => &mut draft.mic,
                };
                input.device = device;
                input.pair = pair;
            }
        }
    }

    pub(crate) fn set_pair(&mut self, slot: Slot, pair: ChannelPair) {
        if let Some((device, _)) = Self::route(&self.draft, slot) {
            let device = device.cloned();
            self.set_route(slot, device, pair);
        }
    }

    fn set_device(&mut self, slot: Slot, choice: DeviceChoice) {
        let device = match choice {
            DeviceChoice::Off => {
                match slot {
                    Slot::Cue => self.draft.cue = None,
                    Slot::Booth => self.draft.booth = None,
                    _ => {}
                }
                return;
            }
            DeviceChoice::Default => None,
            DeviceChoice::Device(device) => Some(device),
        };
        let pair = Self::route(&self.draft, slot).map_or(ChannelPair::CH_1_2, |(_, pair)| pair);
        self.set_route(slot, device, pair);
        self.settle_pair(slot);
    }

    /// Moves a slot to the first pair its new device has, for Cue and Booth the first free one.
    /// With no free pair the clash stays, and `validation_error` explains it.
    fn settle_pair(&mut self, slot: Slot) {
        let Some(channels) = self.channels(slot) else {
            return;
        };
        let usable = |modal: &Self| {
            Self::route(&modal.draft, slot).is_some_and(|(_, pair)| {
                pair_available(pair, channels)
                    && (!matches!(slot, Slot::Cue | Slot::Booth)
                        || modal.resolved().validate().is_ok())
            })
        };
        if usable(self) {
            return;
        }
        for pair in channel_pairs(channels) {
            self.set_pair(slot, pair);
            if usable(self) {
                return;
            }
        }
        self.set_pair(slot, ChannelPair::CH_1_2);
    }

    // ── Captions ────────────────────────────────────────────────────────────────────────

    /// A listed device with its channels, once they are known.
    fn describe(&self, device: &AudioDevice, slot: Slot) -> Text {
        if !Self::is_unchecked(device) {
            return format!("{} · {} ch", device.name, Self::channels_of(device, slot)).into();
        }
        match self.asio_check(&device.id) {
            Some(AsioCheck::Running) => say::AudioDeviceChecking {
                device: &device.name,
            }
            .say(),
            Some(AsioCheck::Failed(_)) => say::AudioDeviceNotAvailable {
                device: &device.name,
            }
            .say(),
            None => device.name.clone().into(),
        }
    }

    pub(crate) fn device_caption(&self, slot: Slot) -> Text {
        if slot == Slot::Master && self.needs_driver() {
            return if self.device_options(slot).is_empty() {
                TextKey::AudioNoAsioDrivers.into()
            } else {
                TextKey::AudioChooseAsioDriver.into()
            };
        }
        let Some((wanted, _)) = Self::route(&self.draft, slot) else {
            return TextKey::AudioOff.into();
        };
        if let Some(wanted) = wanted {
            return match self.device(slot) {
                Some(device) => self.describe(device, slot),
                None => say::AudioDeviceNotConnected {
                    device: &wanted.name,
                }
                .say(),
            };
        }
        if matches!(slot, Slot::Cue | Slot::Booth) {
            return TextKey::AudioSameAsMaster.into();
        }
        match self.default_device(slot) {
            Some(device) => say::AudioSystemDefaultIs {
                device: &device.name,
                channels: Self::channels_of(device, slot),
            }
            .say(),
            None => TextKey::CommonSystemDefault.into(),
        }
    }
}

pub(super) fn rate_label(rate: u32) -> String {
    format!("{} kHz", f64::from(rate) / 1000.0)
}

pub(super) fn buffer_hint(frames: Option<u32>, rate: u32) -> Text {
    match frames {
        None => TextKey::AudioBufferAutomatic.into(),
        Some(frames) => say::AudioBufferFrames {
            frames,
            ms: format!("{:.1}", f64::from(frames) * 1000.0 / f64::from(rate)),
        }
        .say(),
    }
}

pub(super) fn rate_mismatch_note(chosen: u32, real: u32) -> Option<Text> {
    (ENGINE_RATES.contains(&chosen) && chosen != real).then(|| {
        say::AudioRateMismatch {
            chosen: rate_label(chosen),
            real: rate_label(real),
        }
        .say()
    })
}

impl State {
    /// Starts the Audio Routing draft again from the saved routing.
    pub(crate) fn reload_audio_routing_ui(&mut self) {
        let devices = self.ipc_audio_devices(AudioDevicesParams { refresh: false });
        let routing = self.settings.audio_routing.clone();
        self.audio_routing_ui.reset(routing, devices);
    }

    /// Keeps the draft in step with routing changed by a quick selector, the CLI or MCP.
    pub(crate) fn sync_audio_routing_ui(&mut self) {
        self.audio_routing_ui.sync(&self.settings.audio_routing);
    }

    /// APPLY. The draft keeps the reason when the settings are refused.
    pub(crate) fn apply_audio_routing_draft(&mut self) {
        self.sync_audio_routing_ui();
        let ui = &self.audio_routing_ui;
        let result = match ui.validation_error() {
            Some(error) => Err(error),
            None => match ui.build_audio_set_params(&self.ipc_audio_status()) {
                None => Ok(TextKey::AudioUnchanged.into()),
                Some(params) => {
                    let mut changed = false;
                    // Pressing APPLY is the user's go-ahead, also while a deck plays.
                    let params = AudioSetParams {
                        force: Some(true),
                        ..params
                    };
                    self.ipc_audio_set(params, &mut changed)
                        .map(|_| {
                            say::AudioApplied {
                                status: reason(&self.output_status),
                            }
                            .say()
                        })
                        .map_err(|error| reason(&error.message))
                }
            },
        };
        match result {
            Ok(status) => {
                self.close_dropdown();
                self.reload_audio_routing_ui();
                self.status = status;
            }
            Err(error) => {
                self.diagnostics_log.error(
                    crate::diagnostics::LogCategory::Audio,
                    format!("Audio settings were not applied: {}", error.en()),
                );
                self.audio_routing_ui.error = Some(error);
            }
        }
    }

    /// RESCAN DEVICES: audio devices and MIDI controllers.
    pub(crate) fn rescan_audio_routing(&mut self) {
        let mut ui = self.audio_routing_ui.clone();
        ui.rescan_devices(self);
        self.audio_routing_ui = ui;
        self.rescan_midi();
    }

    /// Changes the booth trim at once. `save` also writes the settings file.
    pub(crate) fn set_booth_gain(&mut self, db: f32, save: bool) {
        self.settings.audio_routing.set_booth_gain_db(db);
        self.engine
            .set_booth_gain_db(self.settings.audio_routing.booth_gain_db());
        self.sync_audio_routing_ui();
        if save && !cfg!(test) {
            let _ = crate::preset::save_settings(&self.settings);
        }
    }

    pub(crate) fn edit_audio_settings(&mut self, edit: impl FnOnce(&mut AudioRoutingUiState)) {
        self.sync_audio_routing_ui();
        let skips_asio = self.engine.skips_asio();
        let ui = &mut self.audio_routing_ui;
        ui.error = None;
        ui.notice = None;
        edit(ui);
        // The check loads the driver. One that ended an earlier launch waits for APPLY.
        if skips_asio
            && same_device(
                ui.draft.master.device.as_ref(),
                ui.baseline.master.device.as_ref(),
            )
        {
            return;
        }
        if let Some(driver) = ui.begin_asio_check() {
            self.check_asio_driver(driver);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, name: &str, inputs: u16, outputs: u16) -> AudioDevice {
        AudioDevice {
            id: id.to_owned(),
            name: name.to_owned(),
            host: "test".to_owned(),
            input_channels: inputs,
            output_channels: outputs,
            default_input: id == "main",
            default_output: id == "main",
            sample_rates: vec![44_100, 48_000],
            buffer_frames_min: None,
            buffer_frames_max: None,
        }
    }

    fn modal(routing: AudioRoutingConfig) -> AudioRoutingUiState {
        AudioRoutingUiState::new(
            routing,
            AudioDevicesResult {
                generation: 1,
                devices: vec![
                    device("main", "Interface", 6, 6),
                    device("twin-1", "Twin", 2, 2),
                    device("twin-2", "Twin", 2, 2),
                    device("phones", "Headphones", 0, 2),
                ],
            },
        )
    }

    fn status(hotplug: HotplugState) -> AudioStatusResult {
        AudioStatusResult {
            running: true,
            output: None,
            output_id: None,
            system_default: None,
            engine_sample_rate: ENGINE_RATE,
            device_sample_rate: ENGINE_RATE,
            buffer_frames: None,
            output_latency_ms: None,
            full_duplex: false,
            booth_gain_db: 0.0,
            routes: Vec::new(),
            inputs: Vec::new(),
            hotplug,
            device_generation: 1,
            xruns: 0,
            last_error: None,
        }
    }

    fn output(device: Option<DeviceRef>, pair: ChannelPair) -> Option<OutputAssignment> {
        Some(OutputAssignment { device, pair })
    }

    #[test]
    fn channel_pairs_stay_valid_without_collisions() {
        // Pair list covers whole pairs and keeps a missing choice visible.
        {
            let labels = |channels| -> Vec<String> {
                channel_pairs(channels)
                    .into_iter()
                    .map(ChannelPair::label)
                    .collect()
            };
            assert_eq!(labels(6), ["1/2", "3/4", "5/6"]);
            assert_eq!(labels(5), ["1/2", "3/4"]);
            assert_eq!(labels(1), ["1/2"], "a mono input feeds both sides");
            assert_eq!(channel_pairs(u16::MAX).len(), 32_767);

            let mut modal = modal(AudioRoutingConfig::default());
            modal.draft.master.pair = ChannelPair::new(8);
            assert!(
                modal
                    .pair_options(Slot::Master)
                    .contains(&ChannelPair::new(8))
            );
        }

        // Collisions are found through system default and devices settle on free pairs.
        {
            let mut modal = modal(AudioRoutingConfig::default());
            assert_eq!(modal.validation_error(), None);

            // The master is on System Default, which is this very device.
            let interface = DeviceRef::with_id("main", "Interface");
            modal.draft.cue = output(Some(interface), ChannelPair::CH_1_2);
            assert!(modal.draft.validate().is_ok(), "core cannot know this");
            assert!(modal.validation_error().is_some());

            modal.set_device(Slot::Cue, DeviceChoice::Default);
            modal.set_device(Slot::Booth, DeviceChoice::Default);
            assert_eq!(modal.draft.cue.as_ref().unwrap().pair, ChannelPair::CH_3_4);
            assert_eq!(
                modal.draft.booth.as_ref().unwrap().pair,
                ChannelPair::CH_5_6
            );
            assert_eq!(modal.validation_error(), None);

            modal.set_pair(Slot::Booth, ChannelPair::CH_3_4);
            assert!(modal.validation_error().is_some());

            // A stereo master leaves no room for the buses that follow it.
            modal.set_device(
                Slot::Master,
                DeviceChoice::Device(DeviceRef::with_id("phones", "Headphones")),
            );
            assert!(modal.validation_error().unwrap().en().contains("CUE"));
        }

        // Saved routing for missing channels does not block other edits.
        {
            let mut routing = AudioRoutingConfig::default();
            routing.decks[1].device = Some(DeviceRef::with_id("twin-1", "Twin"));
            routing.decks[1].pair = ChannelPair::CH_5_6;
            let mut modal = modal(routing);
            assert_eq!(modal.validation_error(), None);
            modal.set_pair(Slot::DeckB, ChannelPair::CH_3_4);
            assert!(modal.validation_error().unwrap().en().contains("DECK B"));
        }

        // Deck B is saved on 3/4 by default, which a stereo interface does not have.
        {
            let stereo = || AudioDevicesResult {
                generation: 1,
                devices: vec![device("main", "Stereo", 2, 2)],
            };
            let mut modal = AudioRoutingUiState::new(AudioRoutingConfig::default(), stereo());
            assert_eq!(modal.draft.decks[1].pair, ChannelPair::CH_1_2);
            assert_eq!(modal.pair_options(Slot::DeckB), [ChannelPair::CH_1_2]);
            assert!(modal.channel_warning().unwrap().en().contains("DECK B"));
            assert_eq!(modal.validation_error(), None);
            assert!(!modal.has_unapplied_edits(), "the user changed nothing");
            let params = modal.build_audio_set_params(&status(HotplugState::Ready));
            assert_eq!(params.unwrap().deck_b_input_pair.as_deref(), Some("1/2"));
            modal.set_device(Slot::Mic, DeviceChoice::Device(DeviceRef::from_name("X")));
            assert!(modal.has_unapplied_edits());

            // Moving Cue to the only pair would take the master's channels, so it stays and warns.
            let routing = AudioRoutingConfig {
                cue: output(None, ChannelPair::CH_3_4),
                ..Default::default()
            };
            let modal = AudioRoutingUiState::new(routing, stereo());
            assert_eq!(modal.draft.cue.as_ref().unwrap().pair, ChannelPair::CH_3_4);
            assert!(
                modal
                    .channel_warning()
                    .unwrap()
                    .en()
                    .contains("CUE is set to")
            );
            assert_eq!(modal.validation_error(), None);
        }
    }

    #[test]
    fn apply_sends_only_changes_and_keeps_draft_edits() {
        // B6: a quick selector must not be undone by an older draft, nor undo the user's edits.
        {
            let mut ui = modal(AudioRoutingConfig::default());
            ui.draft.buffer_frames = Some(256);
            let mut saved = AudioRoutingConfig::default();
            saved.mic.device = Some(DeviceRef::from_name("Headset"));
            ui.sync(&saved);
            assert_eq!(ui.draft.mic.device, saved.mic.device);
            assert_eq!(
                ui.build_audio_set_params(&status(HotplugState::Ready)),
                Some(AudioSetParams {
                    buffer_frames: Some(256),
                    ..Default::default()
                })
            );
        }

        // Only changed fields are sent.
        {
            let ready = status(HotplugState::Ready);
            let routing = AudioRoutingConfig {
                // Saved by an older version, without an ID.
                cue: output(
                    Some(DeviceRef::from_name("Headphones")),
                    ChannelPair::CH_1_2,
                ),
                booth: output(None, ChannelPair::CH_3_4),
                ..Default::default()
            };
            let mut modal = modal(routing);
            assert_eq!(modal.build_audio_set_params(&ready), None);
            modal.set_device(
                Slot::Cue,
                DeviceChoice::Device(DeviceRef::with_id("phones", "Headphones")),
            );
            modal.draft.sample_rate = Some(ENGINE_RATE);
            assert_eq!(
                modal.build_audio_set_params(&ready),
                None,
                "the same settings, written differently"
            );
            assert_eq!(
                modal.build_audio_set_params(&status(HotplugState::Lost)),
                Some(AudioSetParams {
                    master_pair: Some("1/2".to_owned()),
                    ..Default::default()
                }),
                "APPLY retries a lost output"
            );

            modal.set_device(Slot::Cue, DeviceChoice::Default);
            modal.set_device(Slot::Booth, DeviceChoice::Off);
            modal.set_device(
                Slot::DeckA,
                DeviceChoice::Device(DeviceRef::with_id("twin-2", "Twin")),
            );
            modal.draft.buffer_frames = Some(256);
            assert_eq!(
                modal.build_audio_set_params(&ready),
                Some(AudioSetParams {
                    buffer_frames: Some(256),
                    cue_device: Some("default".to_owned()),
                    cue_pair: Some("5/6".to_owned()),
                    booth_pair: Some("off".to_owned()),
                    deck_a_input_device: Some("twin-2".to_owned()),
                    ..Default::default()
                })
            );
        }

        // APPLY is a deliberate choice, so the `audio.set` guard for playing decks must not stop it.
        {
            let mut state = State::new();
            state.engine.load_demo_deck(0).unwrap();
            state.engine.play_deck(0);
            state.open_settings(crate::ui::settings::SettingsTab::Audio);
            state.edit_audio_settings(|ui| ui.draft.buffer_frames = Some(1024));
            state.apply_audio_routing_draft();
            assert_eq!(state.audio_routing_ui.error, None);
            assert_eq!(state.settings.audio_routing.buffer_frames, Some(1024));
        }
    }

    fn hosted_device(id: &str, name: &str, host: &str, inputs: u16, outputs: u16) -> AudioDevice {
        let mut device = device(id, name, inputs, outputs);
        device.host = host.to_owned();
        device
    }

    /// Two ASIO drivers as SLKTR lists them before loading either: stereo, with no rates.
    fn asio_modal(routing: AudioRoutingConfig) -> AudioRoutingUiState {
        let unchecked = |id: &str, name: &str| {
            let mut device = hosted_device(id, name, "ASIOnew", 0, 2);
            device.sample_rates.clear();
            device
        };
        AudioRoutingUiState::new(
            routing,
            AudioDevicesResult {
                generation: 1,
                devices: vec![
                    hosted_device("main", "Speakers", "WASAPI", 0, 2),
                    unchecked("asionew:1", "Studio ASIO"),
                    unchecked("asionew:2", "Laptop ASIO"),
                ],
            },
        )
    }

    fn checked(channels: u16) -> slktr_core::audio::routing::DeviceCapabilities {
        slktr_core::audio::routing::DeviceCapabilities {
            id: String::new(),
            name: String::new(),
            host: "ASIOnew".to_owned(),
            input_channels: 0,
            output_channels: channels,
            default_input: false,
            default_output: false,
            sample_rates: vec![44_100, 48_000],
            buffer_frames_min: Some(64),
            buffer_frames_max: Some(1024),
        }
    }

    #[test]
    fn asio_and_backend_choices_are_checked_and_kept() {
        // Asio drivers are picked by the user and checked before apply.
        {
            let mut modal = asio_modal(AudioRoutingConfig::default());
            assert_eq!(modal.backend, AudioBackend::Wasapi, "WASAPI is the default");
            let speakers: [(Text, bool); 2] = [
                (
                    say::AudioSystemDefaultIs {
                        device: "Speakers",
                        channels: 2,
                    }
                    .say(),
                    true,
                ),
                ("Speakers · 2 ch".into(), false),
            ];
            assert_eq!(modal.dropdown_options(AudioMatrixSlot::Master), speakers);
            assert!(
                modal
                    .dropdown_options(AudioMatrixSlot::Cue)
                    .iter()
                    .all(|(label, _)| !label.en().contains("ASIO")),
                "a second ASIO driver is not offered for Cue"
            );

            // Switching lists the drivers but loads none, and APPLY waits for a choice.
            modal.set_backend(AudioBackend::AsioNew);
            assert_eq!(modal.draft.master.device, None);
            assert_eq!(modal.begin_asio_check(), None);
            assert_eq!(
                modal.device_caption(Slot::Master).en(),
                "Choose an ASIO driver"
            );
            assert!(
                modal
                    .validation_error()
                    .unwrap()
                    .en()
                    .contains("Choose an ASIO")
            );
            assert_eq!(
                modal.dropdown_options(AudioMatrixSlot::Master),
                [("Studio ASIO".into(), false), ("Laptop ASIO".into(), false),]
            );

            // Only the picked driver is checked, once. APPLY stays off until it answers.
            modal.select_device_option(AudioMatrixSlot::Master, 0);
            let driver = modal.begin_asio_check().unwrap();
            assert_eq!(driver, DeviceRef::with_id("asionew:1", "Studio ASIO"));
            assert_eq!(
                modal.begin_asio_check(),
                None,
                "the check is already running"
            );
            assert!(modal.validation_error().unwrap().en().contains("Checking"));

            modal.finish_asio_check("asionew:1", Err("it has no outputs".to_owned()));
            assert!(
                modal
                    .validation_error()
                    .unwrap()
                    .en()
                    .contains("no outputs")
            );
            assert_eq!(
                modal.begin_asio_check(),
                None,
                "a failure is not retried alone"
            );
            modal.select_device_option(AudioMatrixSlot::Master, 0);
            assert!(
                modal.begin_asio_check().is_some(),
                "picking it again retries"
            );

            modal.finish_asio_check("asionew:1", Ok(checked(8)));
            assert_eq!(modal.validation_error(), None);
            assert_eq!(
                modal.device_caption(Slot::Master).en(),
                "Studio ASIO · 8 ch"
            );
            assert_eq!(modal.pair_options(Slot::Master).len(), 4);

            modal.set_backend(AudioBackend::Wasapi);
            assert_eq!(
                modal.draft.master.device, None,
                "leaving ASIO uses the default"
            );
            assert_eq!(modal.dropdown_options(AudioMatrixSlot::Master), speakers);
        }

        // Switching to asio without drivers explains itself and blocks apply.
        {
            let mut modal = modal(AudioRoutingConfig::default());
            modal.set_backend(AudioBackend::AsioNew);
            assert_eq!(modal.draft.master.device, None);
            assert!(modal.dropdown_options(AudioMatrixSlot::Master).is_empty());
            assert_eq!(
                modal.device_caption(Slot::Master).en(),
                "No ASIO drivers installed"
            );
            assert!(modal.validation_error().is_some());
            modal.set_backend(AudioBackend::Wasapi);
            assert_eq!(modal.validation_error(), None);
        }

        // A saved ASIO driver keeps its channels while it is not loaded, and one from a backend this
        // build lacks opens the window on WASAPI with the choice kept.
        {
            let saved = |id: &str| AudioRoutingConfig {
                master: OutputAssignment {
                    device: Some(DeviceRef::with_id(id, "Studio ASIO")),
                    pair: ChannelPair::CH_3_4,
                },
                ..Default::default()
            };
            let modal = asio_modal(saved("asionew:1"));
            assert_eq!(modal.backend, AudioBackend::AsioNew);
            assert_eq!(modal.draft.master.pair, ChannelPair::CH_3_4);
            assert_eq!(modal.channel_warning(), None);
            assert_eq!(
                modal.validation_error(),
                None,
                "unrelated edits stay possible"
            );

            let gone = saved("asio_future:Studio ASIO");
            let modal = asio_modal(gone.clone());
            assert_eq!(modal.backend, AudioBackend::Wasapi);
            assert_eq!(modal.draft, gone);
            assert_eq!(
                modal.device_caption(Slot::Master).en(),
                "Studio ASIO (not connected)"
            );
        }

        // Initial backend follows the master device host.
        {
            let routing = AudioRoutingConfig {
                master: OutputAssignment {
                    device: Some(DeviceRef::with_id("asio", "Studio ASIO")),
                    pair: ChannelPair::CH_1_2,
                },
                ..Default::default()
            };
            let modal = AudioRoutingUiState::new(
                routing,
                AudioDevicesResult {
                    generation: 1,
                    devices: vec![
                        hosted_device("main", "Speakers", "WASAPI", 0, 2),
                        hosted_device("asio", "Studio ASIO", "ASIO", 0, 8),
                    ],
                },
            );
            assert_eq!(modal.backend, AudioBackend::AsioLegacy);
            assert_eq!(
                modal.dropdown_options(AudioMatrixSlot::Master),
                vec![("Studio ASIO · 8 ch".into(), true)]
            );
        }
    }

    #[test]
    fn sample_rate_choice_is_saved_and_unsupported_rates_block() {
        // Choosing 44 1 and returning to 48 sends and saves the rate.
        {
            let ready = status(HotplugState::Ready);
            let mut editor = modal(AudioRoutingConfig::default());
            assert_eq!(editor.build_audio_set_params(&ready), None);
            editor.draft.sample_rate = Some(44_100);
            assert_eq!(editor.validation_error(), None);
            assert_eq!(
                editor.build_audio_set_params(&ready),
                Some(AudioSetParams {
                    sample_rate: Some(44_100),
                    ..Default::default()
                })
            );

            let mut back = modal(AudioRoutingConfig {
                sample_rate: Some(44_100),
                ..Default::default()
            });
            back.draft.sample_rate = Some(48_000);
            assert_eq!(back.validation_error(), None);
            assert_eq!(
                back.build_audio_set_params(&ready),
                Some(AudioSetParams {
                    sample_rate: Some(48_000),
                    ..Default::default()
                })
            );

            // An old file's None and Some(48_000) are the same 48 kHz choice.
            let mut same = modal(AudioRoutingConfig::default());
            same.draft.sample_rate = Some(48_000);
            assert_eq!(same.build_audio_set_params(&ready), None);
            let mut cleared = modal(AudioRoutingConfig {
                sample_rate: Some(44_100),
                ..Default::default()
            });
            cleared.draft.sample_rate = None;
            assert_eq!(
                cleared.build_audio_set_params(&ready),
                Some(AudioSetParams {
                    sample_rate: Some(48_000),
                    ..Default::default()
                })
            );
        }

        // A device without the chosen rate warns but still allows apply.
        {
            let mut studio = hosted_device("studio", "Studio ASIO", "ASIO", 0, 2);
            studio.sample_rates = vec![48_000];
            let routing = |rate| AudioRoutingConfig {
                master: OutputAssignment {
                    device: Some(DeviceRef::with_id("studio", "Studio ASIO")),
                    pair: ChannelPair::CH_1_2,
                },
                sample_rate: Some(rate),
                ..Default::default()
            };
            let devices = || AudioDevicesResult {
                generation: 1,
                devices: vec![studio.clone()],
            };
            let modal = AudioRoutingUiState::new(routing(44_100), devices());
            assert_eq!(modal.validation_error(), None, "APPLY stays allowed");
            assert_eq!(
                modal.rate_warning().as_ref().map(Text::en),
                Some(
                    "Studio ASIO does not support 44.1 kHz. SLKTR will run at 48 kHz and keep your choice."
                )
            );
            assert_eq!(
                modal.rate_blocked_reason(44_100, 44_100),
                None,
                "the current choice stays visible and selected"
            );
            assert_eq!(
                modal
                    .rate_blocked_reason(44_100, 48_000)
                    .as_ref()
                    .map(Text::en),
                Some("This device does not support 44.1 kHz.")
            );
            assert_eq!(
                modal
                    .rate_blocked_reason(88_200, 48_000)
                    .as_ref()
                    .map(Text::en),
                Some("SLKTR runs at 44.1 or 48 kHz.")
            );
        }

        // A device with neither engine rate blocks apply.
        {
            let mut legacy = hosted_device("legacy", "Legacy Box", "WASAPI", 0, 2);
            legacy.sample_rates = vec![96_000];
            let routing = AudioRoutingConfig {
                master: OutputAssignment {
                    device: Some(DeviceRef::with_id("legacy", "Legacy Box")),
                    pair: ChannelPair::CH_1_2,
                },
                sample_rate: Some(44_100),
                ..Default::default()
            };
            let modal = AudioRoutingUiState::new(
                routing,
                AudioDevicesResult {
                    generation: 1,
                    devices: vec![legacy],
                },
            );
            assert_eq!(
                modal.validation_error().as_ref().map(Text::en),
                Some("Legacy Box does not support 44.1 or 48 kHz. Choose another output device.")
            );
            assert_eq!(modal.rate_warning(), None);
        }
    }
}
