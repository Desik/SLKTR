//! Audio I/O & Channel Matrix modal: output device, buffer size, and which channel pair every bus
//! and capture slot uses.
//!
//! Edits stay in a draft until APPLY. Only fields that differ from the routing the modal opened
//! with are sent, so a change made elsewhere meanwhile (CLI, MCP) is not reverted.

#![forbid(unsafe_code)]

use super::icons::CHEVRON_DOWN;
use super::theme::{
    HARDWARE_RADIUS, ICON_SM, Palette, TYPE_BUTTON, TYPE_BUTTON_SMALL, TYPE_META, TYPE_PANEL_TITLE,
    divider, label, mono, palette,
};
use super::tooltip::TooltipExt;
use crate::ipc_host::AudioEngineState;
use crate::{DropdownId, State};
use rune::{Anim, Color, Cursor, Cx, El, PointerPress, ScrollSpec, Tx, col, el, icon, row};
use slktr_core::asio_detect::{
    ASIO4ALL_URL, AudioBackend, FLEXASIO_URL, SLKTR_ASIO_GUIDE_URL, asio_status_copy,
};
use slktr_core::audio::routing::{AudioRoutingConfig, ChannelPair, DeviceRef, OutputAssignment};
use slktr_core::audio::track::{ENGINE_RATE, ENGINE_RATES};
use slktr_core::tooltips::TooltipId;
use slktr_ipc::protocol::{
    AudioDevice, AudioDevicesParams, AudioDevicesResult, AudioSetParams, AudioStatusResult,
    HotplugState,
};

const MODAL_WIDTH: f32 = 680.0;
/// The overlay keeps 24 pt clear above and below the card; `modal_max_height` lowers this cap on
/// shorter windows.
const MODAL_MAX_HEIGHT: f32 = 672.0;
const CARD_PAD_X: f32 = 20.0;
const CARD_PAD_Y: f32 = 10.0;
const CARD_GAP: f32 = 6.0;
/// Space between the sections and dividers in the scrolling body.
const BODY_GAP: f32 = 6.0;
/// Space between a section's heading and its rows, and between the rows themselves.
const SECTION_GAP: f32 = 4.0;
/// Narrowest status text that still reads well beside the ASIO badge and buttons.
const ASIO_STATUS_MIN_W: f32 = 220.0;
/// Longer messages scroll, so they cannot crowd out the settings.
const BANNER_MAX_H: f32 = 120.0;
const BUTTON_H: f32 = 30.0;
const FIELD_H: f32 = 24.0;
const ROW_LABEL_W: f32 = 62.0;
const DEVICE_W: f32 = 270.0;
/// Devices with more pairs than this get one cycling button instead of a chip per pair.
const MAX_PAIR_CHIPS: usize = 4;
const STANDARD_RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];
const BUFFER_SIZES: [u32; 5] = [64, 128, 256, 512, 1024];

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
    #[cfg(test)]
    const ALL: [Self; 6] = [
        Self::Master,
        Self::Cue,
        Self::Booth,
        Self::DeckA,
        Self::DeckB,
        Self::Mic,
    ];
    const OUTPUTS: [Self; 3] = [Self::Master, Self::Cue, Self::Booth];
    const INPUTS: [Self; 3] = [Self::DeckA, Self::DeckB, Self::Mic];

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

    const fn is_input(self) -> bool {
        matches!(self, Self::DeckA | Self::DeckB | Self::Mic)
    }
}

type Slot = AudioMatrixSlot;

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
pub(crate) struct AudioSettingsModal {
    draft: AudioRoutingConfig,
    /// The routing when the modal opened. Changes are measured against this, not against the
    /// live status, which shows the substitute device during a fallback.
    baseline: AudioRoutingConfig,
    devices: AudioDevicesResult,
    /// Slots moved off a pair that their device does not have: the old pair, then the new one.
    clamped: Vec<(Slot, ChannelPair, ChannelPair)>,
    /// Windows audio backend for the master output.
    backend: AudioBackend,
    /// ASIO drivers being checked, or that failed, by device ID.
    asio_checks: Vec<(String, AsioCheck)>,
    pub(crate) error: Option<String>,
    pub(crate) notice: Option<String>,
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

impl AudioSettingsModal {
    pub(crate) fn from_state(state: &State, refresh_devices: bool) -> Self {
        let devices = state.ipc_audio_devices(AudioDevicesParams {
            refresh: refresh_devices,
        });
        Self::new(state.settings.audio_routing.clone(), devices)
    }

    fn new(routing: AudioRoutingConfig, devices: AudioDevicesResult) -> Self {
        let mut modal = Self {
            draft: routing.clone(),
            baseline: routing,
            devices,
            clamped: Vec::new(),
            backend: AudioBackend::Wasapi,
            asio_checks: Vec::new(),
            error: None,
            notice: None,
        };
        modal.backend = modal.master_backend();
        modal.clamp_pairs();
        modal
    }

    fn backend_of(device: &AudioDevice) -> AudioBackend {
        AudioBackend::from_host(&device.host)
    }

    /// The backend of the chosen master device, also while that device is not in the list.
    fn master_backend(&self) -> AudioBackend {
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
    fn is_unchecked(device: &AudioDevice) -> bool {
        crate::audio::devices::is_unchecked_asio(&device.host, &device.sample_rates)
    }

    /// ASIO is selected, but no ASIO driver has been picked yet.
    fn needs_driver(&self) -> bool {
        self.backend.is_asio() && self.master_backend() != self.backend
    }

    fn asio_check(&self, id: &str) -> Option<&AsioCheck> {
        self.asio_checks
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, check)| check)
    }

    fn is_checking(&self) -> bool {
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

    #[cfg(test)]
    pub(crate) fn stage_banners_for_test(&mut self) {
        self.notice = Some("No device changes. Available: 25 out, 18 in.".to_owned());
        self.clamped = vec![(Slot::DeckB, ChannelPair::CH_3_4, ChannelPair::CH_1_2)];
        self.draft.decks[1].pair = ChannelPair::CH_1_2;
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
    fn missing_pair(&self, slot: Slot) -> Option<String> {
        let (_, pair) = Self::route(&self.draft, slot)?;
        let device = self.device(slot)?;
        if Self::is_unchecked(device) {
            return None;
        }
        let channels = Self::channels_of(device, slot);
        (!pair_available(pair, channels)).then(|| {
            format!(
                "{} is set to {pair}, but {} has {channels} {} channel(s).",
                slot.caption(),
                device.name,
                if slot.is_input() { "input" } else { "output" },
            )
        })
    }

    /// The moved slots whose new pair the user has not changed since.
    fn still_clamped(&self) -> impl Iterator<Item = (Slot, ChannelPair, ChannelPair)> + '_ {
        self.clamped.iter().copied().filter(|(slot, _, new)| {
            Self::route(&self.draft, *slot).is_some_and(|(_, pair)| pair == *new)
        })
    }

    fn draft_rate(&self) -> u32 {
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
    fn rate_blocked_reason(&self, candidate: u32, current: u32) -> Option<String> {
        if !ENGINE_RATES.contains(&candidate) {
            return Some("SLKTR runs at 44.1 or 48 kHz.".to_owned());
        }
        if candidate == current {
            return None;
        }
        self.master_device_lacking_rate(candidate)
            .map(|_| format!("This device does not support {}.", rate_label(candidate)))
    }

    /// What the user should know about the chosen rate before APPLY. It does not stop APPLY.
    fn rate_warning(&self) -> Option<String> {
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
        Some(format!(
            "{} does not support {}. SLKTR will run at {} and keep your choice.",
            device.name,
            rate_label(rate),
            rate_label(other)
        ))
    }

    /// A main device that supports neither engine rate stops APPLY.
    fn device_rate_error(&self) -> Option<String> {
        let device = self.device(Slot::Master)?;
        if device.sample_rates.is_empty()
            || ENGINE_RATES
                .iter()
                .any(|rate| device.sample_rates.contains(rate))
        {
            return None;
        }
        Some(format!(
            "{} does not support 44.1 or 48 kHz. Choose another output device.",
            device.name
        ))
    }

    /// What the user should know about channels before APPLY. It does not stop APPLY.
    fn channel_warning(&self) -> Option<String> {
        let moved: Vec<String> = self
            .still_clamped()
            .map(|(slot, old, new)| format!("{} from {old} to {new}", slot.caption()))
            .collect();
        let mut lines = Vec::new();
        if !moved.is_empty() {
            lines.push(format!(
                "Moved to channels the device has: {}. Press APPLY to save.",
                moved.join(", ")
            ));
        }
        lines.extend(
            Slot::OUTPUTS
                .into_iter()
                .chain(Slot::INPUTS)
                .filter(|slot| !self.touched(*slot))
                .filter_map(|slot| self.missing_pair(slot)),
        );
        (!lines.is_empty()).then(|| lines.join(" "))
    }

    /// Scans the hardware again and says what changed. The draft is kept.
    pub(crate) fn refresh_devices(&mut self, state: &State) {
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
        let added = missing_from(&next.devices, &self.devices.devices);
        let removed = missing_from(&self.devices.devices, &next.devices);
        let mut notice = String::new();
        if !added.is_empty() {
            notice = format!("Connected: {}. ", added.join(", "));
        }
        if !removed.is_empty() {
            notice.push_str(&format!("Disconnected: {}. ", removed.join(", ")));
        }
        if notice.is_empty() {
            notice.push_str("No device changes. ");
        }
        let count = |channels: fn(&AudioDevice) -> u16| {
            next.devices
                .iter()
                .filter(|device| channels(device) > 0)
                .count()
        };
        notice.push_str(&format!(
            "Available: {} out, {} in.",
            count(|device| device.output_channels),
            count(|device| device.input_channels)
        ));
        self.devices = next;
        self.clamp_pairs();
        self.notice = Some(notice);
        self.error = None;
    }

    /// Pairs moved by `clamp_pairs` are not the user's edits, so losing them needs no warning.
    fn has_unapplied_edits(&self) -> bool {
        let mut modal = self.clone();
        for (slot, old, _) in self.still_clamped() {
            modal.set_pair(slot, old);
        }
        !modal.changed_params().is_empty()
    }

    // ── Reading the draft ───────────────────────────────────────────────────────────────

    /// A slot's device and pair, or `None` when the bus is off.
    fn route(config: &AudioRoutingConfig, slot: Slot) -> Option<(Option<&DeviceRef>, ChannelPair)> {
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
    fn device(&self, slot: Slot) -> Option<&AudioDevice> {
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
    fn pair_options(&self, slot: Slot) -> Vec<ChannelPair> {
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
    // TODO(Phase 9 integration): called by the matrix dropdown once `DropdownId::AudioMatrix`
    // is wired in `controls.rs`.
    #[allow(dead_code)]
    pub(crate) fn dropdown_options(&self, slot: AudioMatrixSlot) -> Vec<(String, bool)> {
        let current = Self::route(&self.draft, slot);
        self.device_options(slot)
            .into_iter()
            .map(|choice| match choice {
                DeviceChoice::Off => ("Off".to_owned(), current.is_none()),
                DeviceChoice::Default => {
                    let label = if matches!(slot, Slot::Cue | Slot::Booth) {
                        "Same as Master".to_owned()
                    } else {
                        match self.default_device(slot) {
                            Some(device) => format!(
                                "System Default: {} · {} ch",
                                device.name,
                                Self::channels_of(device, slot)
                            ),
                            None => "System Default".to_owned(),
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
                        None => device.name.clone(),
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
    // TODO(Phase 9 integration): called by the matrix dropdown once `DropdownId::AudioMatrix`
    // is wired in `controls.rs`.
    #[allow(dead_code)]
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
    pub(crate) fn validation_error(&self) -> Option<String> {
        let rate = self.draft_rate();
        if !ENGINE_RATES.contains(&rate) {
            return Some("SLKTR runs at 44.1 or 48 kHz. Choose one of those rates.".to_owned());
        }
        if self.needs_driver() {
            return Some(
                "Choose an ASIO driver in the OUTPUT row, or switch back to WASAPI.".to_owned(),
            );
        }
        if self.touched(Slot::Master)
            && let Some(device) = self.device(Slot::Master)
            && Self::is_unchecked(device)
        {
            return Some(match self.asio_check(&device.id) {
                Some(AsioCheck::Failed(error)) => format!(
                    "{} cannot be used: {error}. Choose another driver, or switch back to WASAPI.",
                    device.name
                ),
                _ => format!("Checking {}...", device.name),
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
            .map(|error| format!("{}.", capitalized(&error)))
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

    fn changed_params(&self) -> AudioSetParams {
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

    fn set_pair(&mut self, slot: Slot, pair: ChannelPair) {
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

    fn cycle_pair(&mut self, slot: Slot, back: bool) {
        let options = self.pair_options(slot);
        if let Some((_, pair)) = Self::route(&self.draft, slot)
            && let Some(index) = options.iter().position(|option| *option == pair)
        {
            self.set_pair(slot, options[step(index, options.len(), back)]);
        }
    }

    // ── Captions ────────────────────────────────────────────────────────────────────────

    /// A listed device with its channels, once they are known.
    fn describe(&self, device: &AudioDevice, slot: Slot) -> String {
        if !Self::is_unchecked(device) {
            return format!("{} · {} ch", device.name, Self::channels_of(device, slot));
        }
        match self.asio_check(&device.id) {
            Some(AsioCheck::Running) => format!("{} · checking", device.name),
            Some(AsioCheck::Failed(_)) => format!("{} · not available", device.name),
            None => device.name.clone(),
        }
    }

    pub(crate) fn device_caption(&self, slot: Slot) -> String {
        if slot == Slot::Master && self.needs_driver() {
            return if self.device_options(slot).is_empty() {
                "No ASIO drivers installed".to_owned()
            } else {
                "Choose an ASIO driver".to_owned()
            };
        }
        let Some((wanted, _)) = Self::route(&self.draft, slot) else {
            return "Off".to_owned();
        };
        if let Some(wanted) = wanted {
            return match self.device(slot) {
                Some(device) => self.describe(device, slot),
                None => format!("{} (not connected)", wanted.name),
            };
        }
        if matches!(slot, Slot::Cue | Slot::Booth) {
            return "Same as Master".to_owned();
        }
        match self.default_device(slot) {
            Some(device) => format!(
                "System Default: {} · {} ch",
                device.name,
                Self::channels_of(device, slot)
            ),
            None => "System Default".to_owned(),
        }
    }
}

fn step(index: usize, len: usize, back: bool) -> usize {
    (index + if back { len - 1 } else { 1 }) % len
}

fn rate_label(rate: u32) -> String {
    format!("{} kHz", f64::from(rate) / 1000.0)
}

fn buffer_hint(frames: Option<u32>, rate: u32) -> String {
    match frames {
        None => "Automatic: the device chooses".to_owned(),
        Some(frames) => format!(
            "{frames} frames = {:.1} ms",
            f64::from(frames) * 1000.0 / f64::from(rate)
        ),
    }
}

fn rate_mismatch_note(chosen: u32, real: u32) -> Option<String> {
    (ENGINE_RATES.contains(&chosen) && chosen != real).then(|| {
        format!(
            "The device did not accept {}, so SLKTR runs at {}. Your choice is kept. Check the rate in the device's own settings.",
            rate_label(chosen),
            rate_label(real)
        )
    })
}

impl State {
    /// APPLY. The modal stays open with the reason when the settings are refused.
    pub(crate) fn apply_audio_settings_modal(&mut self) {
        let Some(modal) = self.audio_settings_editor() else {
            return;
        };
        let result = match modal.validation_error() {
            Some(error) => Err(error),
            None => match modal.build_audio_set_params(&self.ipc_audio_status()) {
                None => Ok("Audio settings unchanged.".to_owned()),
                Some(params) => {
                    let mut changed = false;
                    // Pressing APPLY is the user's go-ahead, also while a deck plays.
                    let params = AudioSetParams {
                        force: Some(true),
                        ..params
                    };
                    self.ipc_audio_set(params, &mut changed)
                        .map(|_| format!("Audio settings applied. {}", self.output_status))
                        .map_err(|error| error.message)
                }
            },
        };
        match result {
            Ok(status) => {
                self.close_editor();
                self.status = status;
            }
            Err(error) => {
                if let Some(modal) = self.audio_settings_editor_mut() {
                    modal.error = Some(error);
                }
            }
        }
    }

    /// A click beside the card closes it, unless that would lose edits.
    fn press_audio_settings_backdrop(&mut self) {
        match self.audio_settings_editor_mut() {
            Some(modal) if modal.has_unapplied_edits() => {
                modal.notice =
                    Some("Your changes are not applied yet. Press APPLY or CANCEL.".to_owned());
            }
            _ => self.close_editor(),
        }
    }

    fn rescan_audio_settings_modal(&mut self) {
        let Some(mut modal) = self.audio_settings_editor().cloned() else {
            return;
        };
        modal.refresh_devices(self);
        if let Some(open) = self.audio_settings_editor_mut() {
            *open = modal;
        }
    }

    pub(crate) fn edit_audio_settings(&mut self, edit: impl FnOnce(&mut AudioSettingsModal)) {
        let skips_asio = self.engine.skips_asio();
        let Some(modal) = self.audio_settings_editor_mut() else {
            return;
        };
        modal.error = None;
        modal.notice = None;
        edit(modal);
        // The check loads the driver. One that ended an earlier launch waits for APPLY.
        if skips_asio
            && same_device(
                modal.draft.master.device.as_ref(),
                modal.baseline.master.device.as_ref(),
            )
        {
            return;
        }
        if let Some(driver) = modal.begin_asio_check() {
            self.check_asio_driver(driver);
        }
    }
}

// ── Controls ────────────────────────────────────────────────────────────────────────────────

fn button(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    primary: bool,
    enabled: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let accent = p.deck_a;
    let button = el()
        .key(key)
        .role("button")
        .label(caption)
        .h(BUTTON_H)
        .min_h(BUTTON_H)
        .px(14.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if primary { accent } else { p.panel_hi })
        .border(1.0, if primary { accent } else { p.line })
        .child(label(
            caption,
            TYPE_BUTTON,
            800.0,
            if primary { p.bg } else { p.ink },
        ));
    if !enabled {
        return button.opacity(0.4).disabled(true);
    }
    button
        .focusable(true)
        .press_on_return()
        .hover_fill(if primary {
            accent.alpha(0.86)
        } else {
            p.control_hover
        })
        .hover_border(if primary {
            accent
        } else {
            p.control_hover_line
        })
        .press_fill(if primary { accent.alpha(0.82) } else { p.well })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
}

/// One choice in a row of alternatives. `blocked` says why it cannot be chosen.
#[allow(clippy::too_many_arguments)]
fn chip(
    p: &Palette,
    key: String,
    caption: &str,
    accessible: String,
    active: bool,
    blocked: Option<String>,
    tip: TooltipId,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let chip = el()
        .key(key)
        .role("button")
        .label(accessible)
        .checked(active)
        .h(FIELD_H)
        .min_h(FIELD_H)
        .px(8.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { p.deck_a } else { p.panel_hi })
        .border(1.0, if active { p.deck_a } else { p.line })
        .child(mono(
            caption.to_owned(),
            TYPE_META,
            750.0,
            if active { p.bg } else { p.muted },
        ));
    if let Some(reason) = blocked {
        return chip
            .opacity(0.4)
            .disabled(true)
            .tooltip_with_note(tip, reason);
    }
    chip.focusable(true)
        .press_on_return()
        .hover_fill(if active { p.deck_a } else { p.control_hover })
        .hover_border(if active {
            p.deck_a
        } else {
            p.control_hover_line
        })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .tooltip(tip)
}

/// Click for the next option, right-click for the previous one.
fn cycle_button(
    p: &Palette,
    key: String,
    caption: &str,
    accessible: String,
    ink: Color,
    tip: TooltipId,
    cycle: impl Fn(&mut AudioSettingsModal, bool) + Clone + 'static,
) -> El {
    let back = cycle.clone();
    row()
        .key(key)
        .role("button")
        .label(accessible)
        .tooltip_with_note(
            tip,
            format!("{caption}\nClick: next · right-click: previous"),
        )
        .focusable(true)
        .press_on_return()
        .h(FIELD_H)
        .min_h(FIELD_H)
        .items_center()
        .justify_between()
        .gap(4.0)
        .px(8.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .press_fill(p.well)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            state.edit_audio_settings(|modal| cycle(modal, false));
        })
        .on_secondary_press(move |state: &mut State, _: PointerPress, _: &mut Tx| {
            state.edit_audio_settings(|modal| back(modal, true));
        })
        .child(
            label(caption, TYPE_BUTTON_SMALL, 650.0, ink)
                .truncate()
                .min_w(0.0),
        )
        .child(icon(&CHEVRON_DOWN, ICON_SM).color(p.dim).shrink_by(0.0))
}

fn badge(p: &Palette, caption: String, ink: Color) -> El {
    el().h(18.0)
        .min_h(18.0)
        .px(6.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(mono(caption, TYPE_META, 700.0, ink))
}

fn setting_row(p: &Palette, caption: &str) -> El {
    row()
        .w_full()
        .h(FIELD_H)
        .min_h(FIELD_H)
        .shrink_by(0.0)
        .items_center()
        .gap(5.0)
        .child(
            label(caption, TYPE_META, 750.0, p.muted)
                .w(ROW_LABEL_W)
                .shrink_by(0.0),
        )
}

fn section_title(p: &Palette, title: &str, hint: &str) -> El {
    row()
        .w_full()
        .shrink_by(0.0)
        .items_center()
        .gap(8.0)
        .child(label(title, TYPE_BUTTON_SMALL, 800.0, p.ink).shrink_by(0.0))
        .child(label(hint, TYPE_META, 550.0, p.dim).truncate().min_w(0.0))
}

fn device_button(state: &State, p: &Palette, modal: &AudioSettingsModal, slot: Slot) -> El {
    let id = DropdownId::AudioMatrix(slot);
    let open = state.dropdown_is_open(id);
    let caption = modal.device_caption(slot);
    let off = AudioSettingsModal::route(&modal.draft, slot).is_none();
    let ink = if off { p.dim } else { p.ink };
    row()
        .key(format!("audio-settings-{}-device", slot.id()))
        .role("button")
        .label(format!("{} device: {caption}", slot.caption()))
        .tooltip_with_note(TooltipId::AudioSettingsDevice, caption.clone())
        .focusable(true)
        .press_on_return()
        .h(FIELD_H)
        .min_h(FIELD_H)
        .items_center()
        .justify_between()
        .gap(4.0)
        .px(8.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, if open { p.deck_a } else { p.line })
        .hover_fill(p.control_hover)
        .hover_border(if open { p.deck_a } else { p.control_hover_line })
        .press_fill(p.well)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            state.toggle_dropdown(id);
        })
        .on_layout(move |state: &mut State, rect: [f32; 4]| {
            state.set_dropdown_anchor(id, rect);
        })
        .child(
            label(&caption, TYPE_BUTTON_SMALL, 650.0, ink)
                .truncate()
                .min_w(0.0),
        )
        .child(
            icon(&CHEVRON_DOWN, ICON_SM)
                .color(if open { p.deck_a } else { p.dim })
                .shrink_by(0.0),
        )
}

fn pair_selector(p: &Palette, modal: &AudioSettingsModal, slot: Slot) -> El {
    let selector = row().items_center().gap(3.0).shrink_by(0.0);
    let Some((_, current)) = AudioSettingsModal::route(&modal.draft, slot) else {
        return selector;
    };
    let pairs = modal.pair_options(slot);
    if pairs.len() > MAX_PAIR_CHIPS {
        return selector.child(
            cycle_button(
                p,
                format!("audio-settings-{}-pair", slot.id()),
                &format!("CH {current}"),
                format!("{} channels {current}, click to cycle", slot.caption()),
                p.deck_a,
                TooltipId::AudioSettingsChannelPair,
                move |modal, back| modal.cycle_pair(slot, back),
            )
            .w(92.0),
        );
    }
    let channels = modal.channels(slot);
    selector.children(pairs.into_iter().map(|pair| {
        let missing = channels.filter(|channels| !pair_available(pair, *channels));
        chip(
            p,
            format!("audio-settings-{}-pair-{}", slot.id(), pair.first),
            &pair.label(),
            format!("{} channels {pair}", slot.caption()),
            pair == current,
            missing.map(|channels| format!("This device has only {channels} channel(s).")),
            TooltipId::AudioSettingsChannelPair,
            move |state| state.edit_audio_settings(|modal| modal.set_pair(slot, pair)),
        )
    }))
}

fn matrix_row(state: &State, p: &Palette, modal: &AudioSettingsModal, slot: Slot) -> El {
    let mut matrix = setting_row(p, slot.caption());
    // The master's device has its own row above the matrix.
    if slot != Slot::Master {
        matrix = matrix.child(
            device_button(state, p, modal, slot)
                .w(DEVICE_W)
                .min_w(DEVICE_W)
                .shrink_by(0.0),
        );
    }
    matrix.child(pair_selector(p, modal, slot))
}

fn input_badge(p: &Palette, status: &AudioStatusResult, slot: Slot) -> Option<El> {
    let route = status.inputs.iter().find(|route| route.slot == slot.id())?;
    let mode = route.mode.to_uppercase();
    Some(match route.sample_rate {
        Some(rate) if route.active => badge(p, format!("{mode} · {}", rate_label(rate)), p.green),
        _ => badge(p, format!("{mode} · IDLE"), p.dim),
    })
}

// ── Sections ────────────────────────────────────────────────────────────────────────────────

fn status_badges(p: &Palette, engine: AudioEngineState, status: &AudioStatusResult) -> El {
    let (running, running_ink) = match engine {
        AudioEngineState::Running => ("RUNNING", p.green),
        AudioEngineState::Stalled => ("NOT RESPONDING", p.amber),
        AudioEngineState::Stopped => ("STOPPED", p.red),
    };
    let buffer = match (status.buffer_frames, status.output_latency_ms) {
        (Some(frames), Some(ms)) => format!("{frames} FRAMES · {ms:.1} ms"),
        (Some(frames), None) => format!("{frames} FRAMES"),
        _ => "BUFFER AUTO".to_owned(),
    };
    let (hotplug, hotplug_ink) = match status.hotplug {
        HotplugState::Ready => ("READY", p.green),
        HotplugState::Fallback => ("FALLBACK", p.amber),
        HotplugState::Lost => ("LOST", p.red),
        HotplugState::Recovering => ("RESTORING", p.amber),
    };
    row()
        .w_full()
        .shrink_by(0.0)
        .items_center()
        .gap(5.0)
        .child(badge(p, running.to_owned(), running_ink).key("audio-settings-engine"))
        .child(badge(
            p,
            format!(
                "ENGINE {} · DEVICE {}",
                rate_label(status.engine_sample_rate),
                rate_label(status.device_sample_rate)
            ),
            p.muted,
        ))
        .child(badge(p, buffer, p.muted))
        .child(if status.full_duplex {
            badge(p, "FULL-DUPLEX".to_owned(), p.green)
        } else {
            badge(p, "OUTPUT ONLY".to_owned(), p.dim)
        })
        .child(badge(p, format!("HOT-PLUG {hotplug}"), hotplug_ink))
}

fn banner(
    p: &Palette,
    modal: &AudioSettingsModal,
    status: &AudioStatusResult,
    saved_rate: u32,
) -> Option<El> {
    let mut lines: Vec<(Color, String)> = Vec::new();
    if let Some(error) = &modal.error {
        lines.push((p.red, error.clone()));
    }
    if let Some(error) = &status.last_error {
        lines.push((p.red, error.clone()));
    }
    match status.hotplug {
        HotplugState::Ready => {}
        HotplugState::Fallback => lines.push((
            p.amber,
            "A chosen output is not available, so SLKTR uses a substitute. Your choice is kept."
                .to_owned(),
        )),
        HotplugState::Lost => lines.push((
            p.red,
            "Audio output lost. Reconnect the device, or choose another one and press APPLY."
                .to_owned(),
        )),
        HotplugState::Recovering => {
            lines.push((p.amber, "Reconnecting to the chosen output.".to_owned()));
        }
    }
    if status.running
        && let Some(note) = rate_mismatch_note(saved_rate, status.engine_sample_rate)
    {
        lines.push((p.amber, note));
    }
    if status.device_generation != modal.devices.generation {
        lines.push((
            p.amber,
            "The device list has changed. Press RESCAN DEVICES to update it.".to_owned(),
        ));
    }
    if let Some(notice) = &modal.notice {
        lines.push((p.muted, notice.clone()));
    }
    if lines.is_empty() {
        return None;
    }
    Some(
        col()
            .key("audio-settings-banner")
            .w_full()
            .max_h(BANNER_MAX_H)
            .shrink_by(0.0)
            .scroll(ScrollSpec::default())
            .gap(3.0)
            .px(8.0)
            .py(4.0)
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, lines[0].0)
            .children(
                lines
                    .into_iter()
                    .map(|(ink, line)| label(&line, TYPE_BUTTON_SMALL, 600.0, ink).wrap().w_full()),
            ),
    )
}

/// One segment of the `WASAPI | ASIO` backend switch. A locked segment says why in its tooltip.
#[allow(clippy::too_many_arguments)]
fn backend_segment(
    p: &Palette,
    key: &'static str,
    caption: &'static str,
    accessible: &'static str,
    active: bool,
    tooltip: TooltipId,
    locked: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let segment = el()
        .key(key)
        .role("button")
        .label(accessible)
        .checked(active)
        .h(20.0)
        .min_h(20.0)
        .px(7.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(if active { p.deck_a } else { p.panel_hi })
        .border(1.0, if active { p.deck_a } else { p.line })
        .child(mono(
            caption.to_owned(),
            TYPE_META,
            750.0,
            if active { p.bg } else { p.muted },
        ));
    if locked {
        return segment.opacity(0.45).disabled(true).tooltip(tooltip);
    }
    segment
        .focusable(true)
        .press_on_return()
        .hover_fill(if active { p.deck_a } else { p.control_hover })
        .hover_border(if active {
            p.deck_a
        } else {
            p.control_hover_line
        })
        .press_fill(if active { p.deck_a.alpha(0.82) } else { p.well })
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| on_press(state))
        .tooltip(tooltip)
}

/// Compact `WASAPI | ASIO` switch on the OUTPUT row, with `ASIO SDK` when both ASIO backends are
/// compiled in. ASIO is locked in WASAPI-only builds.
fn backend_switcher(p: &Palette, modal: &AudioSettingsModal, compiled: &[AudioBackend]) -> El {
    let wasapi = backend_segment(
        p,
        "audio-settings-backend-wasapi",
        "WASAPI",
        "WASAPI audio backend",
        modal.backend == AudioBackend::Wasapi,
        TooltipId::AudioBackendWasapi,
        false,
        |state| state.edit_audio_settings(|modal| modal.set_backend(AudioBackend::Wasapi)),
    );
    let mut asio = compiled.iter().copied().filter(|backend| backend.is_asio());
    // The only ASIO backend of a build is simply called ASIO.
    let first = asio.next();
    let primary = first.unwrap_or(AudioBackend::AsioNew);
    let asio_segment = backend_segment(
        p,
        "audio-settings-backend-asio",
        "ASIO",
        if first.is_some() {
            "ASIO audio backend"
        } else {
            "ASIO audio backend, unavailable in this build"
        },
        modal.backend == primary,
        if first.is_some() {
            TooltipId::AudioBackendAsio
        } else {
            TooltipId::AudioBackendAsioLocked
        },
        first.is_none(),
        move |state| state.edit_audio_settings(|modal| modal.set_backend(primary)),
    );
    let sdk_segment = asio.next().map(|sdk| {
        backend_segment(
            p,
            "audio-settings-backend-asio-sdk",
            sdk.caption(),
            "ASIO audio backend through the Steinberg SDK",
            modal.backend == sdk,
            TooltipId::AudioBackendAsioSdk,
            false,
            move |state| state.edit_audio_settings(|modal| modal.set_backend(sdk)),
        )
    });
    row()
        .key("audio-settings-backend")
        .shrink_by(0.0)
        .items_center()
        .gap(2.0)
        .px(2.0)
        .py(2.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(wasapi)
        .child(asio_segment)
        .children(sdk_segment)
}

fn engine_section(p: &Palette, modal: &AudioSettingsModal, state: &State) -> El {
    let device = modal.device(Slot::Master);
    let output = setting_row(p, "OUTPUT")
        .child(
            device_button(state, p, modal, Slot::Master)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(backend_switcher(p, modal, AudioBackend::compiled()));

    let rate = modal.draft_rate();
    let rates = setting_row(p, "RATE").children(STANDARD_RATES.into_iter().map(|candidate| {
        chip(
            p,
            format!("audio-settings-rate-{candidate}"),
            &rate_label(candidate),
            format!("Sample rate {}", rate_label(candidate)),
            candidate == rate,
            modal.rate_blocked_reason(candidate, rate),
            TooltipId::AudioSettingsSampleRate,
            move |state| {
                state.edit_audio_settings(|modal| {
                    modal.draft.sample_rate = Some(candidate);
                });
            },
        )
    }));

    let min = device.and_then(|device| device.buffer_frames_min);
    let max = device.and_then(|device| device.buffer_frames_max);
    let mut buffers = setting_row(p, "BUFFER").children(BUFFER_SIZES.into_iter().map(|frames| {
        let fits = min.is_none_or(|min| frames >= min) && max.is_none_or(|max| frames <= max);
        chip(
            p,
            format!("audio-settings-buffer-{frames}"),
            &frames.to_string(),
            format!("Buffer size {frames} frames"),
            modal.draft.buffer_frames == Some(frames),
            (!fits).then(|| "This device does not support this buffer size.".to_owned()),
            TooltipId::AudioSettingsBufferSize,
            move |state| {
                state.edit_audio_settings(|modal| modal.draft.buffer_frames = Some(frames));
            },
        )
    }));
    let hint = buffer_hint(modal.draft.buffer_frames, rate);
    buffers = buffers.child(label(&hint, TYPE_META, 550.0, p.dim).pl(4.0));

    col()
        .w_full()
        .shrink_by(0.0)
        .gap(SECTION_GAP)
        .child(section_title(p, "OUTPUT DEVICE & ENGINE", ""))
        .child(output)
        .child(rates)
        .child(buffers)
}

fn output_section(state: &State, p: &Palette, modal: &AudioSettingsModal) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(SECTION_GAP)
        .child(section_title(
            p,
            "OUTPUT CHANNELS",
            "Buses on the same device need their own channel pair.",
        ))
        .children(
            Slot::OUTPUTS
                .into_iter()
                .map(|slot| matrix_row(state, p, modal, slot)),
        )
}

fn input_section(
    state: &State,
    p: &Palette,
    modal: &AudioSettingsModal,
    status: &AudioStatusResult,
) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(SECTION_GAP)
        .child(section_title(
            p,
            "INPUT CHANNELS",
            "Decks and Mic can share one device.",
        ))
        .children(Slot::INPUTS.into_iter().map(|slot| {
            let mut input = matrix_row(state, p, modal, slot).child(el().grow(1.0).min_w(0.0));
            if let Some(badge) = input_badge(p, status, slot) {
                input = input.child(badge);
            }
            input
        }))
}

fn asio_section(p: &Palette, state: &State) -> El {
    let probe = state.asio_probe();
    let probing = state.asio_probing();
    let drivers: Vec<&str> = probe.map_or_else(Vec::new, |snapshot| {
        snapshot
            .drivers
            .iter()
            .map(|driver| driver.name.as_str())
            .collect()
    });
    let copy = asio_status_copy(probe, probing);
    let status = copy.badge;
    let status_hint = copy.summary;
    let status_ink = match copy.badge {
        "WINDOWS ONLY" => p.dim,
        "SCANNING" => p.muted,
        "ASIO READY" | "ASIO READY (SDK)" => p.green,
        _ => p.amber,
    };
    let show_install_links = copy.show_driver_links;

    let drivers_text = if probing || probe.is_none() {
        "Scanning...".to_owned()
    } else if drivers.is_empty() {
        "No ASIO drivers detected".to_owned()
    } else {
        drivers.join(" · ")
    };
    let drivers_ink = if probing || drivers.is_empty() {
        p.muted
    } else {
        p.ink
    };

    let asio_chip = |key: &'static str,
                     caption: &'static str,
                     enabled: bool,
                     tooltip: TooltipId,
                     on_press: fn(&mut State)| {
        el().key(key)
            .role("button")
            .label(caption)
            .tooltip(tooltip)
            .focusable(enabled)
            .press_on_return()
            .h(FIELD_H)
            .min_h(FIELD_H)
            .px(8.0)
            .shrink_by(0.0)
            .center()
            .radius(HARDWARE_RADIUS)
            .fill(p.panel_hi)
            .border(1.0, p.line)
            .hover_fill(if enabled { p.control_hover } else { p.panel_hi })
            .hover_border(if enabled {
                p.control_hover_line
            } else {
                p.line
            })
            .cursor(if enabled {
                Cursor::Pointer
            } else {
                Cursor::Default
            })
            .on_press(move |state: &mut State| {
                if enabled {
                    on_press(state);
                }
            })
            .child(label(
                caption,
                TYPE_BUTTON_SMALL,
                750.0,
                if enabled { p.ink } else { p.dim },
            ))
    };

    let build_actions = |full_width: bool| {
        let mut actions = row().shrink_by(0.0).items_center().gap(6.0);
        if full_width {
            actions = actions.w_full();
        }
        actions = actions.child(asio_chip(
            "audio-settings-asio-rescan",
            "RESCAN ASIO",
            !probing,
            TooltipId::AudioAsioRescan,
            |state: &mut State| state.trigger_asio_rescan(),
        ));
        if show_install_links {
            actions = actions
                .child(asio_chip(
                    "audio-settings-asio-flexasio",
                    "FLEXASIO",
                    true,
                    TooltipId::AudioAsioFlexAsio,
                    |state: &mut State| state.open_external_url(FLEXASIO_URL),
                ))
                .child(asio_chip(
                    "audio-settings-asio-asio4all",
                    "ASIO4ALL",
                    true,
                    TooltipId::AudioAsioAsio4All,
                    |state: &mut State| state.open_external_url(ASIO4ALL_URL),
                ));
        }
        actions.child(asio_chip(
            "audio-settings-asio-guide",
            "ASIO GUIDE",
            true,
            TooltipId::AudioAsioGuide,
            |state: &mut State| state.open_external_url(SLKTR_ASIO_GUIDE_URL),
        ))
    };

    // Badge, status text and buttons share one row unless the two installer links leave the
    // status text too narrow to read; then the buttons take a second row.
    let chip_width = |caption: &str| 16.0 + caption.chars().count() as f32 * 6.8;
    let mut fixed_width = 14.0
        + status.chars().count() as f32 * 6.1
        + 12.0
        + chip_width("RESCAN ASIO")
        + 6.0
        + chip_width("ASIO GUIDE");
    if show_install_links {
        fixed_width += 6.0 + chip_width("FLEXASIO") + 6.0 + chip_width("ASIO4ALL");
    }
    let content_width = MODAL_WIDTH - 2.0 * CARD_PAD_X - 2.0;
    let status_on_one_row = content_width - fixed_width >= ASIO_STATUS_MIN_W;

    let status_badge = badge(p, status.to_owned(), status_ink).key("audio-settings-asio-status");
    let status_text = label(&status_hint, TYPE_META, 550.0, p.dim)
        .wrap()
        .grow(1.0)
        .min_w(0.0);

    let mut section = col()
        .key("audio-settings-asio")
        .w_full()
        .shrink_by(0.0)
        .gap(SECTION_GAP)
        .child(section_title(
            p,
            "ASIO & GUIDED SETUP",
            "Optional low-latency driver for Windows (opens official pages; never auto-downloads).",
        ));
    if status_on_one_row {
        section = section.child(
            row()
                .w_full()
                .shrink_by(0.0)
                .items_center()
                .gap(6.0)
                .child(status_badge)
                .child(status_text)
                .child(build_actions(false)),
        );
    } else {
        section = section
            .child(
                row()
                    .w_full()
                    .shrink_by(0.0)
                    .items_center()
                    .gap(6.0)
                    .child(status_badge)
                    .child(status_text),
            )
            .child(build_actions(true));
    }
    section.child(
        col()
            .key("audio-settings-asio-drivers")
            .w_full()
            .shrink_by(0.0)
            .gap(2.0)
            .px(8.0)
            .py(4.0)
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, p.line)
            .child(
                label("DETECTED DRIVERS", TYPE_META, 750.0, p.muted)
                    .key("audio-settings-asio-drivers-title"),
            )
            .child(
                label(&drivers_text, TYPE_BUTTON_SMALL, 600.0, drivers_ink)
                    .key("audio-settings-asio-drivers-list")
                    .wrap()
                    .w_full(),
            ),
    )
}

pub(crate) fn audio_settings_modal(
    state: &State,
    cx: &Cx<State>,
    window_controls: El,
) -> Option<El> {
    let modal = state.audio_settings_editor()?;
    let p = palette(state.settings.theme);
    let status = state.ipc_audio_status();
    let problem = modal.validation_error();
    let warning = modal.channel_warning();
    let rate_note = modal.rate_warning();
    let saved_rate = state
        .settings
        .audio_routing
        .sample_rate
        .unwrap_or(ENGINE_RATE);
    let title = "AUDIO I/O & CHANNEL MATRIX";

    let close = el()
        .key("audio-settings-close")
        .role("button")
        .label("Close audio settings")
        .tooltip(TooltipId::AudioSettingsCancel)
        .focusable(true)
        .press_on_return()
        .size(FIELD_H, FIELD_H)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .on_press(|state: &mut State| state.close_editor())
        .child(label("×", 15.0, 800.0, p.ink));
    let header = row()
        .w_full()
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(
            label(title, TYPE_PANEL_TITLE, 800.0, p.ink)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(close);

    let body = col()
        .key("audio-settings-body")
        .w_full()
        .min_h(0.0)
        .shrink_by(1.0)
        .gap(BODY_GAP)
        .scroll(ScrollSpec::default())
        .child(engine_section(p, modal, state))
        .child(divider(p).shrink_by(0.0))
        .child(output_section(state, p, modal))
        .child(divider(p).shrink_by(0.0))
        .child(input_section(state, p, modal, &status))
        .child(divider(p).shrink_by(0.0))
        .child(asio_section(p, state));

    let footer = row()
        .w_full()
        .shrink_by(0.0)
        .items_center()
        .gap(8.0)
        .child(
            button(
                p,
                "audio-settings-rescan",
                "RESCAN DEVICES",
                false,
                true,
                State::rescan_audio_settings_modal,
            )
            .tooltip(TooltipId::AudioSettingsRefresh),
        )
        .child(el().grow(1.0).min_w(0.0))
        .child(
            button(
                p,
                "audio-settings-cancel",
                "CANCEL",
                false,
                true,
                State::close_editor,
            )
            .tooltip(TooltipId::AudioSettingsCancel),
        )
        .child(
            button(
                p,
                "audio-settings-apply",
                "APPLY",
                true,
                problem.is_none(),
                State::apply_audio_settings_modal,
            )
            .tooltip(TooltipId::AudioSettingsApply),
        );

    let mut card = col()
        .key("audio-settings-card")
        .w(MODAL_WIDTH)
        .min_w(MODAL_WIDTH)
        .max_h(MODAL_MAX_HEIGHT.min(super::modal_max_height(state)))
        .px(CARD_PAD_X)
        .py(CARD_PAD_Y)
        .gap(CARD_GAP)
        .items_start()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel)
        .border(1.0, p.line)
        .shadow(6.0, 24.0, Color::BLACK.alpha(0.55))
        // Blank parts of the card must not count as the backdrop.
        .on_background_press(|_: &mut State| {})
        .child(header)
        .child(status_badges(p, state.audio_engine_state(), &status));
    if let Some(banner) = banner(p, modal, &status, saved_rate) {
        card = card.child(banner);
    }
    card = card.child(body);
    if let Some(note) = &rate_note {
        card = card.child(
            label(note, TYPE_BUTTON_SMALL, 600.0, p.amber)
                .key("audio-settings-rate-note")
                .wrap()
                .w_full()
                .shrink_by(0.0),
        );
    }
    if let Some(warning) = &warning {
        card = card.child(
            label(warning, TYPE_BUTTON_SMALL, 600.0, p.amber)
                .key("audio-settings-warning")
                .wrap()
                .w_full()
                .shrink_by(0.0),
        );
    }
    // Waiting for a driver, or for the user to pick one, is not an error.
    let problem_ink = if modal.needs_driver() || modal.is_checking() {
        p.amber
    } else {
        p.red
    };
    // Outside the scrolling body, so the reason APPLY is off is always in view.
    if let Some(problem) = &problem {
        card = card.child(
            label(problem, TYPE_BUTTON_SMALL, 600.0, problem_ink)
                .key("audio-settings-problem")
                .wrap()
                .w_full()
                .shrink_by(0.0),
        );
    }
    let card = card.child(divider(p).shrink_by(0.0)).child(footer);

    // The backdrop is the modal, not the card, so the window buttons can sit inside it. They
    // cover the ones in the header and stay usable while the editor blocks everything else.
    let mut overlay = el()
        .key("audio-settings-overlay")
        .role("dialog")
        .label(title)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .w_full()
        .h_full()
        .center()
        .px(24.0)
        .py(24.0)
        .fill(Color::BLACK.alpha(0.72))
        // A fade would show the decks through the card while it opens or closes.
        .transition_motion(Anim::INSTANT, Anim::INSTANT)
        .instant_entrances()
        .modal(false, |state: &mut State| state.close_editor())
        .on_background_press(State::press_audio_settings_backdrop)
        .child(card)
        .child(window_controls.pin(
            None,
            Some(super::WINDOW_CONTROLS_TOP),
            Some(super::WINDOW_CONTROLS_RIGHT),
            None,
        ));
    if let Some(dropdown) = super::modal_dropdown_overlay(state, cx) {
        overlay = overlay.child(dropdown);
    }
    Some(overlay)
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

    fn modal(routing: AudioRoutingConfig) -> AudioSettingsModal {
        AudioSettingsModal::new(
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
    fn pair_list_covers_whole_pairs_and_keeps_a_missing_choice_visible() {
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

    #[test]
    fn collisions_are_found_through_system_default_and_devices_settle_on_free_pairs() {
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
        assert!(modal.validation_error().unwrap().contains("CUE"));
    }

    #[test]
    fn saved_routing_for_missing_channels_does_not_block_other_edits() {
        let mut routing = AudioRoutingConfig::default();
        routing.decks[1].device = Some(DeviceRef::with_id("twin-1", "Twin"));
        routing.decks[1].pair = ChannelPair::CH_5_6;
        let mut modal = modal(routing);
        assert_eq!(modal.validation_error(), None);
        modal.set_pair(Slot::DeckB, ChannelPair::CH_3_4);
        assert!(modal.validation_error().unwrap().contains("DECK B"));
    }

    /// Deck B is saved on 3/4 by default, which a stereo interface does not have.
    #[test]
    fn pairs_beyond_the_device_are_clamped_and_saved_by_apply() {
        let stereo = || AudioDevicesResult {
            generation: 1,
            devices: vec![device("main", "Stereo", 2, 2)],
        };
        let mut modal = AudioSettingsModal::new(AudioRoutingConfig::default(), stereo());
        assert_eq!(modal.draft.decks[1].pair, ChannelPair::CH_1_2);
        assert_eq!(modal.pair_options(Slot::DeckB), [ChannelPair::CH_1_2]);
        assert!(modal.channel_warning().unwrap().contains("DECK B"));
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
        let modal = AudioSettingsModal::new(routing, stereo());
        assert_eq!(modal.draft.cue.as_ref().unwrap().pair, ChannelPair::CH_3_4);
        assert!(modal.channel_warning().unwrap().contains("CUE is set to"));
        assert_eq!(modal.validation_error(), None);
    }

    /// The badge said STOPPED beside "Audio engine running" when no IPC server was up.
    #[test]
    fn engine_state_matches_the_footer_without_an_ipc_server() {
        let mut state = State::new();
        state.stop_ipc();
        let audible = !state.output_status.starts_with("Silent output")
            && !state.output_status.starts_with("Audio unavailable");
        let shown = |state: &State| state.audio_engine_state() == AudioEngineState::Running;
        assert_eq!(shown(&state), audible);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while audible && !state.ipc_audio_status().running {
            assert!(std::time::Instant::now() < deadline, "never sampled");
            state.drain_ipc();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(shown(&state), audible);
    }

    #[test]
    fn only_changed_fields_are_sent() {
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

    /// APPLY is a deliberate choice, so the `audio.set` guard for playing decks must not stop it.
    #[test]
    fn apply_works_while_a_deck_plays() {
        let mut state = State::new();
        state.engine.load_demo_deck(0).unwrap();
        state.engine.play_deck(0);
        state.open_audio_settings_modal();
        state.edit_audio_settings(|modal| modal.draft.buffer_frames = Some(1024));
        state.apply_audio_settings_modal();
        assert!(state.audio_settings_editor().is_none(), "still open");
        assert_eq!(state.settings.audio_routing.buffer_frames, Some(1024));
    }

    fn hosted_device(id: &str, name: &str, host: &str, inputs: u16, outputs: u16) -> AudioDevice {
        let mut device = device(id, name, inputs, outputs);
        device.host = host.to_owned();
        device
    }

    #[test]
    fn every_matrix_slot_marks_exactly_one_dropdown_option_active() {
        let modal = modal(AudioRoutingConfig::default());
        for slot in AudioMatrixSlot::ALL {
            let options = modal.dropdown_options(slot);
            assert!(!options.is_empty(), "{slot:?} has no options");
            assert_eq!(
                options.iter().filter(|(_, active)| *active).count(),
                1,
                "{slot:?} should mark one choice active: {options:?}"
            );
            assert_eq!(AudioMatrixSlot::ALL[slot.index()], slot);
        }
    }

    /// Two ASIO drivers as SLKTR lists them before loading either: stereo, with no rates.
    fn asio_modal(routing: AudioRoutingConfig) -> AudioSettingsModal {
        let unchecked = |id: &str, name: &str| {
            let mut device = hosted_device(id, name, "ASIOnew", 0, 2);
            device.sample_rates.clear();
            device
        };
        AudioSettingsModal::new(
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
    fn asio_drivers_are_picked_by_the_user_and_checked_before_apply() {
        let mut modal = asio_modal(AudioRoutingConfig::default());
        assert_eq!(modal.backend, AudioBackend::Wasapi, "WASAPI is the default");
        let speakers = [
            ("System Default: Speakers · 2 ch".to_owned(), true),
            ("Speakers · 2 ch".to_owned(), false),
        ];
        assert_eq!(modal.dropdown_options(AudioMatrixSlot::Master), speakers);
        assert!(
            modal
                .dropdown_options(AudioMatrixSlot::Cue)
                .iter()
                .all(|(label, _)| !label.contains("ASIO")),
            "a second ASIO driver is not offered for Cue"
        );

        // Switching lists the drivers but loads none, and APPLY waits for a choice.
        modal.set_backend(AudioBackend::AsioNew);
        assert_eq!(modal.draft.master.device, None);
        assert_eq!(modal.begin_asio_check(), None);
        assert_eq!(modal.device_caption(Slot::Master), "Choose an ASIO driver");
        assert!(modal.validation_error().unwrap().contains("Choose an ASIO"));
        assert_eq!(
            modal.dropdown_options(AudioMatrixSlot::Master),
            [
                ("Studio ASIO".to_owned(), false),
                ("Laptop ASIO".to_owned(), false),
            ]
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
        assert!(modal.validation_error().unwrap().contains("Checking"));

        modal.finish_asio_check("asionew:1", Err("it has no outputs".to_owned()));
        assert!(modal.validation_error().unwrap().contains("no outputs"));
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
        assert_eq!(modal.device_caption(Slot::Master), "Studio ASIO · 8 ch");
        assert_eq!(modal.pair_options(Slot::Master).len(), 4);

        modal.set_backend(AudioBackend::Wasapi);
        assert_eq!(
            modal.draft.master.device, None,
            "leaving ASIO uses the default"
        );
        assert_eq!(modal.dropdown_options(AudioMatrixSlot::Master), speakers);
    }

    #[test]
    fn switching_to_asio_without_drivers_explains_itself_and_blocks_apply() {
        let mut modal = modal(AudioRoutingConfig::default());
        modal.set_backend(AudioBackend::AsioNew);
        assert_eq!(modal.draft.master.device, None);
        assert!(modal.dropdown_options(AudioMatrixSlot::Master).is_empty());
        assert_eq!(
            modal.device_caption(Slot::Master),
            "No ASIO drivers installed"
        );
        assert!(modal.validation_error().is_some());
        modal.set_backend(AudioBackend::Wasapi);
        assert_eq!(modal.validation_error(), None);
    }

    /// A saved ASIO driver keeps its channels while it is not loaded, and one from a backend this
    /// build lacks opens the window on WASAPI with the choice kept.
    #[test]
    fn saved_asio_choices_survive_an_unloaded_driver_and_a_missing_backend() {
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
            modal.device_caption(Slot::Master),
            "Studio ASIO (not connected)"
        );
    }

    #[test]
    fn initial_backend_follows_the_master_device_host() {
        let routing = AudioRoutingConfig {
            master: OutputAssignment {
                device: Some(DeviceRef::with_id("asio", "Studio ASIO")),
                pair: ChannelPair::CH_1_2,
            },
            ..Default::default()
        };
        let modal = AudioSettingsModal::new(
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
            vec![("Studio ASIO · 8 ch".to_owned(), true)]
        );
    }

    #[test]
    fn choosing_44_1_and_returning_to_48_sends_and_saves_the_rate() {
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

    #[test]
    fn a_device_without_the_chosen_rate_warns_but_still_allows_apply() {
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
        let modal = AudioSettingsModal::new(routing(44_100), devices());
        assert_eq!(modal.validation_error(), None, "APPLY stays allowed");
        assert_eq!(
            modal.rate_warning().as_deref(),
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
            modal.rate_blocked_reason(44_100, 48_000).as_deref(),
            Some("This device does not support 44.1 kHz.")
        );
        assert_eq!(
            modal.rate_blocked_reason(88_200, 48_000).as_deref(),
            Some("SLKTR runs at 44.1 or 48 kHz.")
        );
    }

    #[test]
    fn a_device_with_neither_engine_rate_blocks_apply() {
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
        let modal = AudioSettingsModal::new(
            routing,
            AudioDevicesResult {
                generation: 1,
                devices: vec![legacy],
            },
        );
        assert_eq!(
            modal.validation_error().as_deref(),
            Some("Legacy Box does not support 44.1 or 48 kHz. Choose another output device.")
        );
        assert_eq!(modal.rate_warning(), None);
    }

    #[test]
    fn rate_text_follows_the_draft_and_reports_a_fallback() {
        assert_eq!(buffer_hint(Some(256), 44_100), "256 frames = 5.8 ms");
        assert_eq!(buffer_hint(Some(256), 48_000), "256 frames = 5.3 ms");
        assert_eq!(
            rate_mismatch_note(44_100, 48_000).as_deref(),
            Some(
                "The device did not accept 44.1 kHz, so SLKTR runs at 48 kHz. Your choice is kept. Check the rate in the device's own settings."
            )
        );
        assert_eq!(rate_mismatch_note(48_000, 48_000), None);
    }
}
