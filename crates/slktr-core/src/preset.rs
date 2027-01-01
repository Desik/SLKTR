//! Versioned sound presets and mapping-profile files.
//!
//! Presets use stable string parameter keys, never numeric `ParamId` indices. Sound presets are
//! FX-scoped: `SoundPreset::apply` writes only FX modules and Master Inserts, leaving deck,
//! transport, isolator and master-state parameters untouched. Unknown and non-FX keys are ignored
//! on load, and missing FX keys take their parameter defaults. `SoundPreset::apply_full` remains
//! for full-console debug snapshots (`dev_state` hot-reload).

use crate::audio::dvs::DvsDeckSettings;
use crate::audio::routing::{
    AudioRoutingConfig, ChannelPair, DeviceRef, InputAssignment, OutputAssignment,
};
use crate::midi::mapping::{MappingProfile, MappingTable, RelativeEncoding};
use crate::midi::presets::validate_preset_name;
use crate::params::{IsolatorMode, ParamId, ParamStore};
use crate::recording::export::{ExportChoices, Mp3Encoder};
pub use crate::tooltips::{Locale, TooltipMode};
use crate::track_meta::KeyNotation;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const PRESET_SCHEMA_VERSION: u32 = 1;
/// v2 resets a legacy saved output device once; future output choices persist again.
pub const SETTINGS_SCHEMA_VERSION: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SoundPreset {
    pub schema_version: u32,
    pub name: String,
    #[serde(default)]
    pub parameters: BTreeMap<String, f32>,
}

impl SoundPreset {
    pub fn from_store(store: &ParamStore, name: &str) -> Self {
        Self {
            schema_version: PRESET_SCHEMA_VERSION,
            name: name.to_owned(),
            parameters: ParamId::all().map(|id| (id.key(), store.get(id))).collect(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version == 0 || self.schema_version > PRESET_SCHEMA_VERSION {
            return Err(format!(
                "unsupported preset schema version {}",
                self.schema_version
            ));
        }
        Ok(())
    }

    /// Applies the preset as one FX-scoped batch.
    ///
    /// Only FX modules and Master Inserts are written (see `is_fx_scoped`). Missing FX keys take
    /// their parameter defaults; unknown keys and non-FX keys in the JSON are ignored, and every
    /// non-FX parameter keeps its current value bit-for-bit.
    pub fn apply(&self, store: &ParamStore) -> Result<(), String> {
        self.validate()?;
        let mut values = store
            .snapshot()
            .into_iter()
            .map(|(_, value)| value)
            .collect::<Vec<_>>();
        for id in ParamId::all().filter(|&id| is_fx_scoped(id)) {
            values[id.index()] = id.spec().default;
        }
        for (key, value) in &self.parameters {
            if let Some(id) = ParamId::from_key(key)
                && is_fx_scoped(id)
            {
                values[id.index()] = id.spec().clamp(*value);
            }
        }
        store.apply_values(&values);
        Ok(())
    }

    /// Applies every parameter in the preset as one full-console batch.
    ///
    /// This is the legacy pre-0.1.5 behavior, retained strictly for debug `dev_state`
    /// hot-reload. Missing keys use defaults, unknown keys are ignored, and non-FX parameters are
    /// written too. User-facing sound presets must use `apply`.
    pub fn apply_full(&self, store: &ParamStore) -> Result<(), String> {
        self.validate()?;
        let mut values = ParamStore::default_values();
        for (key, value) in &self.parameters {
            if let Some(id) = ParamId::from_key(key) {
                values[id.index()] = id.spec().clamp(*value);
            }
        }
        store.apply_values(&values);
        Ok(())
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|error| format!("{error}"))
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        let preset: Self =
            serde_json::from_str(json).map_err(|error| format!("invalid preset JSON: {error}"))?;
        preset.validate()?;
        Ok(preset)
    }
}

/// Whether `id` is an FX-module or Master Insert parameter that sound presets may write.
///
/// The allowlist covers Tape Echo, Reverb, Dub Filter, Dub Siren, Color Filter, Bus Glue, the
/// legacy Dub Drive / Tremolo insert slots, FX path switches and the per-deck / per-pad FX sends
/// belonging to those modules. Deck, transport, isolator, headphone, sampler pad state and master
/// gain / limiter parameters are intentionally excluded.
pub fn is_fx_scoped(id: ParamId) -> bool {
    if matches!(
        id,
        // Tape Echo
        ParamId::ECHO_SYNC
            | ParamId::ECHO_DIVISION
            | ParamId::ECHO_CLOCK_SYNC
            | ParamId::ECHO_ENABLED
            | ParamId::ECHO_TIME_MS
            | ParamId::ECHO_FEEDBACK
            | ParamId::ECHO_TONE
            | ParamId::ECHO_MODULATION
            | ParamId::ECHO_RETURN
            | ParamId::ECHO_SEND
            | ParamId::ECHO_SEND_BANDPASS_HZ
            | ParamId::ECHO_SEND_BANDPASS_Q
            | ParamId::ECHO_PUNCH
            | ParamId::ECHO_TIME_MODE
            | ParamId::DECK_A_ECHO_SEND
            | ParamId::DECK_B_ECHO_SEND
            // Reverb
            | ParamId::REVERB_TYPE
            | ParamId::REVERB_ENABLED
            | ParamId::REVERB_DECAY
            | ParamId::REVERB_DAMPING
            | ParamId::REVERB_TONE
            | ParamId::REVERB_RETURN
            | ParamId::REVERB_SEND
            | ParamId::REVERB_SEND_BANDPASS_HZ
            | ParamId::REVERB_SEND_BANDPASS_Q
            | ParamId::REVERB_PUNCH
            | ParamId::DECK_A_REVERB_SEND
            | ParamId::DECK_B_REVERB_SEND
            // Dub Filter
            | ParamId::FILTER_CUTOFF_HZ
            | ParamId::FILTER_RESONANCE
            | ParamId::FILTER_MODE
            | ParamId::FILTER_ENABLED
            | ParamId::DUB_FILTER_ROUTING
            | ParamId::FILTER_DRIVE
            | ParamId::FILTER_LFO_RATE_HZ
            | ParamId::FILTER_LFO_DEPTH
            | ParamId::FILTER_MIX
            | ParamId::FILTER_LFO_SYNC
            | ParamId::FILTER_LFO_WAVE
            // Dub Siren
            | ParamId::SIREN_WAVEFORM
            | ParamId::SIREN_PITCH_HZ
            | ParamId::SIREN_RATE_HZ
            | ParamId::SIREN_DEPTH
            | ParamId::SIREN_TRIGGER
            | ParamId::SIREN_ECHO_SEND
            | ParamId::SIREN_REVERB_SEND
            | ParamId::SIREN_DRY
            | ParamId::SIREN_LATCH
            | ParamId::SIREN_ENABLED
            | ParamId::SIREN_LFO_SHAPE
            // Master Inserts (Color Filter, Bus Glue and legacy Dub Drive / Tremolo slots)
            | ParamId::COLOR_FILTER_ENABLED
            | ParamId::COLOR_FILTER_SWEEP
            | ParamId::COLOR_FILTER_RESONANCE
            | ParamId::BUS_GLUE_ENABLED
            | ParamId::BUS_GLUE_THRESHOLD_DB
            | ParamId::BUS_GLUE_MIX
            | ParamId::DUB_DRIVE_ENABLED
            | ParamId::DUB_DRIVE_AMOUNT
            | ParamId::DUB_DRIVE_MIX
            | ParamId::TREMOLO_ENABLED
            | ParamId::TREMOLO_RATE_HZ
            | ParamId::TREMOLO_DEPTH
            // FX path switches
            | ParamId::AUX_PUNCH_ENABLED
            | ParamId::DECK_A_FX_ENABLED
            | ParamId::DECK_B_FX_ENABLED
            // Sound System FX Rack (v0.1.9 Phase 2)
            | ParamId::ECHO_PING_PONG
            | ParamId::ECHO_SATURATION
            | ParamId::ECHO_TO_REVERB_SEND
            | ParamId::REVERB_PRE_DELAY_MS
            | ParamId::FX_RETURN_HPF_HZ
            | ParamId::FX_RETURN_LEVEL
            | ParamId::FX_RETURN_KILL
            // Mic Channel DSP & FX sends (MIC_ENABLED stays non-FX-scoped so an OFF Mic stays silent on recall)
            | ParamId::MIC_GAIN_DB
            | ParamId::MIC_HPF_HZ
            | ParamId::MIC_EQ_LOW_DB
            | ParamId::MIC_EQ_HIGH_DB
            | ParamId::MIC_MUTE
            | ParamId::MIC_TALKOVER_ENABLED
            | ParamId::MIC_TALKOVER_DEPTH_DB
            | ParamId::MIC_TALKOVER_THRESHOLD_DB
            | ParamId::MIC_ECHO_SEND
            | ParamId::MIC_REVERB_SEND
            | ParamId::MIC_PITCH_ST
            | ParamId::MIC_VOICE_FILTER
    ) {
        return true;
    }
    ParamId::SAMPLE_ECHO_SEND.contains(&id) || ParamId::SAMPLE_REVERB_SEND.contains(&id)
}

/// The rack's colour vocabulary. Persisted in `settings.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Matte,
    Reggae,
    Preamp,
    Roots,
}

impl Theme {
    pub const ALL: [Theme; 4] = [Theme::Matte, Theme::Reggae, Theme::Preamp, Theme::Roots];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Matte => "matte",
            Self::Reggae => "reggae",
            Self::Preamp => "preamp",
            Self::Roots => "roots",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Matte => "MATTE",
            Self::Reggae => "REGGAE",
            Self::Preamp => "PREAMP",
            Self::Roots => "ROOTS",
        }
    }
}

/// Skin-independent waveform colour preset identifier persisted in `settings.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WaveformColorPresetId {
    #[default]
    RgbClassic,
    Rekordbox3Band,
    DubSoundSystem,
    CoolSpectrum,
    InfraredPop,
}

impl WaveformColorPresetId {
    pub const ALL: [Self; 5] = [
        Self::RgbClassic,
        Self::Rekordbox3Band,
        Self::DubSoundSystem,
        Self::CoolSpectrum,
        Self::InfraredPop,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::RgbClassic => "rgb_classic",
            Self::Rekordbox3Band => "rekordbox_3_band",
            Self::DubSoundSystem => "dub_sound_system",
            Self::CoolSpectrum => "cool_spectrum",
            Self::InfraredPop => "infrared_pop",
        }
    }
}

/// Color view of the deck waveforms. Persisted in `settings.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WaveformView {
    #[default]
    Mono,
    ThreeBand,
}

/// Drawing style of the deck waveforms. Persisted in `settings.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WaveformShape {
    #[default]
    Bars,
    Continuous,
}

/// Reads a saved choice. An unknown one becomes the default instead of refusing the whole file.
fn known_or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let saved = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(saved).unwrap_or_default())
}

/// Reads a saved skin. The two names 0.2.0 used load as the same skin under its new name, and saving
/// always writes the new one. Any other unknown skin becomes the default: refusing it would refuse
/// the whole settings file, and the user would lose every other setting with it.
fn saved_theme<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Theme, D::Error> {
    let saved = serde_json::Value::deserialize(deserializer)?;
    Ok(match saved.as_str() {
        Some("rasta") => Theme::Reggae,
        Some("vintage_rasta") => Theme::Roots,
        _ => serde_json::from_value(saved).unwrap_or_default(),
    })
}

fn default_waveform_ghost_opacity_pct() -> u8 {
    25
}

/// How many decks the rack shows at once. Persisted in `settings.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMode {
    SingleDeck,
    #[default]
    DualDeck,
}

impl LayoutMode {
    pub const ALL: [LayoutMode; 2] = [LayoutMode::SingleDeck, LayoutMode::DualDeck];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::SingleDeck => "single_deck",
            Self::DualDeck => "dual_deck",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SingleDeck => "1 DECK",
            Self::DualDeck => "2 DECK",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::SingleDeck => Self::DualDeck,
            Self::DualDeck => Self::SingleDeck,
        }
    }
}

/// Top-level console UI presentation mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsoleMode {
    /// Classic SLKTR dub-plate / selector layout (default on launch).
    #[default]
    Selector,
    /// Compact v0.1.6 DJ top row with zoomed waveforms and compact 3x4 Master.
    Dj,
}

impl ConsoleMode {
    pub const ALL: [Self; 2] = [Self::Selector, Self::Dj];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Selector => "SELECTOR",
            Self::Dj => "DJ MODE",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Selector => "selector",
            Self::Dj => "dj",
        }
    }

    pub const fn toggled(self) -> Self {
        match self {
            Self::Selector => Self::Dj,
            Self::Dj => Self::Selector,
        }
    }
}

/// Where the headphone cue mix is sent. Persisted in `settings.json`.
///
/// `Off` keeps the historical single-stream routing: the main output carries the stereo
/// master, or split-mono master/cue when `CUE SPLIT` is enabled. `MainCh34` uses the main
/// interface's channels 3/4 on one hardware clock. `Device` feeds a second output endpoint
/// through a drift-compensated ring buffer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PhonesOutput {
    #[default]
    #[serde(alias = "Off")]
    Off,
    #[serde(alias = "MainCh34", alias = "Main Ch 3/4")]
    MainCh34,
    #[serde(alias = "Device")]
    Device(String),
}

impl PhonesOutput {
    pub fn label(&self) -> String {
        match self {
            Self::Off => "OFF / SPLIT".to_owned(),
            Self::MainCh34 => "MAIN CH 3/4".to_owned(),
            Self::Device(name) => name.clone(),
        }
    }

    pub fn is_off(&self) -> bool {
        matches!(self, Self::Off)
    }

    pub fn device_name(&self) -> Option<&str> {
        match self {
            Self::Device(name) => Some(name),
            _ => None,
        }
    }
}

pub const SIDEBAR_WIDTH_DEFAULT: u16 = 212;
pub const SIDEBAR_WIDTH_MIN: u16 = 180;
pub const SIDEBAR_WIDTH_MAX: u16 = 420;

pub const fn default_queue_width() -> u16 {
    250
}
pub fn clamp_queue_width(width: f32, window: f32, sidebar: f32) -> f32 {
    let max = if window > 0.0 {
        (window - sidebar - 572.0).clamp(200.0, 420.0)
    } else {
        420.0
    };
    width.clamp(200.0, max)
}
fn default_sidebar_width() -> u16 {
    SIDEBAR_WIDTH_DEFAULT
}

pub fn clamp_sidebar_width(width: f32, window_w: f32, queue_open: bool) -> f32 {
    const MIN_TABLE_W: f32 = 540.0;
    const QUEUE_W: f32 = 256.0;
    const CHROME_W: f32 = 26.0;
    let min_w = f32::from(SIDEBAR_WIDTH_MIN);
    let max_setting = f32::from(SIDEBAR_WIDTH_MAX);
    let max_for_window = if window_w > 0.0 {
        let reserved = CHROME_W + MIN_TABLE_W + if queue_open { QUEUE_W } else { 0.0 };
        (window_w - reserved).clamp(min_w, max_setting)
    } else {
        max_setting
    };
    let value = if width.is_finite() {
        width
    } else {
        f32::from(SIDEBAR_WIDTH_DEFAULT)
    };
    value.clamp(min_w, max_for_window)
}

fn default_track_seconds() -> u32 {
    12
}

fn default_true() -> bool {
    true
}

/// MIDI ports and controller behaviour. Persisted in `settings.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiSettings {
    /// `None` picks a port automatically.
    #[serde(default)]
    pub input_port: Option<String>,
    #[serde(default)]
    pub output_port: Option<String>,
    /// Send button lights to the controller.
    #[serde(default = "default_true")]
    pub feedback_enabled: bool,
    /// Used by every binding that does not set its own soft-takeover.
    #[serde(default)]
    pub soft_takeover: bool,
    /// The starter or user MIDI preset loaded last.
    #[serde(default)]
    pub active_preset: Option<String>,
    /// MIDI Learn: a fine message that follows the learned CC raises the mapping to 14-bit.
    #[serde(default = "default_true")]
    pub learn_fourteen_bit: bool,
    /// MIDI Learn: the step format of an endless encoder. `None` learns an absolute control.
    #[serde(default)]
    pub learn_relative: Option<RelativeEncoding>,
}

impl Default for MidiSettings {
    fn default() -> Self {
        Self {
            input_port: None,
            output_port: None,
            feedback_enabled: true,
            soft_takeover: false,
            active_preset: None,
            learn_fourteen_bit: true,
            learn_relative: None,
        }
    }
}

/// What a deck's top-right knob controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeckKnobMode {
    /// The input trim.
    #[default]
    Gain,
    /// The channel fader, the same control as A VOL or B VOL.
    Vol,
}

/// Pitch fader range a deck starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultPitchRange {
    #[default]
    Pct8,
    Pct12,
}

/// User isolator split frequencies, replacing the ones of the isolator mode.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomCrossoversHz {
    pub sub_hz: f32,
    pub bass_hz: f32,
    pub mid_hz: f32,
}

// Saved values come from JSON, which has no NaN.
impl Eq for CustomCrossoversHz {}

impl CustomCrossoversHz {
    /// Keeps the three splits inside their ranges and at least a factor of 1.2 apart. A
    /// non-finite value takes the Sound System split.
    pub fn clamped(self) -> Self {
        let [sub, bass, mid] = IsolatorMode::SoundSystem.crossovers_hz();
        let finite = |value: f32, default: f32| if value.is_finite() { value } else { default };
        let sub_hz = finite(self.sub_hz, sub).clamp(40.0, 1_000.0);
        let bass_hz =
            finite(self.bass_hz, bass).clamp(sub_hz.mul_add(1.2, 0.0).max(100.0), 5_000.0);
        let mid_hz = finite(self.mid_hz, mid).clamp(bass_hz.mul_add(1.2, 0.0).max(500.0), 12_000.0);
        Self {
            sub_hz,
            bass_hz,
            mid_hz,
        }
    }
}

/// Saved crossfader curve. The order matches the `CROSSFADER_CURVE` parameter choices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossfaderCurveSetting {
    #[default]
    Blend,
    Cut,
    Linear,
}

impl CrossfaderCurveSetting {
    /// An unknown choice is the default curve.
    pub fn from_choice(choice: usize) -> Self {
        match choice {
            1 => Self::Cut,
            2 => Self::Linear,
            _ => Self::Blend,
        }
    }

    pub fn to_choice(self) -> usize {
        self as usize
    }
}

/// Deck and mixer feel. Persisted in `settings.json`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckMixerSettings {
    /// `None` uses the splits of the isolator mode.
    #[serde(deserialize_with = "known_or_default")]
    pub custom_crossovers: Option<CustomCrossoversHz>,
    #[serde(deserialize_with = "known_or_default")]
    pub default_pitch_range: DefaultPitchRange,
    #[serde(deserialize_with = "known_or_default")]
    pub crossfader_curve: CrossfaderCurveSetting,
    /// Crossfader travel before the far deck is heard, `0.0..=25.0` percent.
    pub crossfader_cut_in_pct: f32,
    /// `0..=2000` ms.
    pub vinyl_start_ms: u16,
    /// `20..=2000` ms.
    pub vinyl_brake_ms: u16,
    pub split_mono_cue: bool,
}

impl Eq for DeckMixerSettings {}

impl Default for DeckMixerSettings {
    fn default() -> Self {
        Self {
            custom_crossovers: None,
            default_pitch_range: DefaultPitchRange::default(),
            crossfader_curve: CrossfaderCurveSetting::default(),
            crossfader_cut_in_pct: 1.0,
            vinyl_start_ms: 10,
            vinyl_brake_ms: 80,
            split_mono_cue: false,
        }
    }
}

impl DeckMixerSettings {
    /// A copy with every number inside its range.
    pub fn sanitized(&self) -> Self {
        let cut_in = if self.crossfader_cut_in_pct.is_finite() {
            self.crossfader_cut_in_pct.clamp(0.0, 25.0)
        } else {
            Self::default().crossfader_cut_in_pct
        };
        Self {
            custom_crossovers: self.custom_crossovers.map(CustomCrossoversHz::clamped),
            crossfader_cut_in_pct: cut_in,
            vinyl_start_ms: self.vinyl_start_ms.min(2_000),
            vinyl_brake_ms: self.vinyl_brake_ms.clamp(20, 2_000),
            ..*self
        }
    }
}

/// A module that takes one unit slot under the decks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitSlotId {
    TapeEcho,
    Reverb,
    DubFilter,
    AuxPunch,
    DubSiren,
    Mic,
}

impl UnitSlotId {
    /// Default order.
    pub const ALL: [Self; 6] = [
        Self::TapeEcho,
        Self::Reverb,
        Self::DubFilter,
        Self::AuxPunch,
        Self::DubSiren,
        Self::Mic,
    ];
}

/// A module that takes a full-width row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FullRowId {
    FxRack,
    Sampler,
    Library,
}

impl FullRowId {
    /// Default order.
    pub const ALL: [Self; 3] = [Self::Library, Self::FxRack, Self::Sampler];
}

/// Order and visibility of the modules below the decks and master, which stay fixed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutConfig {
    pub mirrored_decks: bool,
    #[serde(deserialize_with = "known_items")]
    pub unit_slots: Vec<UnitSlotId>,
    #[serde(deserialize_with = "known_items")]
    pub full_rows: Vec<FullRowId>,
    pub show_fx_rack: bool,
    pub show_sampler: bool,
    pub show_library: bool,
    pub show_mic: bool,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            mirrored_decks: false,
            unit_slots: UnitSlotId::ALL.to_vec(),
            full_rows: FullRowId::ALL.to_vec(),
            show_fx_rack: true,
            show_sampler: true,
            show_library: true,
            show_mic: false,
        }
    }
}

impl LayoutConfig {
    /// A copy that lists every module exactly once: repeats go, missing ones are appended in the
    /// default order.
    pub fn sanitized(&self) -> Self {
        fn complete<T: Copy + PartialEq>(saved: &[T], all: &[T]) -> Vec<T> {
            let mut out = Vec::with_capacity(all.len());
            for &item in saved.iter().chain(all) {
                if !out.contains(&item) {
                    out.push(item);
                }
            }
            out
        }
        Self {
            unit_slots: complete(&self.unit_slots, &UnitSlotId::ALL),
            full_rows: complete(&self.full_rows, &FullRowId::ALL),
            mirrored_decks: self.mirrored_decks,
            show_fx_rack: self.show_fx_rack,
            show_sampler: self.show_sampler,
            show_library: self.show_library,
            show_mic: self.show_mic,
        }
    }
}

/// Reads a saved list, skipping entries this version does not know.
fn known_items<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned,
{
    let saved = serde_json::Value::deserialize(deserializer)?;
    let serde_json::Value::Array(items) = saved else {
        return Ok(Vec::new());
    };
    Ok(items
        .into_iter()
        .filter_map(|item| serde_json::from_value(item).ok())
        .collect())
}

/// Canonical form of a skin slug: trimmed, lower case, with the 0.2.0 names mapped to the new ones.
/// An empty slug, or one that is not safe as a file name, is `matte`.
pub fn normalize_skin_id(raw: &str) -> String {
    let slug = raw.trim().to_ascii_lowercase();
    match slug.as_str() {
        "rasta" => "reggae".to_owned(),
        "vintage_rasta" => "roots".to_owned(),
        _ if !slug.is_empty()
            && slug
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_') =>
        {
            slug
        }
        _ => Theme::Matte.key().to_owned(),
    }
}

/// How often the waveforms may redraw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveformFpsCap {
    Fps30,
    #[default]
    Fps60,
    /// Follows the display's refresh rate.
    DisplayRate,
}

impl WaveformFpsCap {
    pub const ALL: [Self; 3] = [Self::Fps30, Self::Fps60, Self::DisplayRate];

    pub fn label(self) -> &'static str {
        match self {
            Self::Fps30 => "30 fps",
            Self::Fps60 => "60 fps",
            Self::DisplayRate => "Display rate",
        }
    }

    /// Frames per second to hold to. `None` follows the display.
    pub fn target_fps(self) -> Option<u32> {
        match self {
            Self::Fps30 => Some(30),
            Self::Fps60 => Some(60),
            Self::DisplayRate => None,
        }
    }

    /// Time one frame may take in ms. `0.0` when the cap follows the display, which has no fixed
    /// budget.
    pub fn frame_budget_ms(self) -> f32 {
        self.target_fps().map_or(0.0, |fps| 1_000.0 / fps as f32)
    }
}

/// Rendering preferences. Persisted in `settings.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerformanceSettings {
    #[serde(deserialize_with = "known_or_default")]
    pub waveform_fps_cap: WaveformFpsCap,
    pub reduce_when_minimized: bool,
    pub pause_hidden_previews: bool,
}

impl Default for PerformanceSettings {
    fn default() -> Self {
        Self {
            waveform_fps_cap: WaveformFpsCap::default(),
            reduce_when_minimized: true,
            pause_hidden_previews: true,
        }
    }
}

/// Persisted UI preferences, stored beside the preset and mapping profiles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    pub schema_version: u32,
    #[serde(default, deserialize_with = "saved_theme")]
    pub theme: Theme,
    pub layout: LayoutMode,
    /// Console presentation mode. Older settings without this field load as Selector.
    #[serde(default)]
    pub console_mode: ConsoleMode,
    #[serde(default)]
    pub sampler_hidden: bool,
    /// `None` selects the system default output.
    #[serde(default)]
    pub output_device: Option<String>,
    #[serde(default)]
    pub deck_a_input_device: Option<String>,
    #[serde(default)]
    pub deck_b_input_device: Option<String>,
    /// Dedicated Mic Channel input device (`None` selects the system default input).
    #[serde(default)]
    pub mic_input_device: Option<String>,
    /// Dedicated headphone cue routing. Older files without this field load as `Off`.
    #[serde(default)]
    pub phones_output: PhonesOutput,
    /// Wanted multi-channel routing. It replaces the device fields above, which stay so older
    /// files load and older versions can still read new files.
    #[serde(default)]
    pub audio_routing: AudioRoutingConfig,
    /// Timecode vinyl settings for decks A and B. Older files load as INT with the defaults.
    #[serde(default)]
    pub dvs: [DvsDeckSettings; 2],
    /// Shows the timecode vinyl controls. While off, both decks stay in INT.
    #[serde(default)]
    pub dvs_enabled: bool,
    /// Look for a newer release at launch.
    #[serde(default = "default_true")]
    pub check_for_updates: bool,
    /// Where recordings are made, and the first folder that the export window offers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_folder: Option<PathBuf>,
    /// Also records the music without the mic, and the mic alone.
    #[serde(default)]
    pub record_multitrack: bool,
    /// How many seconds the audience must hear a track before the tracklist gets it.
    #[serde(default = "default_track_seconds")]
    pub record_track_seconds: u32,
    /// SAVE skips the export window: full quality, every recorded track and the last choices.
    #[serde(default)]
    pub record_quick_save: bool,
    /// The choices of the last export.
    #[serde(default)]
    pub record_export: ExportChoices,
    /// The program that makes MP3 files. Older files load as the built-in encoder.
    #[serde(default, deserialize_with = "known_or_default")]
    pub mp3_encoder: Mp3Encoder,
    /// MIDI ports, LED feedback and soft-takeover. Older files load with the defaults.
    #[serde(default)]
    pub midi: MidiSettings,
    /// Phase 2 key readout preference. Older settings without this field load as Standard.
    #[serde(default)]
    pub key_notation: KeyNotation,
    /// Resizable left library sidebar width in logical pixels.
    #[serde(default = "default_sidebar_width")]
    pub library_sidebar_width: u16,
    #[serde(default = "default_queue_width")]
    pub queue_panel_width: u16,
    /// Tooltip detail level. Older settings without this field load as Detailed.
    #[serde(default)]
    pub tooltip_mode: TooltipMode,
    /// Interface and tooltip language. Older settings without this field load as English.
    #[serde(default)]
    pub locale: Locale,
    /// Starred FX preset names per module (`module.key()` -> ordered list of preset names).
    /// Empty by default so header favorite pills stay hidden until the user stars a preset.
    #[serde(default)]
    pub fx_preset_favorites: BTreeMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "known_or_default")]
    pub waveform_view: WaveformView,
    #[serde(default, deserialize_with = "known_or_default")]
    pub waveform_shape: WaveformShape,
    /// Skin-independent waveform color preset for 3-band and stem modes.
    #[serde(default)]
    pub waveform_color_preset: WaveformColorPresetId,
    /// Optional per-preset 4-layer sRGB `[r, g, b]` overrides keyed by `WaveformColorPresetId::key()`.
    #[serde(default)]
    pub waveform_custom_colors: BTreeMap<String, [[u8; 3]; 4]>,
    /// Opacity percentage (`0..=60`, default `25`) for ghosted muted waveform layers.
    #[serde(default = "default_waveform_ghost_opacity_pct")]
    pub waveform_ghost_opacity_pct: u8,
    /// Isolator mode of both decks. Older files load as Sound System.
    #[serde(default, deserialize_with = "known_or_default")]
    pub isolator_mode: IsolatorMode,
    /// GAIN or VOL on the top-right knob of decks A and B.
    #[serde(default, deserialize_with = "known_or_default")]
    pub deck_knob_mode: [DeckKnobMode; 2],
    /// Selected skin slug, which may name a user skin. `None` follows `theme`; read it through
    /// [`Self::effective_skin_id`].
    #[serde(default, deserialize_with = "known_or_default")]
    pub skin_id: Option<String>,
    /// Deck and mixer feel. A damaged section falls back to its defaults.
    #[serde(default, deserialize_with = "known_or_default")]
    pub deck_mixer: DeckMixerSettings,
    /// Module order and visibility.
    #[serde(default, deserialize_with = "known_or_default")]
    pub layout_config: LayoutConfig,
    /// User keyboard shortcut overrides.
    #[serde(default, deserialize_with = "known_or_default")]
    pub keybinds: crate::actions::KeybindMap,
    /// Rendering preferences. A damaged section falls back to its defaults.
    #[serde(default, deserialize_with = "known_or_default")]
    pub performance: PerformanceSettings,
    /// How many automatic library backups to keep. `0` keeps them all.
    #[serde(default = "default_automatic_backups")]
    pub automatic_backups: u32,
    /// Folders where the user saved backups, including ones on drives that are not connected now.
    #[serde(default, deserialize_with = "known_or_default")]
    pub backup_folders: Vec<PathBuf>,
}

fn default_automatic_backups() -> u32 {
    10
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            theme: Theme::default(),
            layout: LayoutMode::default(),
            console_mode: ConsoleMode::default(),
            sampler_hidden: false,
            output_device: None,
            deck_a_input_device: None,
            deck_b_input_device: None,
            mic_input_device: None,
            phones_output: PhonesOutput::Off,
            audio_routing: AudioRoutingConfig::default(),
            dvs: [DvsDeckSettings::default(); 2],
            dvs_enabled: false,
            check_for_updates: true,
            recording_folder: None,
            record_multitrack: false,
            record_track_seconds: default_track_seconds(),
            record_quick_save: false,
            record_export: ExportChoices::default(),
            mp3_encoder: Mp3Encoder::default(),
            midi: MidiSettings::default(),
            key_notation: KeyNotation::Standard,
            library_sidebar_width: SIDEBAR_WIDTH_DEFAULT,
            queue_panel_width: default_queue_width(),
            tooltip_mode: TooltipMode::default(),
            locale: Locale::default(),
            fx_preset_favorites: BTreeMap::new(),
            waveform_view: WaveformView::default(),
            waveform_shape: WaveformShape::default(),
            waveform_color_preset: WaveformColorPresetId::default(),
            waveform_custom_colors: BTreeMap::new(),
            waveform_ghost_opacity_pct: default_waveform_ghost_opacity_pct(),
            isolator_mode: IsolatorMode::default(),
            deck_knob_mode: [DeckKnobMode::default(); 2],
            skin_id: None,
            deck_mixer: DeckMixerSettings::default(),
            layout_config: LayoutConfig::default(),
            keybinds: crate::actions::KeybindMap::default(),
            performance: PerformanceSettings::default(),
            automatic_backups: default_automatic_backups(),
            backup_folders: Vec::new(),
        }
    }
}

impl AppSettings {
    /// The skin to show: `skin_id` when set, else the `theme` slug.
    pub fn effective_skin_id(&self) -> String {
        normalize_skin_id(self.skin_id.as_deref().unwrap_or(self.theme.key()))
    }

    /// Ordered indices of valid starred presets for `module`, capped to [`ModuleKind::max_favorites`].
    pub fn fx_favorite_indices(&self, module: ModuleKind) -> Vec<usize> {
        let Some(names) = self.fx_preset_favorites.get(module.key()) else {
            return Vec::new();
        };
        let presets = module.presets();
        let cap = module.max_favorites();
        let mut out = Vec::with_capacity(names.len().min(cap));
        for name in names {
            if out.len() >= cap {
                break;
            }
            if let Some(index) = presets.iter().position(|p| p.name == name)
                && !out.contains(&index)
            {
                out.push(index);
            }
        }
        out
    }

    /// Returns whether `index` is currently starred for `module`.
    pub fn is_fx_favorite(&self, module: ModuleKind, index: usize) -> bool {
        self.fx_favorite_indices(module).contains(&index)
    }

    /// Stars or unstars `index` for `module`. Returns `true` if the preset is now starred, or
    /// `false` if it was removed, out of range, or the module is already at its favorite cap.
    pub fn toggle_fx_favorite(&mut self, module: ModuleKind, index: usize) -> bool {
        let Some(preset) = module.presets().get(index) else {
            return false;
        };
        let name = preset.name.to_owned();
        let key = module.key().to_owned();
        let cap = module.max_favorites();
        let list = self.fx_preset_favorites.entry(key.clone()).or_default();
        if let Some(pos) = list.iter().position(|entry| entry == &name) {
            list.remove(pos);
            if list.is_empty() {
                self.fx_preset_favorites.remove(&key);
            }
            return false;
        }
        // Compact any stale names before enforcing the slot cap.
        let presets = module.presets();
        list.retain(|entry| presets.iter().any(|p| p.name == entry));
        if list.len() >= cap {
            return false;
        }
        list.push(name);
        true
    }
    /// Brings an older settings file forward. v1 stored an output-device choice; the next launch
    /// deliberately starts on System Default once. Theme, layout and input choices are kept.
    fn migrate(&mut self) -> Result<bool, String> {
        match self.schema_version {
            1 => {
                self.output_device = None;
                self.schema_version = SETTINGS_SCHEMA_VERSION;
                Ok(true)
            }
            SETTINGS_SCHEMA_VERSION => Ok(false),
            other => Err(format!("unsupported settings schema version {other}")),
        }
    }

    /// Fills unset `audio_routing` devices from the legacy fields. Runs on every load and never
    /// replaces a routing choice that is already set.
    ///
    /// Code that changes `audio_routing` must call [`Self::mirror_routing_to_legacy_fields`]
    /// before saving, or a cleared choice comes back from its legacy field on the next load.
    pub fn sync_legacy_routing_fields(&mut self) {
        let routing = &mut self.audio_routing;
        if routing.master.device.is_none() {
            routing.master.device = self.output_device.as_deref().map(DeviceRef::from_name);
        }
        if routing.cue.is_none() {
            routing.cue = match &self.phones_output {
                PhonesOutput::Off => None,
                PhonesOutput::MainCh34 => Some(OutputAssignment {
                    device: None,
                    pair: ChannelPair::CH_3_4,
                }),
                PhonesOutput::Device(name) => Some(OutputAssignment {
                    device: Some(DeviceRef::from_name(name)),
                    pair: ChannelPair::CH_1_2,
                }),
            };
            // An old file may name one device for both main and phones. Dropping only the cue
            // keeps that file loadable instead of losing every setting to `validate`.
            if routing.validate().is_err() {
                routing.cue = None;
            }
        }

        let fill_input = |input: &mut InputAssignment, legacy: &Option<String>| {
            if input.device.is_none()
                && let Some(name) = legacy
            {
                input.device = Some(DeviceRef::from_name(name));
                // Legacy capture always read the first two channels, on every slot.
                input.pair = ChannelPair::CH_1_2;
            }
        };
        let [deck_a, deck_b] = &mut routing.decks;
        fill_input(deck_a, &self.deck_a_input_device);
        fill_input(deck_b, &self.deck_b_input_device);
        fill_input(&mut routing.mic, &self.mic_input_device);
    }

    /// Copies `audio_routing` back to the legacy fields. Call it after changing `audio_routing`.
    /// Cue routes the legacy selector cannot express become `Off`.
    pub fn mirror_routing_to_legacy_fields(&mut self) {
        let name = |device: &Option<DeviceRef>| device.as_ref().map(|device| device.name.clone());
        let routing = &self.audio_routing;
        self.output_device = name(&routing.master.device);
        self.phones_output = match &routing.cue {
            Some(cue) if routing.is_same_output_as_master(cue.device.as_ref()) => {
                if cue.pair == ChannelPair::CH_3_4 {
                    PhonesOutput::MainCh34
                } else {
                    PhonesOutput::Off
                }
            }
            Some(cue) => name(&cue.device).map_or(PhonesOutput::Off, PhonesOutput::Device),
            None => PhonesOutput::Off,
        };
        self.deck_a_input_device = name(&routing.decks[0].device);
        self.deck_b_input_device = name(&routing.decks[1].device);
        self.mic_input_device = name(&routing.mic.device);
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != SETTINGS_SCHEMA_VERSION {
            return Err(format!(
                "unsupported settings schema version {}",
                self.schema_version
            ));
        }
        self.audio_routing.validate()
    }
}

/// The four independently recallable effect modules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleKind {
    Siren = 0,
    Echo = 1,
    Reverb = 2,
    Filter = 3,
    Mic = 4,
}

impl ModuleKind {
    pub const COUNT: usize = 5;
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Siren => "siren",
            Self::Echo => "echo",
            Self::Reverb => "reverb",
            Self::Filter => "filter",
            Self::Mic => "mic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Siren => "Dub siren",
            Self::Echo => "Tape echo",
            Self::Reverb => "Reverb",
            Self::Filter => "Dub filter",
            Self::Mic => "Microphone",
        }
    }

    pub fn presets(self) -> &'static [ModulePreset] {
        match self {
            Self::Siren => &SIREN_PRESETS,
            Self::Echo => &ECHO_PRESETS,
            Self::Reverb => &REVERB_PRESETS,
            Self::Filter => &FILTER_PRESETS,
            Self::Mic => &MIC_PRESETS,
        }
    }

    /// Maximum number of starred quick-recall pills shown in this module's header.
    /// Tape Echo reserves slot 4 for `CLK`, leaving 3 favorite slots; other modules allow 4.
    pub fn max_favorites(self) -> usize {
        match self {
            Self::Echo => 3,
            Self::Mic => 2,
            Self::Siren | Self::Reverb | Self::Filter => 4,
        }
    }
}

/// A code-defined preset for one effect module. Applying it never writes another module.
#[derive(Clone, Copy, Debug)]
pub struct ModulePreset {
    pub name: &'static str,
    pub values: &'static [(ParamId, f32)],
}

// Keep input gain, device, power, mute, PTT and talkover independent of tone changes.
macro_rules! mic_preset {
    ($name:literal, $hpf:expr, $low:expr, $high:expr, $echo:expr, $verb:expr, $pitch:expr,
     $voice:expr) => {
        ModulePreset {
            name: $name,
            values: &[
                (ParamId::MIC_HPF_HZ, $hpf),
                (ParamId::MIC_EQ_LOW_DB, $low),
                (ParamId::MIC_EQ_HIGH_DB, $high),
                (ParamId::MIC_ECHO_SEND, $echo),
                (ParamId::MIC_REVERB_SEND, $verb),
                (ParamId::MIC_PITCH_ST, $pitch),
                (ParamId::MIC_VOICE_FILTER, $voice),
            ],
        }
    };
}

// Columns: HPF, low EQ, high EQ, echo send, reverb send, pitch (st), megaphone filter.
const MIC_PRESETS: [ModulePreset; 7] = [
    mic_preset!("Default", 90.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
    mic_preset!("Broadcast", 100.0, 1.5, 2.5, 0.0, 0.0, 0.0, 0.0),
    mic_preset!("Club Hype", 150.0, -3.0, 3.5, 0.18, 0.14, 0.0, 0.0),
    mic_preset!("Dub MC", 140.0, -2.0, 1.0, 0.40, 0.12, 0.0, 0.0),
    mic_preset!("Sonidero Clásico", 110.0, 1.5, 0.5, 0.30, 0.28, -3.0, 0.0),
    mic_preset!("Sonidero Profundo", 90.0, 2.5, -1.0, 0.48, 0.40, -5.0, 0.0),
    mic_preset!("Megaphone", 200.0, -4.0, 2.0, 0.06, 0.0, 0.0, 1.0),
];

impl ModulePreset {
    /// Applies this registry entry as one batch, leaving every unrelated parameter untouched.
    pub fn apply(&self, store: &ParamStore) {
        let mut values = store
            .snapshot()
            .into_iter()
            .map(|(_, value)| value)
            .collect::<Vec<_>>();
        for &(id, value) in self.values {
            values[id.index()] = id.spec().clamp(value);
        }
        store.apply_values(&values);
    }
}

// LFO shape indices: 0 Sine, 1 Square, 2 Ramp Down, 3 Ramp Up, 4 Chopper, 5 Clash.
const SIREN_PRESETS: [ModulePreset; 18] = [
    ModulePreset {
        name: "Default",
        values: &[
            (ParamId::SIREN_WAVEFORM, 0.0),
            (ParamId::SIREN_LFO_SHAPE, 0.0),
            (ParamId::SIREN_PITCH_HZ, 330.0),
            (ParamId::SIREN_RATE_HZ, 0.55),
            (ParamId::SIREN_DEPTH, 0.45),
            (ParamId::SIREN_DRY, 1.0),
            (ParamId::SIREN_ECHO_SEND, 0.30),
            (ParamId::SIREN_REVERB_SEND, 0.0),
        ],
    },
    ModulePreset {
        name: "Sweep Riser",
        values: &[
            (ParamId::SIREN_WAVEFORM, 2.0),
            (ParamId::SIREN_LFO_SHAPE, 3.0),
            (ParamId::SIREN_PITCH_HZ, 500.0),
            (ParamId::SIREN_RATE_HZ, 0.12),
            (ParamId::SIREN_DEPTH, 1.0),
            (ParamId::SIREN_DRY, 0.75),
            (ParamId::SIREN_ECHO_SEND, 0.40),
            (ParamId::SIREN_REVERB_SEND, 0.35),
        ],
    },
    ModulePreset {
        name: "Laser Drop",
        values: &[
            (ParamId::SIREN_WAVEFORM, 1.0),
            (ParamId::SIREN_LFO_SHAPE, 2.0),
            (ParamId::SIREN_PITCH_HZ, 900.0),
            (ParamId::SIREN_RATE_HZ, 3.0),
            (ParamId::SIREN_DEPTH, 1.0),
            (ParamId::SIREN_DRY, 0.85),
            (ParamId::SIREN_ECHO_SEND, 0.45),
            (ParamId::SIREN_REVERB_SEND, 0.15),
        ],
    },
    ModulePreset {
        name: "Sub Drop",
        values: &[
            (ParamId::SIREN_WAVEFORM, 0.0),
            (ParamId::SIREN_LFO_SHAPE, 2.0),
            (ParamId::SIREN_PITCH_HZ, 110.0),
            (ParamId::SIREN_RATE_HZ, 0.35),
            (ParamId::SIREN_DEPTH, 0.90),
            (ParamId::SIREN_DRY, 1.0),
            (ParamId::SIREN_ECHO_SEND, 0.10),
            (ParamId::SIREN_REVERB_SEND, 0.10),
        ],
    },
    ModulePreset {
        name: "Lickshot (Classic Yard)",
        values: &[
            (ParamId::SIREN_WAVEFORM, 1.0),
            (ParamId::SIREN_LFO_SHAPE, 2.0),
            (ParamId::SIREN_PITCH_HZ, 700.0),
            (ParamId::SIREN_RATE_HZ, 6.5),
            (ParamId::SIREN_DEPTH, 0.85),
            (ParamId::SIREN_DRY, 0.85),
            (ParamId::SIREN_ECHO_SEND, 0.55),
            (ParamId::SIREN_REVERB_SEND, 0.22),
        ],
    },
    ModulePreset {
        name: "Roots Whoop",
        values: &[
            (ParamId::SIREN_WAVEFORM, 0.0),
            (ParamId::SIREN_LFO_SHAPE, 3.0),
            (ParamId::SIREN_PITCH_HZ, 300.0),
            (ParamId::SIREN_RATE_HZ, 1.6),
            (ParamId::SIREN_DEPTH, 0.90),
            (ParamId::SIREN_DRY, 0.82),
            (ParamId::SIREN_ECHO_SEND, 0.60),
            (ParamId::SIREN_REVERB_SEND, 0.18),
        ],
    },
    ModulePreset {
        name: "Slow Wail",
        values: &[
            (ParamId::SIREN_WAVEFORM, 0.0),
            (ParamId::SIREN_LFO_SHAPE, 0.0),
            (ParamId::SIREN_PITCH_HZ, 520.0),
            (ParamId::SIREN_RATE_HZ, 0.5),
            (ParamId::SIREN_DEPTH, 0.95),
            (ParamId::SIREN_DRY, 0.78),
            (ParamId::SIREN_ECHO_SEND, 0.62),
            (ParamId::SIREN_REVERB_SEND, 0.26),
        ],
    },
    ModulePreset {
        name: "Two-Tone Claxon",
        values: &[
            (ParamId::SIREN_WAVEFORM, 1.0),
            (ParamId::SIREN_LFO_SHAPE, 1.0),
            (ParamId::SIREN_PITCH_HZ, 560.0),
            (ParamId::SIREN_RATE_HZ, 3.2),
            (ParamId::SIREN_DEPTH, 0.85),
            (ParamId::SIREN_DRY, 0.85),
            (ParamId::SIREN_ECHO_SEND, 0.18),
            (ParamId::SIREN_REVERB_SEND, 0.30),
        ],
    },
    ModulePreset {
        name: "Chopper",
        values: &[
            (ParamId::SIREN_WAVEFORM, 1.0),
            (ParamId::SIREN_LFO_SHAPE, 4.0),
            (ParamId::SIREN_PITCH_HZ, 440.0),
            (ParamId::SIREN_RATE_HZ, 7.5),
            (ParamId::SIREN_DEPTH, 0.95),
            (ParamId::SIREN_DRY, 0.82),
            (ParamId::SIREN_ECHO_SEND, 0.32),
            (ParamId::SIREN_REVERB_SEND, 0.12),
        ],
    },
    ModulePreset {
        name: "Machine Gun",
        values: &[
            (ParamId::SIREN_WAVEFORM, 2.0),
            (ParamId::SIREN_LFO_SHAPE, 4.0),
            (ParamId::SIREN_PITCH_HZ, 520.0),
            (ParamId::SIREN_RATE_HZ, 14.0),
            (ParamId::SIREN_DEPTH, 1.0),
            (ParamId::SIREN_DRY, 0.88),
            (ParamId::SIREN_ECHO_SEND, 0.18),
            (ParamId::SIREN_REVERB_SEND, 0.05),
        ],
    },
    ModulePreset {
        name: "Sub Foghorn",
        values: &[
            (ParamId::SIREN_WAVEFORM, 2.0),
            (ParamId::SIREN_LFO_SHAPE, 0.0),
            (ParamId::SIREN_PITCH_HZ, 90.0),
            (ParamId::SIREN_RATE_HZ, 0.30),
            (ParamId::SIREN_DEPTH, 0.45),
            (ParamId::SIREN_DRY, 0.70),
            (ParamId::SIREN_ECHO_SEND, 0.30),
            (ParamId::SIREN_REVERB_SEND, 0.55),
        ],
    },
    ModulePreset {
        name: "Space UFO",
        values: &[
            (ParamId::SIREN_WAVEFORM, 0.0),
            (ParamId::SIREN_LFO_SHAPE, 0.0),
            (ParamId::SIREN_PITCH_HZ, 480.0),
            (ParamId::SIREN_RATE_HZ, 5.5),
            (ParamId::SIREN_DEPTH, 0.95),
            (ParamId::SIREN_DRY, 0.65),
            (ParamId::SIREN_ECHO_SEND, 0.60),
            (ParamId::SIREN_REVERB_SEND, 0.25),
        ],
    },
    ModulePreset {
        name: "Dub Chirp",
        values: &[
            (ParamId::SIREN_WAVEFORM, 0.0),
            (ParamId::SIREN_LFO_SHAPE, 3.0),
            (ParamId::SIREN_PITCH_HZ, 900.0),
            (ParamId::SIREN_RATE_HZ, 8.0),
            (ParamId::SIREN_DEPTH, 0.60),
            (ParamId::SIREN_DRY, 0.45),
            (ParamId::SIREN_ECHO_SEND, 0.70),
            (ParamId::SIREN_REVERB_SEND, 0.18),
        ],
    },
    ModulePreset {
        name: "Yard Beacon",
        values: &[
            (ParamId::SIREN_WAVEFORM, 3.0),
            (ParamId::SIREN_LFO_SHAPE, 1.0),
            (ParamId::SIREN_PITCH_HZ, 460.0),
            (ParamId::SIREN_RATE_HZ, 2.4),
            (ParamId::SIREN_DEPTH, 0.75),
            (ParamId::SIREN_DRY, 0.80),
            (ParamId::SIREN_ECHO_SEND, 0.32),
            (ParamId::SIREN_REVERB_SEND, 0.28),
        ],
    },
    ModulePreset {
        name: "Ghost Signal",
        values: &[
            (ParamId::SIREN_WAVEFORM, 3.0),
            (ParamId::SIREN_LFO_SHAPE, 0.0),
            (ParamId::SIREN_PITCH_HZ, 400.0),
            (ParamId::SIREN_RATE_HZ, 0.40),
            (ParamId::SIREN_DEPTH, 0.40),
            (ParamId::SIREN_DRY, 0.22),
            (ParamId::SIREN_ECHO_SEND, 0.62),
            (ParamId::SIREN_REVERB_SEND, 0.55),
        ],
    },
    ModulePreset {
        name: "Jungle Call",
        values: &[
            (ParamId::SIREN_WAVEFORM, 4.0),
            (ParamId::SIREN_LFO_SHAPE, 5.0),
            (ParamId::SIREN_PITCH_HZ, 1_150.0),
            (ParamId::SIREN_RATE_HZ, 7.0),
            (ParamId::SIREN_DEPTH, 1.0),
            (ParamId::SIREN_DRY, 0.90),
            (ParamId::SIREN_ECHO_SEND, 0.12),
            (ParamId::SIREN_REVERB_SEND, 0.06),
        ],
    },
    ModulePreset {
        name: "Voltage",
        values: &[
            (ParamId::SIREN_WAVEFORM, 4.0),
            (ParamId::SIREN_LFO_SHAPE, 2.0),
            (ParamId::SIREN_PITCH_HZ, 815.0),
            (ParamId::SIREN_RATE_HZ, 4.2),
            (ParamId::SIREN_DEPTH, 0.89),
            (ParamId::SIREN_DRY, 0.80),
            (ParamId::SIREN_ECHO_SEND, 0.14),
            (ParamId::SIREN_REVERB_SEND, 0.04),
        ],
    },
    ModulePreset {
        name: "War Cry",
        values: &[
            (ParamId::SIREN_WAVEFORM, 4.0),
            (ParamId::SIREN_LFO_SHAPE, 0.0),
            (ParamId::SIREN_PITCH_HZ, 445.0),
            (ParamId::SIREN_RATE_HZ, 0.42),
            (ParamId::SIREN_DEPTH, 0.91),
            (ParamId::SIREN_DRY, 0.80),
            (ParamId::SIREN_ECHO_SEND, 0.18),
            (ParamId::SIREN_REVERB_SEND, 0.16),
        ],
    },
];

// Divisions: 0 = 1/4 (1 beat), 1 = 1/8D (3/4 beat), 2 = 1/8 (1/2 beat). Modes: 0 TAPE, 1 CLEAN.
const ECHO_PRESETS: [ModulePreset; 8] = [
    ModulePreset {
        name: "Default",
        values: &[
            (ParamId::ECHO_SYNC, 0.0),
            (ParamId::ECHO_DIVISION, 1.0),
            (ParamId::ECHO_TIME_MS, 321.0),
            (ParamId::ECHO_FEEDBACK, 0.55),
            (ParamId::ECHO_TONE, 0.55),
            (ParamId::ECHO_MODULATION, 0.18),
            (ParamId::ECHO_RETURN, 0.70),
            (ParamId::ECHO_TIME_MODE, 0.0),
        ],
    },
    ModulePreset {
        name: "Classic Dub",
        values: &[
            (ParamId::ECHO_SYNC, 1.0),
            (ParamId::ECHO_DIVISION, 1.0),
            (ParamId::ECHO_TIME_MS, 360.0),
            (ParamId::ECHO_FEEDBACK, 0.66),
            (ParamId::ECHO_TONE, 0.40),
            (ParamId::ECHO_MODULATION, 0.32),
            (ParamId::ECHO_RETURN, 0.70),
            (ParamId::ECHO_TIME_MODE, 0.0),
        ],
    },
    ModulePreset {
        name: "Club 3/4",
        values: &[
            (ParamId::ECHO_SYNC, 1.0),
            (ParamId::ECHO_DIVISION, 1.0),
            (ParamId::ECHO_TIME_MS, 360.0),
            (ParamId::ECHO_FEEDBACK, 0.48),
            (ParamId::ECHO_TONE, 0.75),
            (ParamId::ECHO_MODULATION, 0.0),
            (ParamId::ECHO_RETURN, 0.60),
            (ParamId::ECHO_TIME_MODE, 1.0),
        ],
    },
    ModulePreset {
        name: "Half-Beat Echo Out",
        values: &[
            (ParamId::ECHO_SYNC, 1.0),
            (ParamId::ECHO_DIVISION, 2.0),
            (ParamId::ECHO_TIME_MS, 240.0),
            (ParamId::ECHO_FEEDBACK, 0.80),
            (ParamId::ECHO_TONE, 0.60),
            (ParamId::ECHO_MODULATION, 0.05),
            (ParamId::ECHO_RETURN, 0.80),
            (ParamId::ECHO_TIME_MODE, 1.0),
        ],
    },
    ModulePreset {
        name: "Tight Roll",
        values: &[
            (ParamId::ECHO_SYNC, 0.0),
            (ParamId::ECHO_DIVISION, 2.0),
            (ParamId::ECHO_TIME_MS, 60.0),
            (ParamId::ECHO_FEEDBACK, 0.85),
            (ParamId::ECHO_TONE, 0.70),
            (ParamId::ECHO_MODULATION, 0.0),
            (ParamId::ECHO_RETURN, 0.65),
            (ParamId::ECHO_TIME_MODE, 1.0),
        ],
    },
    ModulePreset {
        name: "Space Slap",
        values: &[
            (ParamId::ECHO_SYNC, 0.0),
            (ParamId::ECHO_DIVISION, 0.0),
            (ParamId::ECHO_TIME_MS, 115.0),
            (ParamId::ECHO_FEEDBACK, 0.35),
            (ParamId::ECHO_TONE, 0.78),
            (ParamId::ECHO_MODULATION, 0.05),
            (ParamId::ECHO_RETURN, 0.45),
            (ParamId::ECHO_TIME_MODE, 0.0),
        ],
    },
    ModulePreset {
        name: "Long Dub Throw",
        values: &[
            (ParamId::ECHO_SYNC, 0.0),
            (ParamId::ECHO_DIVISION, 0.0),
            (ParamId::ECHO_TIME_MS, 650.0),
            (ParamId::ECHO_FEEDBACK, 0.70),
            (ParamId::ECHO_TONE, 0.55),
            (ParamId::ECHO_MODULATION, 0.40),
            (ParamId::ECHO_RETURN, 0.78),
            (ParamId::ECHO_TIME_MODE, 0.0),
        ],
    },
    ModulePreset {
        name: "Runaway Tape",
        values: &[
            (ParamId::ECHO_SYNC, 1.0),
            (ParamId::ECHO_DIVISION, 0.0),
            (ParamId::ECHO_TIME_MS, 480.0),
            (ParamId::ECHO_FEEDBACK, 1.0),
            (ParamId::ECHO_TONE, 0.28),
            (ParamId::ECHO_MODULATION, 0.65),
            (ParamId::ECHO_RETURN, 0.80),
            (ParamId::ECHO_TIME_MODE, 0.0),
        ],
    },
];

const REVERB_PRESETS: [ModulePreset; 7] = [
    ModulePreset {
        name: "Default",
        values: &[
            (ParamId::REVERB_TYPE, 0.0),
            (ParamId::REVERB_DECAY, 0.62),
            (ParamId::REVERB_TONE, 0.50),
            (ParamId::REVERB_DAMPING, 0.42),
            (ParamId::REVERB_RETURN, 0.55),
        ],
    },
    ModulePreset {
        name: "Tubby Spring",
        values: &[
            (ParamId::REVERB_TYPE, 0.0),
            (ParamId::REVERB_DECAY, 0.88),
            (ParamId::REVERB_TONE, 0.82),
            (ParamId::REVERB_DAMPING, 0.22),
            (ParamId::REVERB_RETURN, 0.85),
        ],
    },
    ModulePreset {
        name: "Dark Tank",
        values: &[
            (ParamId::REVERB_TYPE, 0.0),
            (ParamId::REVERB_DECAY, 0.78),
            (ParamId::REVERB_TONE, 0.28),
            (ParamId::REVERB_DAMPING, 0.65),
            (ParamId::REVERB_RETURN, 0.60),
        ],
    },
    ModulePreset {
        name: "Tight Splash",
        values: &[
            (ParamId::REVERB_TYPE, 0.0),
            (ParamId::REVERB_DECAY, 0.42),
            (ParamId::REVERB_TONE, 0.85),
            (ParamId::REVERB_DAMPING, 0.20),
            (ParamId::REVERB_RETURN, 0.50),
        ],
    },
    ModulePreset {
        name: "Yard Room",
        values: &[
            (ParamId::REVERB_TYPE, 1.0),
            (ParamId::REVERB_DECAY, 0.35),
            (ParamId::REVERB_TONE, 0.55),
            (ParamId::REVERB_DAMPING, 0.80),
            (ParamId::REVERB_RETURN, 0.35),
        ],
    },
    ModulePreset {
        name: "Dub Hall",
        values: &[
            (ParamId::REVERB_TYPE, 1.0),
            (ParamId::REVERB_DECAY, 0.78),
            (ParamId::REVERB_TONE, 0.45),
            (ParamId::REVERB_DAMPING, 0.45),
            (ParamId::REVERB_RETURN, 0.65),
        ],
    },
    ModulePreset {
        name: "Hall Washout",
        values: &[
            (ParamId::REVERB_TYPE, 1.0),
            (ParamId::REVERB_DECAY, 0.95),
            (ParamId::REVERB_TONE, 0.65),
            (ParamId::REVERB_DAMPING, 0.15),
            (ParamId::REVERB_RETURN, 0.88),
        ],
    },
];

const FILTER_PRESETS: [ModulePreset; 9] = [
    ModulePreset {
        name: "Default",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 0.0),
            (ParamId::FILTER_CUTOFF_HZ, 20_000.0),
            (ParamId::FILTER_RESONANCE, 0.7),
            (ParamId::DUB_FILTER_ROUTING, 0.0),
            (ParamId::FILTER_DRIVE, 0.0),
            (ParamId::FILTER_LFO_RATE_HZ, 0.5),
            (ParamId::FILTER_LFO_DEPTH, 0.0),
            (ParamId::FILTER_MIX, 1.0),
            (ParamId::FILTER_LFO_SYNC, 0.0),
            (ParamId::FILTER_LFO_WAVE, 0.0),
        ],
    },
    ModulePreset {
        name: "Sub Sweep",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 0.0),
            (ParamId::FILTER_CUTOFF_HZ, 320.0),
            (ParamId::FILTER_RESONANCE, 3.2),
            (ParamId::DUB_FILTER_ROUTING, 0.0),
            (ParamId::FILTER_DRIVE, 0.0),
            (ParamId::FILTER_LFO_RATE_HZ, 0.5),
            (ParamId::FILTER_LFO_DEPTH, 0.0),
            (ParamId::FILTER_MIX, 1.0),
            (ParamId::FILTER_LFO_SYNC, 0.0),
            (ParamId::FILTER_LFO_WAVE, 0.0),
        ],
    },
    ModulePreset {
        name: "Radio Skank",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 2.0),
            (ParamId::FILTER_CUTOFF_HZ, 1_250.0),
            (ParamId::FILTER_RESONANCE, 6.5),
            (ParamId::DUB_FILTER_ROUTING, 0.0),
            (ParamId::FILTER_DRIVE, 0.0),
            (ParamId::FILTER_LFO_RATE_HZ, 0.5),
            (ParamId::FILTER_LFO_DEPTH, 0.0),
            (ParamId::FILTER_MIX, 1.0),
            (ParamId::FILTER_LFO_SYNC, 0.0),
            (ParamId::FILTER_LFO_WAVE, 0.0),
        ],
    },
    ModulePreset {
        name: "High-Pass Build",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 1.0),
            (ParamId::FILTER_CUTOFF_HZ, 650.0),
            (ParamId::FILTER_RESONANCE, 2.2),
            (ParamId::DUB_FILTER_ROUTING, 0.0),
            (ParamId::FILTER_DRIVE, 0.0),
            (ParamId::FILTER_LFO_RATE_HZ, 0.5),
            (ParamId::FILTER_LFO_DEPTH, 0.0),
            (ParamId::FILTER_MIX, 1.0),
            (ParamId::FILTER_LFO_SYNC, 0.0),
            (ParamId::FILTER_LFO_WAVE, 0.0),
        ],
    },
    ModulePreset {
        name: "LFO Build",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 1.0),
            (ParamId::FILTER_CUTOFF_HZ, 500.0),
            (ParamId::FILTER_RESONANCE, 3.0),
            (ParamId::DUB_FILTER_ROUTING, 0.0),
            (ParamId::FILTER_DRIVE, 0.0),
            (ParamId::FILTER_LFO_RATE_HZ, 0.05),
            (ParamId::FILTER_LFO_DEPTH, 0.70),
            (ParamId::FILTER_MIX, 1.0),
            (ParamId::FILTER_LFO_SYNC, 1.0),
            (ParamId::FILTER_LFO_WAVE, 2.0),
        ],
    },
    ModulePreset {
        name: "Club Wobble",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 0.0),
            (ParamId::FILTER_CUTOFF_HZ, 600.0),
            (ParamId::FILTER_RESONANCE, 5.0),
            (ParamId::DUB_FILTER_ROUTING, 0.0),
            (ParamId::FILTER_DRIVE, 0.25),
            (ParamId::FILTER_LFO_RATE_HZ, 0.775),
            (ParamId::FILTER_LFO_DEPTH, 0.60),
            (ParamId::FILTER_MIX, 1.0),
            (ParamId::FILTER_LFO_SYNC, 1.0),
            (ParamId::FILTER_LFO_WAVE, 0.0),
        ],
    },
    ModulePreset {
        name: "Driven Crunch",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 0.0),
            (ParamId::FILTER_CUTOFF_HZ, 2_400.0),
            (ParamId::FILTER_RESONANCE, 2.0),
            (ParamId::DUB_FILTER_ROUTING, 0.0),
            (ParamId::FILTER_DRIVE, 0.70),
            (ParamId::FILTER_LFO_RATE_HZ, 0.5),
            (ParamId::FILTER_LFO_DEPTH, 0.0),
            (ParamId::FILTER_MIX, 1.0),
            (ParamId::FILTER_LFO_SYNC, 0.0),
            (ParamId::FILTER_LFO_WAVE, 0.0),
        ],
    },
    ModulePreset {
        name: "Master Tail LP",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 0.0),
            (ParamId::FILTER_CUTOFF_HZ, 600.0),
            (ParamId::FILTER_RESONANCE, 2.4),
            (ParamId::DUB_FILTER_ROUTING, 1.0),
            (ParamId::FILTER_DRIVE, 0.0),
            (ParamId::FILTER_LFO_RATE_HZ, 0.5),
            (ParamId::FILTER_LFO_DEPTH, 0.0),
            (ParamId::FILTER_MIX, 1.0),
            (ParamId::FILTER_LFO_SYNC, 0.0),
            (ParamId::FILTER_LFO_WAVE, 0.0),
        ],
    },
    ModulePreset {
        name: "Master Wash HP",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 1.0),
            (ParamId::FILTER_CUTOFF_HZ, 480.0),
            (ParamId::FILTER_RESONANCE, 1.8),
            (ParamId::DUB_FILTER_ROUTING, 1.0),
            (ParamId::FILTER_DRIVE, 0.0),
            (ParamId::FILTER_LFO_RATE_HZ, 0.5),
            (ParamId::FILTER_LFO_DEPTH, 0.0),
            (ParamId::FILTER_MIX, 1.0),
            (ParamId::FILTER_LFO_SYNC, 0.0),
            (ParamId::FILTER_LFO_WAVE, 0.0),
        ],
    },
];

/// A full sound: the Default voicing with `values` on top. Only FX-scoped parameters belong here,
/// because `SoundPreset::apply` ignores every other one. `pads` sets the echo and reverb send of
/// every sampler pad.
fn scene(name: &str, values: &[(ParamId, f32)], pads: Option<(f32, f32)>) -> SoundPreset {
    let store = ParamStore::new();
    for &(id, value) in values {
        store.set(id, value);
    }
    if let Some((echo, reverb)) = pads {
        for index in 0..crate::audio::sampler::PAD_COUNT {
            store.set(ParamId::SAMPLE_ECHO_SEND[index], echo);
            store.set(ParamId::SAMPLE_REVERB_SEND[index], reverb);
        }
    }
    SoundPreset::from_store(&store, name)
}

/// `Default` (the reset target) followed by one full sound per working-DJ scene.
pub fn factory_presets() -> Vec<SoundPreset> {
    vec![
        scene("Default", &[], None),
        scene(
            "Open Format",
            &[
                (ParamId::BUS_GLUE_ENABLED, 1.0),
                (ParamId::BUS_GLUE_THRESHOLD_DB, -16.0),
                (ParamId::BUS_GLUE_MIX, 0.30),
                (ParamId::ECHO_SYNC, 1.0),
                (ParamId::ECHO_DIVISION, 1.0),
                (ParamId::ECHO_TIME_MS, 360.0),
                (ParamId::ECHO_FEEDBACK, 0.45),
                (ParamId::ECHO_TONE, 0.65),
                (ParamId::ECHO_MODULATION, 0.08),
                (ParamId::ECHO_RETURN, 0.60),
                (ParamId::ECHO_TIME_MODE, 1.0),
                (ParamId::REVERB_TYPE, 1.0),
                (ParamId::REVERB_DECAY, 0.45),
                (ParamId::REVERB_TONE, 0.60),
                (ParamId::REVERB_DAMPING, 0.55),
                (ParamId::REVERB_RETURN, 0.45),
                (ParamId::FILTER_ENABLED, 1.0),
                (ParamId::FILTER_CUTOFF_HZ, 20_000.0),
                (ParamId::FILTER_RESONANCE, 0.8),
                (ParamId::FILTER_DRIVE, 0.0),
                (ParamId::SIREN_WAVEFORM, 2.0),
                (ParamId::SIREN_LFO_SHAPE, 3.0),
                (ParamId::SIREN_PITCH_HZ, 500.0),
                (ParamId::SIREN_RATE_HZ, 0.12),
                (ParamId::SIREN_DEPTH, 1.0),
                (ParamId::SIREN_DRY, 0.75),
                (ParamId::SIREN_ECHO_SEND, 0.40),
                (ParamId::SIREN_REVERB_SEND, 0.30),
                (ParamId::MIC_HPF_HZ, 100.0),
                (ParamId::MIC_EQ_LOW_DB, 1.5),
                (ParamId::MIC_EQ_HIGH_DB, 2.5),
                (ParamId::MIC_ECHO_SEND, 0.0),
                (ParamId::MIC_REVERB_SEND, 0.08),
                (ParamId::MIC_PITCH_ST, 0.0),
            ],
            None,
        ),
        scene(
            "House / Techno",
            &[
                (ParamId::BUS_GLUE_ENABLED, 1.0),
                (ParamId::BUS_GLUE_THRESHOLD_DB, -14.0),
                (ParamId::BUS_GLUE_MIX, 0.35),
                (ParamId::ECHO_SYNC, 1.0),
                (ParamId::ECHO_DIVISION, 1.0),
                (ParamId::ECHO_TIME_MS, 360.0),
                (ParamId::ECHO_FEEDBACK, 0.54),
                (ParamId::ECHO_TONE, 0.55),
                (ParamId::ECHO_MODULATION, 0.10),
                (ParamId::ECHO_RETURN, 0.55),
                (ParamId::ECHO_TIME_MODE, 1.0),
                (ParamId::ECHO_TO_REVERB_SEND, 0.20),
                (ParamId::REVERB_TYPE, 1.0),
                (ParamId::REVERB_DECAY, 0.72),
                (ParamId::REVERB_TONE, 0.50),
                (ParamId::REVERB_DAMPING, 0.50),
                (ParamId::REVERB_RETURN, 0.50),
                (ParamId::REVERB_PRE_DELAY_MS, 30.0),
                (ParamId::FILTER_ENABLED, 1.0),
                (ParamId::FILTER_CUTOFF_HZ, 20_000.0),
                (ParamId::FILTER_RESONANCE, 2.5),
                (ParamId::FILTER_DRIVE, 0.0),
                (ParamId::SIREN_WAVEFORM, 0.0),
                (ParamId::SIREN_LFO_SHAPE, 3.0),
                (ParamId::SIREN_PITCH_HZ, 400.0),
                (ParamId::SIREN_RATE_HZ, 0.08),
                (ParamId::SIREN_DEPTH, 1.0),
                (ParamId::SIREN_DRY, 0.65),
                (ParamId::SIREN_ECHO_SEND, 0.45),
                (ParamId::SIREN_REVERB_SEND, 0.40),
            ],
            None,
        ),
        scene(
            "Hip-Hop / Scratch",
            &[
                (ParamId::ECHO_SYNC, 1.0),
                (ParamId::ECHO_DIVISION, 0.0),
                (ParamId::ECHO_TIME_MS, 480.0),
                (ParamId::ECHO_FEEDBACK, 0.46),
                (ParamId::ECHO_TONE, 0.72),
                (ParamId::ECHO_MODULATION, 0.0),
                (ParamId::ECHO_RETURN, 0.65),
                (ParamId::ECHO_TIME_MODE, 1.0),
                (ParamId::REVERB_TYPE, 0.0),
                (ParamId::REVERB_DECAY, 0.35),
                (ParamId::REVERB_TONE, 0.65),
                (ParamId::REVERB_DAMPING, 0.45),
                (ParamId::REVERB_RETURN, 0.35),
                (ParamId::FILTER_ENABLED, 1.0),
                (ParamId::FILTER_CUTOFF_HZ, 20_000.0),
                (ParamId::FILTER_RESONANCE, 1.5),
                (ParamId::FILTER_DRIVE, 0.0),
                (ParamId::SIREN_WAVEFORM, 1.0),
                (ParamId::SIREN_LFO_SHAPE, 2.0),
                (ParamId::SIREN_PITCH_HZ, 900.0),
                (ParamId::SIREN_RATE_HZ, 3.0),
                (ParamId::SIREN_DEPTH, 1.0),
                (ParamId::SIREN_DRY, 0.85),
                (ParamId::SIREN_ECHO_SEND, 0.35),
                (ParamId::SIREN_REVERB_SEND, 0.10),
                (ParamId::MIC_HPF_HZ, 120.0),
                (ParamId::MIC_EQ_LOW_DB, -1.0),
                (ParamId::MIC_EQ_HIGH_DB, 2.0),
                (ParamId::MIC_ECHO_SEND, 0.12),
                (ParamId::MIC_REVERB_SEND, 0.0),
                (ParamId::MIC_PITCH_ST, 0.0),
            ],
            None,
        ),
        scene(
            "Latin / Sonidero",
            &[
                (ParamId::ECHO_SYNC, 0.0),
                (ParamId::ECHO_DIVISION, 1.0),
                (ParamId::ECHO_TIME_MS, 380.0),
                (ParamId::ECHO_FEEDBACK, 0.64),
                (ParamId::ECHO_TONE, 0.50),
                (ParamId::ECHO_MODULATION, 0.20),
                (ParamId::ECHO_RETURN, 0.78),
                (ParamId::ECHO_TIME_MODE, 0.0),
                (ParamId::ECHO_TO_REVERB_SEND, 0.30),
                (ParamId::REVERB_TYPE, 1.0),
                (ParamId::REVERB_DECAY, 0.84),
                (ParamId::REVERB_TONE, 0.60),
                (ParamId::REVERB_DAMPING, 0.32),
                (ParamId::REVERB_RETURN, 0.68),
                (ParamId::REVERB_PRE_DELAY_MS, 25.0),
                (ParamId::FILTER_ENABLED, 1.0),
                (ParamId::FILTER_CUTOFF_HZ, 20_000.0),
                (ParamId::FILTER_RESONANCE, 0.8),
                (ParamId::FILTER_DRIVE, 0.0),
                (ParamId::SIREN_WAVEFORM, 1.0),
                (ParamId::SIREN_LFO_SHAPE, 2.0),
                (ParamId::SIREN_PITCH_HZ, 700.0),
                (ParamId::SIREN_RATE_HZ, 6.5),
                (ParamId::SIREN_DEPTH, 0.85),
                (ParamId::SIREN_DRY, 0.85),
                (ParamId::SIREN_ECHO_SEND, 0.55),
                (ParamId::SIREN_REVERB_SEND, 0.30),
                (ParamId::MIC_HPF_HZ, 110.0),
                (ParamId::MIC_EQ_LOW_DB, 1.5),
                (ParamId::MIC_EQ_HIGH_DB, 0.5),
                (ParamId::MIC_ECHO_SEND, 0.35),
                (ParamId::MIC_REVERB_SEND, 0.30),
                (ParamId::MIC_PITCH_ST, -3.0),
            ],
            Some((0.35, 0.20)),
        ),
        scene(
            "Bass / EDM",
            &[
                (ParamId::BUS_GLUE_ENABLED, 1.0),
                (ParamId::BUS_GLUE_THRESHOLD_DB, -18.0),
                (ParamId::BUS_GLUE_MIX, 0.40),
                (ParamId::ECHO_SYNC, 1.0),
                (ParamId::ECHO_DIVISION, 2.0),
                (ParamId::ECHO_TIME_MS, 240.0),
                (ParamId::ECHO_FEEDBACK, 0.62),
                (ParamId::ECHO_TONE, 0.72),
                (ParamId::ECHO_MODULATION, 0.0),
                (ParamId::ECHO_RETURN, 0.55),
                (ParamId::ECHO_TIME_MODE, 1.0),
                (ParamId::REVERB_TYPE, 1.0),
                (ParamId::REVERB_DECAY, 0.55),
                (ParamId::REVERB_TONE, 0.70),
                (ParamId::REVERB_DAMPING, 0.40),
                (ParamId::REVERB_RETURN, 0.45),
                (ParamId::FX_RETURN_HPF_HZ, 150.0),
                (ParamId::FILTER_ENABLED, 1.0),
                (ParamId::FILTER_CUTOFF_HZ, 20_000.0),
                (ParamId::FILTER_RESONANCE, 3.0),
                (ParamId::FILTER_DRIVE, 0.25),
                (ParamId::SIREN_WAVEFORM, 0.0),
                (ParamId::SIREN_LFO_SHAPE, 2.0),
                (ParamId::SIREN_PITCH_HZ, 110.0),
                (ParamId::SIREN_RATE_HZ, 0.35),
                (ParamId::SIREN_DEPTH, 0.90),
                (ParamId::SIREN_DRY, 1.0),
                (ParamId::SIREN_ECHO_SEND, 0.10),
                (ParamId::SIREN_REVERB_SEND, 0.10),
            ],
            None,
        ),
        scene(
            "Reggae / Dub",
            &[
                (ParamId::BUS_GLUE_ENABLED, 1.0),
                (ParamId::BUS_GLUE_THRESHOLD_DB, -16.0),
                (ParamId::BUS_GLUE_MIX, 0.35),
                (ParamId::ECHO_SYNC, 1.0),
                (ParamId::ECHO_DIVISION, 1.0),
                (ParamId::ECHO_TIME_MS, 360.0),
                (ParamId::ECHO_FEEDBACK, 0.68),
                (ParamId::ECHO_TONE, 0.42),
                (ParamId::ECHO_MODULATION, 0.30),
                (ParamId::ECHO_RETURN, 0.78),
                (ParamId::ECHO_TIME_MODE, 0.0),
                (ParamId::ECHO_SATURATION, 0.45),
                (ParamId::ECHO_TO_REVERB_SEND, 0.15),
                (ParamId::REVERB_TYPE, 0.0),
                (ParamId::REVERB_DECAY, 0.80),
                (ParamId::REVERB_TONE, 0.55),
                (ParamId::REVERB_DAMPING, 0.50),
                (ParamId::REVERB_RETURN, 0.62),
                (ParamId::FILTER_ENABLED, 1.0),
                (ParamId::FILTER_CUTOFF_HZ, 20_000.0),
                (ParamId::FILTER_RESONANCE, 1.0),
                (ParamId::FILTER_DRIVE, 0.0),
                (ParamId::SIREN_WAVEFORM, 0.0),
                (ParamId::SIREN_LFO_SHAPE, 3.0),
                (ParamId::SIREN_PITCH_HZ, 300.0),
                (ParamId::SIREN_RATE_HZ, 1.6),
                (ParamId::SIREN_DEPTH, 0.90),
                (ParamId::SIREN_DRY, 0.82),
                (ParamId::SIREN_ECHO_SEND, 0.60),
                (ParamId::SIREN_REVERB_SEND, 0.18),
                (ParamId::MIC_HPF_HZ, 140.0),
                (ParamId::MIC_EQ_LOW_DB, -2.0),
                (ParamId::MIC_EQ_HIGH_DB, 1.0),
                (ParamId::MIC_ECHO_SEND, 0.35),
                (ParamId::MIC_REVERB_SEND, 0.12),
                (ParamId::MIC_PITCH_ST, 0.0),
            ],
            Some((0.30, 0.12)),
        ),
    ]
}

pub fn config_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("SLKTR");
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("slktr");
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        #[cfg(target_os = "macos")]
        {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("SLKTR");
        }
        #[cfg(not(target_os = "macos"))]
        {
            return PathBuf::from(home).join(".config").join("slktr");
        }
    }
    std::env::temp_dir().join("slktr")
}

pub fn preset_path() -> PathBuf {
    config_dir().join("preset.json")
}

pub fn mapping_path() -> PathBuf {
    config_dir().join("mapping.json")
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    save_settings_file(&settings_path(), settings)
}

pub fn load_settings() -> Result<Option<AppSettings>, String> {
    load_settings_file(&settings_path())
}

fn save_settings_file(path: &Path, settings: &AppSettings) -> Result<(), String> {
    save_json(path, settings)
}

fn load_settings_file(path: &Path) -> Result<Option<AppSettings>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let mut settings: AppSettings = load_json(path)?;
    let migrated = settings.migrate()?;
    settings.deck_mixer = settings.deck_mixer.sanitized();
    settings.layout_config = settings.layout_config.sanitized();
    settings.sync_legacy_routing_fields();
    settings.validate()?;
    if migrated {
        // Best effort: a read-only config still gets the in-memory migration for this run.
        let _ = save_settings_file(path, &settings);
    }
    Ok(Some(settings))
}

pub fn save_default_preset(preset: &SoundPreset) -> Result<(), String> {
    save_json(&preset_path(), preset)
}

pub fn load_default_preset() -> Result<Option<SoundPreset>, String> {
    if !preset_path().exists() {
        return Ok(None);
    }
    load_json(&preset_path()).map(Some)
}

pub fn export_preset(path: &Path, preset: &SoundPreset) -> Result<(), String> {
    save_json(path, preset)
}

pub fn import_preset(path: &Path) -> Result<SoundPreset, String> {
    load_json(path)
}

pub fn save_default_mapping(table: &MappingTable) -> Result<(), String> {
    save_json(&mapping_path(), &table.to_profile("SLKTR"))
}

pub fn load_default_mapping() -> Result<Option<MappingTable>, String> {
    if !mapping_path().exists() {
        return Ok(None);
    }
    let profile: MappingProfile = load_json(&mapping_path())?;
    MappingTable::from_profile(&profile).map(Some)
}

pub fn export_mapping(path: &Path, table: &MappingTable) -> Result<(), String> {
    save_json(path, &table.to_profile("SLKTR"))
}

pub fn import_mapping(path: &Path) -> Result<MappingTable, String> {
    let profile: MappingProfile = load_json(path)?;
    MappingTable::from_profile(&profile)
}

/// Folder of the MIDI presets that users save, one `<name>.json` file each.
pub fn midi_presets_dir() -> PathBuf {
    config_dir().join("midi")
}

pub fn list_user_midi_presets() -> Result<Vec<String>, String> {
    list_midi_presets_in(&midi_presets_dir())
}

pub fn load_user_midi_preset(name: &str) -> Result<MappingProfile, String> {
    load_midi_preset_from(&midi_presets_dir(), name)
}

/// Saves `profile` under `name`. Without `overwrite`, an existing preset is an error.
pub fn save_user_midi_preset(
    name: &str,
    profile: &MappingProfile,
    overwrite: bool,
) -> Result<(), String> {
    save_midi_preset_in(&midi_presets_dir(), name, profile, overwrite)
}

/// Lists only names that [`load_midi_preset_from`] accepts. A missing folder is an empty list.
fn list_midi_presets_in(dir: &Path) -> Result<Vec<String>, String> {
    let fail = |error| format!("could not read {}: {error}", dir.display());
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(fail(error)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let path = entry.map_err(fail)?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
            && path.is_file()
            && let Some(name) = path.file_stem().and_then(|stem| stem.to_str())
            && validate_preset_name(name).is_ok()
        {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

fn load_midi_preset_from(dir: &Path, name: &str) -> Result<MappingProfile, String> {
    validate_preset_name(name)?;
    let path = dir.join(format!("{name}.json"));
    if !path.exists() {
        return Err(format!("MIDI preset {name:?} not found"));
    }
    let profile: MappingProfile = load_json(&path)?;
    MappingTable::from_profile(&profile)?;
    Ok(profile)
}

fn save_midi_preset_in(
    dir: &Path,
    name: &str,
    profile: &MappingProfile,
    overwrite: bool,
) -> Result<(), String> {
    validate_preset_name(name)?;
    // Never write a file that cannot be loaded again.
    MappingTable::from_profile(profile)?;
    let path = dir.join(format!("{name}.json"));
    if !overwrite && path.exists() {
        return Err(format!("MIDI preset {name:?} already exists"));
    }
    let profile = MappingProfile {
        name: name.to_owned(),
        ..profile.clone()
    };
    save_json(&path, &profile)
}

pub fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    use std::io::{BufWriter, Write};

    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp_path = PathBuf::from(tmp);
    let file = std::fs::File::create(&tmp_path)
        .map_err(|error| format!("could not create {}: {error}", tmp_path.display()))?;
    let write = || -> std::io::Result<()> {
        let mut out = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut out, value).map_err(std::io::Error::other)?;
        out.flush()?;
        Ok(())
    };
    if let Err(error) = write() {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("could not write {}: {error}", tmp_path.display()));
    }
    std::fs::rename(&tmp_path, path).map_err(|error| {
        let _ = std::fs::remove_file(&tmp_path);
        format!("could not replace {}: {error}", path.display())
    })
}

fn load_json<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let json = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    serde_json::from_str(&json)
        .map_err(|error| format!("invalid JSON in {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_round_trip_every_choice() {
        {
            // Midi learn options round trip and default in older files.
            let old: MidiSettings =
                serde_json::from_value(json!({ "soft_takeover": true })).unwrap();
            assert!(old.learn_fourteen_bit);
            assert_eq!(old.learn_relative, None);

            let changed = MidiSettings {
                learn_fourteen_bit: false,
                learn_relative: Some(RelativeEncoding::BinaryOffset),
                ..MidiSettings::default()
            };
            let text = serde_json::to_string(&changed).unwrap();
            assert_eq!(
                serde_json::from_str::<MidiSettings>(&text).unwrap(),
                changed
            );
        }
        {
            // Performance settings round trip inside app settings.
            for cap in WaveformFpsCap::ALL {
                let chosen = AppSettings {
                    performance: PerformanceSettings {
                        waveform_fps_cap: cap,
                        reduce_when_minimized: false,
                        pause_hidden_previews: false,
                    },
                    ..AppSettings::default()
                };
                let text = serde_json::to_string(&chosen).unwrap();
                let loaded: AppSettings = serde_json::from_str(&text).unwrap();
                assert_eq!(loaded.performance, chosen.performance);
            }
        }
        {
            // Settings json round trips every choice under stable names.
            let round_trip = |settings: AppSettings| {
                let json = serde_json::to_string_pretty(&settings).unwrap();
                let parsed: AppSettings = serde_json::from_str(&json).unwrap();
                assert_eq!(parsed, settings);
                parsed.validate().unwrap();
            };
            let defaults = AppSettings::default;

            for (theme, name) in Theme::ALL
                .into_iter()
                .zip(["matte", "reggae", "preamp", "roots"])
            {
                assert_eq!(serde_json::to_value(theme).unwrap(), json!(name));
                assert_eq!(theme.key(), name);
                round_trip(AppSettings {
                    theme,
                    ..defaults()
                });
            }
            for (layout, name) in LayoutMode::ALL
                .into_iter()
                .zip(["single_deck", "dual_deck"])
            {
                assert_eq!(serde_json::to_value(layout).unwrap(), json!(name));
                assert_eq!(layout.key(), name);
                round_trip(AppSettings {
                    layout,
                    ..defaults()
                });
            }
            for (key_notation, name) in [
                (KeyNotation::Standard, "standard"),
                (KeyNotation::Camelot, "camelot"),
                (KeyNotation::OpenKey, "open_key"),
            ] {
                assert_eq!(serde_json::to_value(key_notation).unwrap(), json!(name));
                round_trip(AppSettings {
                    key_notation,
                    ..defaults()
                });
            }
            // Older builds wrote the headphone output in PascalCase.
            for (phones_output, value, old_value) in [
                (PhonesOutput::Off, json!("off"), json!("Off")),
                (
                    PhonesOutput::MainCh34,
                    json!("main_ch34"),
                    json!("MainCh34"),
                ),
                (
                    PhonesOutput::Device("USB Headset".into()),
                    json!({ "device": "USB Headset" }),
                    json!({ "Device": "USB Headset" }),
                ),
            ] {
                assert_eq!(serde_json::to_value(&phones_output).unwrap(), value);
                assert_eq!(
                    serde_json::from_value::<PhonesOutput>(old_value).unwrap(),
                    phones_output
                );
                round_trip(AppSettings {
                    phones_output,
                    ..defaults()
                });
            }
            round_trip(AppSettings {
                output_device: Some("Speakers (Realtek)".into()),
                deck_a_input_device: Some("Line In 1/2".into()),
                deck_b_input_device: Some("Line In 3/4".into()),
                ..defaults()
            });

            // Explicit nulls and a missing headphone selector load as the defaults.
            let parsed: AppSettings = serde_json::from_value(json!({
                "schema_version": SETTINGS_SCHEMA_VERSION,
                "theme": "matte",
                "layout": "dual_deck",
                "output_device": null,
                "deck_a_input_device": null,
                "deck_b_input_device": null
            }))
            .unwrap();
            assert_eq!(parsed, defaults());
        }
        {
            // Skin ids normalize and persist beside the theme.
            for (raw, expected) in [
                ("rasta", "reggae"),
                ("vintage_rasta", "roots"),
                ("  Preamp ", "preamp"),
                ("my_custom-skin", "my_custom-skin"),
                ("../evil", "matte"),
                ("a\\b", "matte"),
                ("", "matte"),
            ] {
                assert_eq!(normalize_skin_id(raw), expected, "{raw:?}");
            }

            let legacy: AppSettings = serde_json::from_value(json!({
                "schema_version": SETTINGS_SCHEMA_VERSION,
                "theme": "vintage_rasta",
                "layout": "dual_deck"
            }))
            .unwrap();
            assert_eq!(legacy.skin_id, None);
            assert_eq!(legacy.effective_skin_id(), "roots");

            let chosen = AppSettings {
                theme: Theme::Preamp,
                skin_id: Some("my_custom-skin".into()),
                ..AppSettings::default()
            };
            let loaded: AppSettings =
                serde_json::from_str(&serde_json::to_string(&chosen).unwrap()).unwrap();
            assert_eq!(loaded, chosen);
            assert_eq!(loaded.effective_skin_id(), "my_custom-skin");
        }
    }

    fn apply_module_preset_to_store(
        store: &ParamStore,
        module: ModuleKind,
        index: usize,
    ) -> Option<&'static str> {
        let preset = module.presets().get(index)?;
        preset.apply(store);
        Some(preset.name)
    }

    #[test]
    fn sound_presets_stay_inside_fx_scope() {
        {
            // Fx scope is exactly the fx module allowlist.
            let mut expected = expected_fx_ids();
            expected.sort_by_key(|id| id.index());
            expected.dedup();
            let mut actual = ParamId::all()
                .filter(|&id| is_fx_scoped(id))
                .collect::<Vec<_>>();
            actual.sort_by_key(|id| id.index());
            assert_eq!(actual, expected);
            assert_eq!(actual.len(), 116);
            assert_eq!(non_fx_ids().len(), ParamId::COUNT - 116);

            // Deck/transport/isolator/master-state parameters must never be FX-scoped.
            for id in [
                ParamId::BAND_GAIN[0],
                ParamId::BAND_GAIN_B[0],
                ParamId::BAND_KILL[0],
                ParamId::BAND_KILL_B[0],
                ParamId::BAND_KILL_MOMENTARY[0],
                ParamId::BAND_KILL_MOMENTARY_B[0],
                ParamId::BAND_ECHO_SEND[0],
                ParamId::BAND_REVERB_SEND[0],
                ParamId::CROSSOVER_SUB_HZ,
                ParamId::CROSSOVER_BASS_HZ,
                ParamId::CROSSOVER_MID_HZ,
                ParamId::DECK_A_SOURCE,
                ParamId::DECK_B_SOURCE,
                ParamId::DECK_A_LOOP_AB,
                ParamId::INPUT_ENABLED,
                ParamId::INPUT_GAIN,
                ParamId::MIC_ENABLED,
                ParamId::DECK_A_GAIN,
                ParamId::DECK_B_GAIN,
                ParamId::DECK_A_FADER,
                ParamId::DECK_B_FADER,
                ParamId::ISOLATOR_MODE,
                ParamId::DECK_A_PITCH,
                ParamId::DECK_B_PITCH,
                ParamId::DECK_A_NUDGE,
                ParamId::DECK_B_NUDGE,
                ParamId::DECK_A_SYNC,
                ParamId::DECK_B_SYNC,
                ParamId::DECK_A_MASTER,
                ParamId::DECK_B_MASTER,
                ParamId::DECK_A_KEY_LOCK,
                ParamId::DECK_B_KEY_LOCK,
                ParamId::CROSSFADER,
                ParamId::CROSSFADER_CURVE,
                ParamId::MASTER_GAIN,
                ParamId::LIMITER_CEILING,
                ParamId::PHONES_LEVEL,
                ParamId::DECK_A_CUE,
                ParamId::DECK_B_CUE,
                ParamId::CUE_MIX,
                ParamId::CUE_SPLIT_MONO,
                ParamId::TEMPO_BPM,
                ParamId::SINGLE_DECK_MODE,
                ParamId::INPUT_ROUTING,
                ParamId::SAMPLER_THROUGH_KILLS,
                ParamId::SAMPLE_GAIN[0],
                ParamId::SAMPLE_PLAY_MODE[0],
                ParamId::SAMPLE_START[0],
            ] {
                assert!(!is_fx_scoped(id), "{} must not be FX-scoped", id.name());
            }
        }
        {
            // Sound presets only write fx scoped parameters.
            let presets = factory_presets();
            let entries: &[(&str, f64)] = &[
                ("echo_feedback", 0.77),
                ("echo_time", 420.0),
                ("reverb_decay", 0.41),
                ("filter_cutoff", 2_200.0),
                ("filter_enabled", 1.0),
                ("siren_rate", 7.5),
                ("color_filter_enabled", 1.0),
                ("color_filter_sweep", 0.6),
                ("bus_glue_enabled", 1.0),
                ("bus_glue_mix", 0.66),
                ("deck_a_echo_send", 0.83),
                ("deck_b_reverb_send", 0.44),
                ("pad_16_echo_send", 0.91),
                ("pad_9_reverb_send", 0.52),
                ("echo_enabled", 1.0),
                ("siren_enabled", 0.0),
                ("deck_a_fx_enabled", 0.0),
                ("deck_b_fx_enabled", 1.0),
                ("aux_punch_enabled", 0.0),
            ];
            let parameters = entries
                .iter()
                .map(|&(key, value)| (key.to_owned(), json!(value)))
                .collect::<serde_json::Map<_, _>>();
            let custom = SoundPreset::from_json(
                &json!({
                    "schema_version": 1,
                    "name": "Custom FX",
                    "parameters": parameters
                })
                .to_string(),
            )
            .unwrap();

            // Mixed keys: FX keys apply (clamped), non-FX keys are present but must be ignored.
            let mixed_entries: &[(&str, f64)] = &[
                // FX keys: applied (clamped).
                ("echo_feedback", 9.0),
                ("echo_tone", 0.22),
                ("reverb_decay", 0.41),
                ("reverb_type", 1.0),
                ("filter_cutoff", 2_200.0),
                ("filter_enabled", 1.0),
                ("siren_rate", 7.5),
                ("siren_lfo_shape", 4.0),
                ("color_filter_enabled", 1.0),
                ("color_filter_sweep", 0.6),
                ("bus_glue_enabled", 1.0),
                ("bus_glue_mix", 0.66),
                ("deck_a_echo_send", 0.83),
                ("deck_b_reverb_send", 0.44),
                ("pad_16_echo_send", 0.91),
                ("pad_9_reverb_send", 0.52),
                ("echo_enabled", 1.0),
                ("siren_enabled", 0.0),
                ("deck_a_fx_enabled", 0.0),
                ("deck_b_fx_enabled", 1.0),
                ("aux_punch_enabled", 0.0),
                // Non-FX keys: present in the JSON but must be ignored.
                ("sub_gain", 8.0),
                ("deck_b_sub_gain", -9.0),
                ("sub_echo_send", 0.99),
                ("sub_reverb_send", 0.98),
                ("deck_a_source", 1.0),
                ("deck_b_source", 1.0),
                ("master_gain", -20.0),
                ("limiter_ceiling", -9.0),
                ("phones_level", 0.11),
                ("tempo", 200.0),
                ("deck_gain", 9.0),
                ("deck_a_fader", -6.0),
                ("deck_b_fader", -12.0),
                ("isolator_mode", 2.0),
                ("deck_pitch", 5.0),
                ("deck_loop", 0.0),
                ("a_b_loop", 1.0),
                ("input_enabled", 1.0),
                ("crossfader", -0.7),
                ("crossfader_curve", 1.0),
                ("deck_a_cue", 1.0),
                ("cue_mix", 0.9),
                ("cue_split_mono", 1.0),
                ("deck_a_sync", 1.0),
                ("single_deck_mode", 1.0),
                ("input_routing", 2.0),
                ("sampler_through_kills", 1.0),
                ("pad_1_gain", 1.4),
                ("pad_1_start", 0.5),
                ("pad_1_play_mode", 1.0),
            ];
            let mixed_parameters = mixed_entries
                .iter()
                .map(|&(key, value)| (key.to_owned(), json!(value)))
                .collect::<serde_json::Map<_, _>>();
            let mixed = SoundPreset::from_json(
                &json!({
                    "schema_version": 1,
                    "name": "Mixed keys",
                    "parameters": mixed_parameters
                })
                .to_string(),
            )
            .unwrap();

            let mut all = presets.iter().collect::<Vec<_>>();
            all.push(&custom);
            all.push(&mixed);

            for preset in all {
                let store = ParamStore::new();
                let non_fx_before = dirty_all_non_fx(&store);
                preset.apply(&store).unwrap();
                assert_non_fx_bits_unchanged(&store, &non_fx_before, &preset.name);
                for id in ParamId::all().filter(|&id| is_fx_scoped(id)) {
                    let expected = preset
                        .parameters
                        .get(&id.key())
                        .map_or(id.spec().default, |&value| id.spec().clamp(value));
                    assert_eq!(
                        store.get(id),
                        expected,
                        "{} did not apply FX {}",
                        preset.name,
                        id.name()
                    );
                }
            }

            let store = ParamStore::new();
            let non_fx_before = dirty_all_non_fx(&store);
            mixed.apply(&store).unwrap();
            assert_non_fx_bits_unchanged(&store, &non_fx_before, "Mixed keys");
            assert_eq!(store.get(ParamId::ECHO_FEEDBACK), 1.05);
            assert_eq!(store.get(ParamId::ECHO_TONE), 0.22);
            assert_eq!(store.get(ParamId::REVERB_DECAY), 0.41);
            assert_eq!(store.get_choice(ParamId::REVERB_TYPE), 1);
            assert_eq!(store.get(ParamId::FILTER_CUTOFF_HZ), 2_200.0);
            assert!(store.get_bool(ParamId::FILTER_ENABLED));
            assert_eq!(store.get(ParamId::SIREN_RATE_HZ), 7.5);
            assert_eq!(store.get_choice(ParamId::SIREN_LFO_SHAPE), 4);
            assert!(store.get_bool(ParamId::COLOR_FILTER_ENABLED));
            assert_eq!(store.get(ParamId::COLOR_FILTER_SWEEP), 0.6);
            assert!(store.get_bool(ParamId::BUS_GLUE_ENABLED));
            assert_eq!(store.get(ParamId::BUS_GLUE_MIX), 0.66);
            assert_eq!(store.get(ParamId::DECK_A_ECHO_SEND), 0.83);
            assert_eq!(store.get(ParamId::DECK_B_REVERB_SEND), 0.44);
            assert_eq!(store.get(ParamId::SAMPLE_ECHO_SEND[15]), 0.91);
            assert_eq!(store.get(ParamId::SAMPLE_REVERB_SEND[8]), 0.52);
            assert!(store.get_bool(ParamId::ECHO_ENABLED));
            assert!(!store.get_bool(ParamId::SIREN_ENABLED));
            assert!(!store.get_bool(ParamId::DECK_A_FX_ENABLED));
            assert!(store.get_bool(ParamId::DECK_B_FX_ENABLED));
            assert!(!store.get_bool(ParamId::AUX_PUNCH_ENABLED));
            // Missing FX keys take defaults.
            assert_eq!(
                store.get(ParamId::ECHO_MODULATION),
                ParamId::ECHO_MODULATION.spec().default
            );
            assert_eq!(
                store.get(ParamId::SAMPLE_ECHO_SEND[0]),
                ParamId::SAMPLE_ECHO_SEND[0].spec().default
            );
        }
        {
            // Module presets cover modules stay in spec and isolate writes.
            const MODULES: [ModuleKind; ModuleKind::COUNT] = [
                ModuleKind::Siren,
                ModuleKind::Echo,
                ModuleKind::Reverb,
                ModuleKind::Filter,
                ModuleKind::Mic,
            ];
            const EXPECTED_COUNTS: [usize; ModuleKind::COUNT] = [18, 8, 7, 9, 7];
            for (module, expected_count) in MODULES.into_iter().zip(EXPECTED_COUNTS) {
                assert_eq!(
                    module.presets().len(),
                    expected_count,
                    "{} has the wrong number of presets",
                    module.key()
                );
                assert_eq!(
                    module.presets()[0].name,
                    "Default",
                    "{} should start with a Default patch for resetting the module",
                    module.key()
                );
                let mut expected = expected_module_params(module).to_vec();
                expected.sort_by_key(|id| id.index());
                let allowed = expected
                    .iter()
                    .copied()
                    .collect::<std::collections::HashSet<_>>();

                let mut names = std::collections::HashSet::new();
                let mut voicings = std::collections::HashSet::new();
                for preset in module.presets() {
                    let mut voicing = preset
                        .values
                        .iter()
                        .map(|&(id, value)| (id.index(), value.to_bits()))
                        .collect::<Vec<_>>();
                    voicing.sort_unstable();
                    assert!(
                        voicings.insert(voicing),
                        "{} preset {:?} repeats another preset",
                        module.key(),
                        preset.name
                    );
                    assert!(
                        names.insert(preset.name),
                        "{} has a duplicate preset name {:?}",
                        module.key(),
                        preset.name
                    );
                    let mut ids = preset.values.iter().map(|&(id, _)| id).collect::<Vec<_>>();
                    ids.sort_by_key(|id| id.index());
                    ids.dedup();
                    assert_eq!(
                        ids,
                        expected,
                        "{} preset {:?} does not cover the module",
                        module.key(),
                        preset.name
                    );

                    for &(id, value) in preset.values {
                        let spec = id.spec();
                        assert!(
                            value.is_finite(),
                            "{} is not finite in {:?}",
                            id.name(),
                            preset.name
                        );
                        assert!(
                            value >= spec.min && value <= spec.max,
                            "{} = {value} is outside {}..={}",
                            id.name(),
                            spec.min,
                            spec.max
                        );
                        assert_eq!(spec.clamp(value), value, "{} was clamped", id.name());
                    }

                    let store = ParamStore::new();
                    for id in ParamId::all() {
                        let spec = id.spec();
                        let value = spec.min + (spec.max - spec.min) * 0.37;
                        store.set(id, value);
                    }
                    let before = store.snapshot();
                    preset.apply(&store);

                    for (id, before_value) in before {
                        if allowed.contains(&id) {
                            continue;
                        }
                        assert!(
                            (store.get(id) - before_value).abs() < 1.0e-6,
                            "{} preset {:?} wrote {}",
                            module.key(),
                            preset.name,
                            id.name()
                        );
                    }
                    for &(id, value) in preset.values {
                        assert_eq!(
                            store.get(id),
                            id.spec().clamp(value),
                            "{} preset {:?} did not apply {}",
                            module.key(),
                            preset.name,
                            id.name()
                        );
                    }
                }
            }

            // Out-of-range values clamp to bounds; NaN falls back to the parameter default.
            const EXTREME_VALUES: &[(ParamId, f32)] = &[(ParamId::SIREN_RATE_HZ, 999.0)];
            const NAN_VALUES: &[(ParamId, f32)] = &[(ParamId::SIREN_RATE_HZ, f32::NAN)];
            let store = ParamStore::new();
            let extreme = ModulePreset {
                name: "Extreme",
                values: EXTREME_VALUES,
            };
            extreme.apply(&store);
            assert_eq!(
                store.get(ParamId::SIREN_RATE_HZ),
                ParamId::SIREN_RATE_HZ.spec().max
            );

            let nan_preset = ModulePreset {
                name: "Not finite",
                values: NAN_VALUES,
            };
            nan_preset.apply(&store);
            assert_eq!(
                store.get(ParamId::SIREN_RATE_HZ),
                ParamId::SIREN_RATE_HZ.spec().default
            );

            // The main-shell dropdown wrapper resolves the named preset and leaves other modules alone.
            let store = ParamStore::new();
            for id in ParamId::all() {
                let spec = id.spec();
                store.set(id, spec.min + (spec.max - spec.min) * 0.37);
            }
            let filter_before = store.get(ParamId::FILTER_CUTOFF_HZ);
            let echo_before = store.get(ParamId::ECHO_TIME_MS);
            let name = apply_module_preset_to_store(&store, ModuleKind::Echo, 0).unwrap();
            assert_eq!(name, ModuleKind::Echo.presets()[0].name);
            assert_eq!(
                store.get(ParamId::FILTER_CUTOFF_HZ),
                filter_before,
                "Echo preset wrote the Filter module"
            );
            assert_ne!(store.get(ParamId::ECHO_TIME_MS), echo_before);
            for &(id, value) in ModuleKind::Echo.presets()[0].values {
                assert_eq!(store.get(id), id.spec().clamp(value));
            }
        }
        {
            // Legacy eight pad preset only applies pad fx sends.
            // A pre-16-pad sound: only the first row's gain/send keys exist.
            let mut parameters = serde_json::Map::new();
            let mut legacy = Vec::new();
            for slot in 0..8 {
                let gain = 0.25 + slot as f32 * 0.08;
                let echo = 0.9 - slot as f32 * 0.07;
                let reverb = slot as f32 * 0.1;
                legacy.push((slot, gain, echo, reverb));
                parameters.insert(format!("pad_{}_gain", slot + 1), json!(gain));
                parameters.insert(format!("pad_{}_echo_send", slot + 1), json!(echo));
                parameters.insert(format!("pad_{}_reverb_send", slot + 1), json!(reverb));
            }
            let json = json!({
                "schema_version": 1,
                "name": "Eight pads",
                "parameters": serde_json::Value::Object(parameters),
            })
            .to_string();
            let preset = SoundPreset::from_json(&json).unwrap();
            let store = ParamStore::new();
            // Dirty every pad so the assertions prove gains/start/mode stay untouched while the
            // missing second-row FX sends fall back to defaults.
            for slot in 0..crate::audio::sampler::PAD_COUNT {
                store.set(ParamId::SAMPLE_GAIN[slot], 0.0);
                store.set(ParamId::SAMPLE_ECHO_SEND[slot], 1.0);
                store.set(ParamId::SAMPLE_REVERB_SEND[slot], 1.0);
                store.set(ParamId::SAMPLE_START[slot], 1.0);
                store.set(ParamId::SAMPLE_PLAY_MODE[slot], 1.0);
            }

            preset.apply(&store).unwrap();
            for (slot, _gain, echo, reverb) in legacy {
                assert_eq!(
                    store.get(ParamId::SAMPLE_ECHO_SEND[slot]),
                    echo,
                    "pad {slot}"
                );
                assert_eq!(
                    store.get(ParamId::SAMPLE_REVERB_SEND[slot]),
                    reverb,
                    "pad {slot}"
                );
            }
            for slot in 0..crate::audio::sampler::PAD_COUNT {
                assert_eq!(store.get(ParamId::SAMPLE_GAIN[slot]), 0.0);
                assert_eq!(store.get(ParamId::SAMPLE_START[slot]), 1.0);
                assert_eq!(store.get_choice(ParamId::SAMPLE_PLAY_MODE[slot]), 1);
            }
            for slot in 8..crate::audio::sampler::PAD_COUNT {
                assert_eq!(store.get(ParamId::SAMPLE_ECHO_SEND[slot]), 0.25);
                assert_eq!(store.get(ParamId::SAMPLE_REVERB_SEND[slot]), 0.0);
            }
        }
    }

    #[test]
    fn preset_json_and_factory_presets_load_safely() {
        {
            // Sound preset json round trips fx apply and apply full restores snapshot.
            let store = ParamStore::new();
            store.set(ParamId::BAND_GAIN[1], -3.0);
            store.set(ParamId::ECHO_FEEDBACK, 0.71);
            let preset = SoundPreset::from_store(&store, "Test");
            assert_eq!(preset.parameters.len(), ParamId::COUNT);
            let json = preset.to_json_pretty().unwrap();
            let parsed = SoundPreset::from_json(&json).unwrap();
            let target = ParamStore::new();
            target.set(ParamId::BAND_GAIN[1], 2.5);
            parsed.apply(&target).unwrap();
            // FX params apply; the BAND_GAIN key in the JSON is ignored.
            assert_eq!(target.get(ParamId::ECHO_FEEDBACK), 0.71);
            assert_eq!(target.get(ParamId::BAND_GAIN[1]), 2.5);
            // apply_full is the full-console debug path and restores snapshot keys including non-FX.
            parsed.apply_full(&target).unwrap();
            assert_eq!(target.get(ParamId::BAND_GAIN[1]), -3.0);
            assert_eq!(target.get(ParamId::ECHO_FEEDBACK), 0.71);

            // Phase 2 parameters serialize under their stable keys and round-trip through both paths.
            let store = ParamStore::new();
            store.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
            store.set(ParamId::COLOR_FILTER_SWEEP, -0.65);
            store.set(ParamId::COLOR_FILTER_RESONANCE, 5.5);
            store.set_bool(ParamId::BUS_GLUE_ENABLED, true);
            store.set(ParamId::BUS_GLUE_THRESHOLD_DB, -24.0);
            store.set(ParamId::BUS_GLUE_MIX, 0.75);
            store.set_bool(ParamId::DECK_A_FX_ENABLED, false);
            store.set_bool(ParamId::DECK_B_FX_ENABLED, false);
            store.set(ParamId::PHONES_LEVEL, 0.35);

            let preset = SoundPreset::from_store(&store, "Phase 2");
            assert_eq!(preset.parameters.len(), ParamId::COUNT);
            let json = preset.to_json_pretty().unwrap();
            let value: serde_json::Value = serde_json::from_str(&json).unwrap();
            let parameters = value["parameters"].as_object().unwrap();
            for key in [
                "color_filter_enabled",
                "color_filter_sweep",
                "color_filter_resonance",
                "bus_glue_enabled",
                "bus_glue_threshold",
                "bus_glue_mix",
                "deck_a_fx_enabled",
                "deck_b_fx_enabled",
                "phones_level",
                // Legacy insert slots still serialize for older builds and mapping profiles.
                "dub_drive_enabled",
                "tremolo_enabled",
            ] {
                assert!(parameters.contains_key(key), "preset JSON is missing {key}");
            }

            let parsed = SoundPreset::from_json(&json).unwrap();
            let target = ParamStore::new();
            parsed.apply(&target).unwrap();
            assert!(target.get_bool(ParamId::COLOR_FILTER_ENABLED));
            assert_eq!(target.get(ParamId::COLOR_FILTER_SWEEP), -0.65);
            assert_eq!(target.get(ParamId::COLOR_FILTER_RESONANCE), 5.5);
            assert!(target.get_bool(ParamId::BUS_GLUE_ENABLED));
            assert_eq!(target.get(ParamId::BUS_GLUE_THRESHOLD_DB), -24.0);
            assert_eq!(target.get(ParamId::BUS_GLUE_MIX), 0.75);
            assert!(!target.get_bool(ParamId::DECK_A_FX_ENABLED));
            assert!(!target.get_bool(ParamId::DECK_B_FX_ENABLED));
            // Phones level is not FX-scoped, so apply leaves it at its prior value.
            assert_eq!(target.get(ParamId::PHONES_LEVEL), 0.8);
            // apply_full is the debug dev_state path and restores the full snapshot.
            parsed.apply_full(&target).unwrap();
            assert_eq!(target.get(ParamId::PHONES_LEVEL), 0.35);

            // Full snapshot round-trip restores every parameter bit-for-bit.
            let source = ParamStore::new();
            for id in ParamId::all() {
                source.set(id, dirty_value(id));
            }
            let expected = source.snapshot();
            assert_eq!(expected.len(), ParamId::COUNT);

            let preset = SoundPreset::from_store(&source, "Full Snapshot");
            assert_eq!(preset.parameters.len(), ParamId::COUNT);
            let json = preset.to_json_pretty().unwrap();
            let parsed = SoundPreset::from_json(&json).unwrap();

            let target = ParamStore::new();
            for id in ParamId::all() {
                target.set(id, id.spec().default);
            }
            parsed.apply_full(&target).unwrap();
            for (id, value) in &expected {
                assert_eq!(
                    target.get(*id).to_bits(),
                    value.to_bits(),
                    "apply_full did not restore {}",
                    id.name()
                );
            }

            // apply_full ignores unknown keys just like the legacy apply did.
            let parsed_with_unknown = SoundPreset::from_json(
                &json!({
                    "schema_version": 1,
                    "name": "Full plus unknown",
                    "parameters": {
                        "future_parameter": 7.0,
                        "echo_feedback": 0.33,
                        "master_gain": -4.5
                    }
                })
                .to_string(),
            )
            .unwrap();
            let full_store = ParamStore::new();
            full_store.set(ParamId::ECHO_TONE, 0.12);
            full_store.set(ParamId::BAND_GAIN[0], 3.0);
            parsed_with_unknown.apply_full(&full_store).unwrap();
            assert_eq!(full_store.get(ParamId::ECHO_FEEDBACK), 0.33);
            assert_eq!(full_store.get(ParamId::MASTER_GAIN), -4.5);
            // Missing keys take defaults on the full apply path.
            assert_eq!(
                full_store.get(ParamId::ECHO_TONE),
                ParamId::ECHO_TONE.spec().default
            );
            assert_eq!(full_store.get(ParamId::BAND_GAIN[0]), 0.0);
        }
        {
            // Legacy and unknown preset keys take fx defaults and ignore non fx.
            // A pre-Phase 2 file: stable 0.1.0 keys only, no colour/glue/deck-FX/phones entries.
            let json = json!({
                "schema_version": 1,
                "name": "Legacy 0.1.0",
                "parameters": {
                    "echo_feedback": 0.82,
                    "master_gain": -6.0,
                    "deck_a_echo_send": 0.7,
                    "dub_drive_enabled": 1.0,
                    "tremolo_enabled": 1.0,
                    "tremolo_rate": 6.0
                }
            })
            .to_string();
            let preset = SoundPreset::from_json(&json).unwrap();
            let store = ParamStore::new();
            // Dirty every Phase 2 slot so the assertions prove missing FX keys reset while non-FX
            // slots are left untouched.
            for id in PHASE_TWO_PARAMS {
                let spec = id.spec();
                store.set(
                    id,
                    if spec.default == spec.max {
                        spec.min
                    } else {
                        spec.max
                    },
                );
            }
            let phones_before = store.get(ParamId::PHONES_LEVEL);

            preset.apply(&store).unwrap();
            assert_eq!(store.get(ParamId::ECHO_FEEDBACK), 0.82);
            assert_eq!(store.get(ParamId::DECK_A_ECHO_SEND), 0.7);
            // master_gain is not FX-scoped, so the legacy key is ignored.
            assert_eq!(store.get(ParamId::MASTER_GAIN), 0.0);
            // Legacy insert keys remain addressable so old files still reproduce their state.
            assert!(store.get_bool(ParamId::DUB_DRIVE_ENABLED));
            assert!(store.get_bool(ParamId::TREMOLO_ENABLED));
            assert_eq!(store.get(ParamId::TREMOLO_RATE_HZ), 6.0);

            assert!(!store.get_bool(ParamId::COLOR_FILTER_ENABLED));
            assert_eq!(store.get(ParamId::COLOR_FILTER_SWEEP), 0.0);
            assert_eq!(store.get(ParamId::COLOR_FILTER_RESONANCE), 2.0);
            assert!(!store.get_bool(ParamId::BUS_GLUE_ENABLED));
            assert_eq!(store.get(ParamId::BUS_GLUE_THRESHOLD_DB), -18.0);
            assert_eq!(store.get(ParamId::BUS_GLUE_MIX), 0.5);
            assert!(store.get_bool(ParamId::DECK_A_FX_ENABLED));
            assert!(store.get_bool(ParamId::DECK_B_FX_ENABLED));
            // Phones level is headphone monitoring, not FX: its dirtied value stays.
            assert_eq!(store.get(ParamId::PHONES_LEVEL), phones_before);

            // Unknown keys are ignored; present FX keys apply and missing FX keys take defaults.
            let json = json!({
                "schema_version": 1,
                "name": "Future",
                "parameters": {
                    "future_parameter": 42.0,
                    "echo_feedback": 0.9
                }
            })
            .to_string();
            let preset = SoundPreset::from_json(&json).unwrap();
            let store = ParamStore::new();
            store.set(ParamId::ECHO_FEEDBACK, 0.1);
            store.set(ParamId::ECHO_TONE, 0.17);
            store.set(ParamId::BAND_GAIN[2], 4.0);
            preset.apply(&store).unwrap();
            // Present FX key is applied; missing FX key returns to its default.
            assert_eq!(store.get(ParamId::ECHO_FEEDBACK), 0.9);
            assert_eq!(
                store.get(ParamId::ECHO_TONE),
                ParamId::ECHO_TONE.spec().default
            );
            // Non-FX key stays at its prior value.
            assert_eq!(store.get(ParamId::BAND_GAIN[2]), 4.0);
        }
        {
            // Factory presets stay in spec reset fx and keep invariants.
            let presets = factory_presets();
            assert_eq!(presets.len(), 7);
            for preset in &presets {
                assert_eq!(preset.parameters.len(), ParamId::COUNT);
            }
            assert_eq!(
                presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
                [
                    "Default",
                    "Open Format",
                    "House / Techno",
                    "Hip-Hop / Scratch",
                    "Latin / Sonidero",
                    "Bass / EDM",
                    "Reggae / Dub"
                ]
            );
            for (index, preset) in presets.iter().enumerate() {
                assert!(
                    presets[..index]
                        .iter()
                        .all(|other| other.parameters != preset.parameters),
                    "{} repeats another factory preset",
                    preset.name
                );
                for id in ParamId::all().filter(|&id| !is_fx_scoped(id)) {
                    assert_eq!(
                        preset.parameters[&id.key()],
                        id.spec().default,
                        "{} sets {}, which recall ignores",
                        preset.name,
                        id.name()
                    );
                }
            }
            let store = ParamStore::new();
            presets[1].apply(&store).unwrap();
            assert!(store.get_bool(ParamId::FILTER_ENABLED));
            presets[0].apply(&store).unwrap();
            assert!(!store.get_bool(ParamId::FILTER_ENABLED));

            for preset in &presets {
                let store = ParamStore::new();
                for id in PHASE_TWO_PARAMS {
                    let spec = id.spec();
                    store.set(
                        id,
                        if spec.default == spec.max {
                            spec.min
                        } else {
                            spec.max
                        },
                    );
                }
                preset.apply(&store).unwrap();
                for id in PHASE_TWO_PARAMS {
                    let spec = id.spec();
                    let value = store.get(id);
                    assert!(
                        value.is_finite() && value >= spec.min && value <= spec.max,
                        "factory preset {:?} left {} = {value} outside {}..={}",
                        preset.name,
                        id.name(),
                        spec.min,
                        spec.max
                    );
                    assert_eq!(spec.clamp(value), value, "{} was clamped", id.name());
                }
            }

            // The Default preset resets FX slots to their documented defaults and leaves the
            // non-FX phones level untouched.
            let store = ParamStore::new();
            for id in PHASE_TWO_PARAMS {
                let spec = id.spec();
                store.set(
                    id,
                    if spec.default == spec.max {
                        spec.min
                    } else {
                        spec.max
                    },
                );
            }
            let phones_before = store.get(ParamId::PHONES_LEVEL);
            presets[0].apply(&store).unwrap();
            for id in PHASE_TWO_PARAMS {
                if id == ParamId::PHONES_LEVEL {
                    assert_eq!(store.get(id), phones_before);
                } else {
                    assert_eq!(
                        store.get(id),
                        id.spec().default,
                        "{} preset changed FX {} away from its default",
                        presets[0].name,
                        id.name()
                    );
                }
            }

            // Default resets every FX-scoped parameter without touching any non-FX parameter.
            let preset = &factory_presets()[0];
            assert_eq!(preset.name, "Default");
            let store = ParamStore::new();
            for id in ParamId::all() {
                store.set(id, dirty_value(id));
            }
            let non_fx_before = non_fx_ids()
                .into_iter()
                .map(|id| (id, store.get(id).to_bits()))
                .collect::<Vec<_>>();
            preset.apply(&store).unwrap();
            assert_non_fx_bits_unchanged(&store, &non_fx_before, "Default");
            for id in ParamId::all().filter(|&id| is_fx_scoped(id)) {
                assert_eq!(
                    store.get(id),
                    id.spec().default,
                    "Default preset did not reset FX {}",
                    id.name()
                );
            }

            for preset in &presets {
                let store = ParamStore::new();
                // Dirty the slots first so the preset has to write them back deliberately.
                store.set_bool(ParamId::COLOR_FILTER_ENABLED, true);
                store.set(ParamId::COLOR_FILTER_SWEEP, 0.85);
                store.set_bool(ParamId::DECK_A_FX_ENABLED, false);
                store.set_bool(ParamId::DECK_B_FX_ENABLED, false);
                preset.apply(&store).unwrap();
                assert_eq!(
                    store.get(ParamId::COLOR_FILTER_SWEEP),
                    0.0,
                    "{} left the colour sweep off-centre",
                    preset.name
                );
                assert!(
                    !store.get_bool(ParamId::COLOR_FILTER_ENABLED),
                    "{} enabled the colour filter",
                    preset.name
                );
                assert!(
                    store.get_bool(ParamId::DECK_A_FX_ENABLED),
                    "{} disabled deck A FX",
                    preset.name
                );
                assert!(
                    store.get_bool(ParamId::DECK_B_FX_ENABLED),
                    "{} disabled deck B FX",
                    preset.name
                );
            }

            let by_name = |name: &str| {
                presets
                    .iter()
                    .find(|p| p.name == name)
                    .unwrap_or_else(|| panic!("missing factory preset {name}"))
            };

            let open_format = ParamStore::new();
            by_name("Open Format").apply(&open_format).unwrap();
            assert!(open_format.get_bool(ParamId::BUS_GLUE_ENABLED));
            assert_eq!(open_format.get(ParamId::BUS_GLUE_THRESHOLD_DB), -16.0);
            assert_eq!(open_format.get(ParamId::BUS_GLUE_MIX), 0.30);

            let sonidero = ParamStore::new();
            by_name("Latin / Sonidero").apply(&sonidero).unwrap();
            assert_eq!(sonidero.get(ParamId::MIC_PITCH_ST), -3.0);
            assert!(sonidero.get(ParamId::MIC_ECHO_SEND) > 0.0);
            assert!(sonidero.get(ParamId::MIC_REVERB_SEND) > 0.0);

            // The neutral reference must not turn bus glue on.
            let default = ParamStore::new();
            by_name("Default").apply(&default).unwrap();
            assert!(!default.get_bool(ParamId::BUS_GLUE_ENABLED));
        }
        {
            // Presets never switch the mic on and reset missing fx rack keys.
            let store = ParamStore::new();
            assert!(!store.get_bool(ParamId::MIC_ENABLED));

            // A preset saved with Mic DSP & FX Rack tweaks recalls those params without
            // turning an OFF mic ON.
            let preset_with_mic = SoundPreset::from_json(
                r#"{
                "schema_version": 1,
                "name": "Dub MC",
                "parameters": {
                    "mic_enabled": 1.0,
                    "mic_hpf": 120.0,
                    "mic_echo_send": 0.45,
                    "echo_ping_pong": 1.0,
                    "echo_saturation": 0.65,
                    "echo_to_reverb_send": 0.35,
                    "reverb_pre_delay": 30.0,
                    "fx_return_hpf": 110.0,
                    "fx_return_level": 0.85,
                    "fx_return_kill": 0.0
                }
            }"#,
            )
            .unwrap();
            preset_with_mic.apply(&store).unwrap();
            assert!(
                !store.get_bool(ParamId::MIC_ENABLED),
                "preset recall must not enable an OFF mic"
            );
            assert_eq!(store.get(ParamId::MIC_HPF_HZ), 120.0);
            assert_eq!(store.get(ParamId::MIC_ECHO_SEND), 0.45);
            assert!(store.get_bool(ParamId::ECHO_PING_PONG));
            assert_eq!(store.get(ParamId::ECHO_SATURATION), 0.65);
            assert_eq!(store.get(ParamId::ECHO_TO_REVERB_SEND), 0.35);
            assert_eq!(store.get(ParamId::REVERB_PRE_DELAY_MS), 30.0);
            assert_eq!(store.get(ParamId::FX_RETURN_HPF_HZ), 110.0);
            assert_eq!(store.get(ParamId::FX_RETURN_LEVEL), 0.85);
            assert!(!store.get_bool(ParamId::FX_RETURN_KILL));

            // Legacy preset without Mic or FX Rack keys resets FX Rack to safe defaults and
            // keeps MIC_ENABLED = false.
            let legacy = SoundPreset::from_json(
                r#"{"schema_version": 1, "name": "Legacy", "parameters": {"echo_feedback": 0.5}}"#,
            )
            .unwrap();
            legacy.apply(&store).unwrap();
            assert!(!store.get_bool(ParamId::MIC_ENABLED));
            assert_eq!(store.get(ParamId::FX_RETURN_LEVEL), 1.0);
            assert!(!store.get_bool(ParamId::FX_RETURN_KILL));
            assert_eq!(store.get(ParamId::FX_RETURN_HPF_HZ), 80.0);
            assert_eq!(store.get(ParamId::MIC_ECHO_SEND), 0.0);
        }
    }

    const PHASE_TWO_PARAMS: [ParamId; 9] = [
        ParamId::COLOR_FILTER_ENABLED,
        ParamId::COLOR_FILTER_SWEEP,
        ParamId::COLOR_FILTER_RESONANCE,
        ParamId::BUS_GLUE_ENABLED,
        ParamId::BUS_GLUE_THRESHOLD_DB,
        ParamId::BUS_GLUE_MIX,
        ParamId::DECK_A_FX_ENABLED,
        ParamId::DECK_B_FX_ENABLED,
        ParamId::PHONES_LEVEL,
    ];

    fn dirty_value(id: ParamId) -> f32 {
        let spec = id.spec();
        let raw = match spec.kind {
            crate::params::ParamKind::Boolean => {
                if spec.default >= 0.5 {
                    0.0
                } else {
                    1.0
                }
            }
            crate::params::ParamKind::Choice => {
                let count = spec.variants.len() as f32;
                (spec.default.round() + 1.0) % count
            }
            crate::params::ParamKind::Continuous => {
                if (spec.default - spec.min).abs() > (spec.max - spec.default).abs() {
                    spec.min + (spec.default - spec.min) * 0.25
                } else {
                    spec.max - (spec.max - spec.default) * 0.25
                }
            }
        };
        spec.clamp(raw)
    }

    fn non_fx_ids() -> Vec<ParamId> {
        ParamId::all().filter(|&id| !is_fx_scoped(id)).collect()
    }

    fn dirty_all_non_fx(store: &ParamStore) -> Vec<(ParamId, u32)> {
        let mut before = Vec::new();
        for id in non_fx_ids() {
            store.set(id, dirty_value(id));
            before.push((id, store.get(id).to_bits()));
        }
        before
    }

    fn assert_non_fx_bits_unchanged(store: &ParamStore, before: &[(ParamId, u32)], context: &str) {
        for &(id, bits) in before {
            assert_eq!(
                store.get(id).to_bits(),
                bits,
                "{context} wrote non-FX {}",
                id.name()
            );
        }
    }

    const SIREN_MODULE: &[ParamId] = &[
        ParamId::SIREN_WAVEFORM,
        ParamId::SIREN_LFO_SHAPE,
        ParamId::SIREN_PITCH_HZ,
        ParamId::SIREN_RATE_HZ,
        ParamId::SIREN_DEPTH,
        ParamId::SIREN_DRY,
        ParamId::SIREN_ECHO_SEND,
        ParamId::SIREN_REVERB_SEND,
    ];
    const ECHO_MODULE: &[ParamId] = &[
        ParamId::ECHO_SYNC,
        ParamId::ECHO_DIVISION,
        ParamId::ECHO_TIME_MS,
        ParamId::ECHO_FEEDBACK,
        ParamId::ECHO_TONE,
        ParamId::ECHO_MODULATION,
        ParamId::ECHO_RETURN,
        ParamId::ECHO_TIME_MODE,
    ];
    const REVERB_MODULE: &[ParamId] = &[
        ParamId::REVERB_TYPE,
        ParamId::REVERB_DECAY,
        ParamId::REVERB_TONE,
        ParamId::REVERB_DAMPING,
        ParamId::REVERB_RETURN,
    ];
    const MIC_MODULE: &[ParamId] = &[
        ParamId::MIC_HPF_HZ,
        ParamId::MIC_EQ_LOW_DB,
        ParamId::MIC_EQ_HIGH_DB,
        ParamId::MIC_ECHO_SEND,
        ParamId::MIC_REVERB_SEND,
        ParamId::MIC_PITCH_ST,
        ParamId::MIC_VOICE_FILTER,
    ];
    const FILTER_MODULE: &[ParamId] = &[
        ParamId::FILTER_ENABLED,
        ParamId::FILTER_MODE,
        ParamId::FILTER_CUTOFF_HZ,
        ParamId::FILTER_RESONANCE,
        ParamId::DUB_FILTER_ROUTING,
        ParamId::FILTER_DRIVE,
        ParamId::FILTER_LFO_RATE_HZ,
        ParamId::FILTER_LFO_DEPTH,
        ParamId::FILTER_MIX,
        ParamId::FILTER_LFO_SYNC,
        ParamId::FILTER_LFO_WAVE,
    ];

    fn expected_module_params(module: ModuleKind) -> &'static [ParamId] {
        match module {
            ModuleKind::Siren => SIREN_MODULE,
            ModuleKind::Echo => ECHO_MODULE,
            ModuleKind::Reverb => REVERB_MODULE,
            ModuleKind::Mic => MIC_MODULE,
            ModuleKind::Filter => FILTER_MODULE,
        }
    }

    /// Module-preset parameters plus the FX parameters that no module preset writes.
    fn expected_fx_ids() -> Vec<ParamId> {
        let mut ids = vec![
            // Tape Echo
            ParamId::ECHO_CLOCK_SYNC,
            ParamId::ECHO_ENABLED,
            ParamId::ECHO_SEND,
            ParamId::ECHO_SEND_BANDPASS_HZ,
            ParamId::ECHO_SEND_BANDPASS_Q,
            ParamId::ECHO_PUNCH,
            ParamId::DECK_A_ECHO_SEND,
            ParamId::DECK_B_ECHO_SEND,
            // Reverb
            ParamId::REVERB_ENABLED,
            ParamId::REVERB_SEND,
            ParamId::REVERB_SEND_BANDPASS_HZ,
            ParamId::REVERB_SEND_BANDPASS_Q,
            ParamId::REVERB_PUNCH,
            ParamId::DECK_A_REVERB_SEND,
            ParamId::DECK_B_REVERB_SEND,
            // Dub Siren
            ParamId::SIREN_TRIGGER,
            ParamId::SIREN_LATCH,
            ParamId::SIREN_ENABLED,
            // Master Inserts
            ParamId::COLOR_FILTER_ENABLED,
            ParamId::COLOR_FILTER_SWEEP,
            ParamId::COLOR_FILTER_RESONANCE,
            ParamId::BUS_GLUE_ENABLED,
            ParamId::BUS_GLUE_THRESHOLD_DB,
            ParamId::BUS_GLUE_MIX,
            ParamId::DUB_DRIVE_ENABLED,
            ParamId::DUB_DRIVE_AMOUNT,
            ParamId::DUB_DRIVE_MIX,
            ParamId::TREMOLO_ENABLED,
            ParamId::TREMOLO_RATE_HZ,
            ParamId::TREMOLO_DEPTH,
            // FX path switches
            ParamId::AUX_PUNCH_ENABLED,
            ParamId::DECK_A_FX_ENABLED,
            ParamId::DECK_B_FX_ENABLED,
            // Sound System FX Rack
            ParamId::ECHO_PING_PONG,
            ParamId::ECHO_SATURATION,
            ParamId::ECHO_TO_REVERB_SEND,
            ParamId::REVERB_PRE_DELAY_MS,
            ParamId::FX_RETURN_HPF_HZ,
            ParamId::FX_RETURN_LEVEL,
            ParamId::FX_RETURN_KILL,
            // Mic Channel DSP & FX sends
            ParamId::MIC_GAIN_DB,
            ParamId::MIC_MUTE,
            ParamId::MIC_TALKOVER_ENABLED,
            ParamId::MIC_TALKOVER_DEPTH_DB,
            ParamId::MIC_TALKOVER_THRESHOLD_DB,
        ];
        for params in [
            SIREN_MODULE,
            ECHO_MODULE,
            REVERB_MODULE,
            FILTER_MODULE,
            MIC_MODULE,
        ] {
            ids.extend_from_slice(params);
        }
        ids.extend(ParamId::SAMPLE_ECHO_SEND);
        ids.extend(ParamId::SAMPLE_REVERB_SEND);
        ids
    }

    #[test]
    fn preset_files_reject_other_versions_and_protect_existing() {
        {
            // Preset and mapping files round trip and reject other schema versions.
            let dir = std::env::temp_dir().join(format!(
                "slktr-preset-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |duration| duration.as_nanos())
            ));
            let preset_file = dir.join("preset.json");
            let mapping_file = dir.join("mapping.json");
            let store = ParamStore::new();
            store.set(ParamId::REVERB_DECAY, 0.88);
            let preset = SoundPreset::from_store(&store, "File Test");
            export_preset(&preset_file, &preset).unwrap();
            let loaded = import_preset(&preset_file).unwrap();
            let target = ParamStore::new();
            loaded.apply(&target).unwrap();
            assert_eq!(target.get(ParamId::REVERB_DECAY), 0.88);
            for schema_version in [0, 2] {
                let other = SoundPreset {
                    schema_version,
                    ..loaded.clone()
                };
                assert!(other.validate().is_err(), "version {schema_version}");
            }

            let table = MappingTable::builtin();
            export_mapping(&mapping_file, &table).unwrap();
            let loaded_table = import_mapping(&mapping_file).unwrap();
            let params = ParamStore::new();
            assert_eq!(
                loaded_table.dispatch(
                    crate::midi::MidiEvent::Note {
                        channel: 1,
                        note: 3,
                        velocity: 127
                    },
                    &params
                ),
                crate::midi::mapping::Dispatch::Action(
                    crate::midi::mapping::MidiAction::TriggerPad(0)
                )
            );
            let _ = std::fs::remove_dir_all(dir);
        }
        {
            // User midi presets round trip and protect existing files.
            let dir = temp_settings_dir().join("midi");
            assert_eq!(list_midi_presets_in(&dir), Ok(Vec::new()));

            let profile = MappingTable::builtin().to_profile("anything");
            save_midi_preset_in(&dir, "Zed", &profile, false).unwrap();
            save_midi_preset_in(&dir, "My Rig", &profile, false).unwrap();
            std::fs::write(dir.join("notes.txt"), "").unwrap();
            assert_eq!(
                list_midi_presets_in(&dir),
                Ok(vec!["My Rig".to_owned(), "Zed".to_owned()])
            );
            let loaded = load_midi_preset_from(&dir, "My Rig").unwrap();
            assert_eq!(loaded.name, "My Rig");
            assert_eq!(loaded.bindings.len(), profile.bindings.len());
            assert_eq!(loaded.leds, profile.leds);

            let empty = MappingProfile::default();
            assert!(save_midi_preset_in(&dir, "Zed", &empty, false).is_err());
            assert!(
                !load_midi_preset_from(&dir, "Zed")
                    .unwrap()
                    .bindings
                    .is_empty()
            );
            save_midi_preset_in(&dir, "Zed", &empty, true).unwrap();
            assert!(
                load_midi_preset_from(&dir, "Zed")
                    .unwrap()
                    .bindings
                    .is_empty()
            );

            assert!(save_midi_preset_in(&dir, "../escape", &profile, true).is_err());
            assert!(load_midi_preset_from(&dir, "../midi/Zed").is_err());
            assert!(load_midi_preset_from(&dir, "Missing").is_err());
            let _ = std::fs::remove_dir_all(dir.parent().unwrap());
        }
    }

    fn temp_settings_dir() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "slktr-settings-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        ))
    }

    #[test]
    fn settings_file_round_trips_and_survives_missing_failed_and_invalid_files() {
        let dir = temp_settings_dir();
        let path = dir.join("settings.json");
        assert_eq!(load_settings_file(&path).unwrap(), None, "no folder yet");
        let mut settings = AppSettings {
            output_device: Some("Speakers".into()),
            mic_input_device: Some("Shure SM7B (USB)".into()),
            library_sidebar_width: 320,
            queue_panel_width: 370,
            ..AppSettings::default()
        };
        save_settings_file(&path, &settings).unwrap();
        settings.sync_legacy_routing_fields();
        assert_eq!(load_settings_file(&path).unwrap(), Some(settings));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(load_settings_file(&path).unwrap(), None);

        for theme in Theme::ALL {
            for layout in LayoutMode::ALL {
                let settings = AppSettings {
                    schema_version: SETTINGS_SCHEMA_VERSION,
                    theme,
                    layout,
                    ..AppSettings::default()
                };
                save_settings_file(&path, &settings).unwrap();
                assert_eq!(load_settings_file(&path).unwrap(), Some(settings));
            }
        }

        // A serialization failure after writing starts must leave the last save intact.
        let previous = std::fs::read(&path).unwrap();
        let invalid_keys = std::collections::BTreeMap::from([((1, 2), true)]);
        assert!(save_json(&path, &invalid_keys).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), previous);
        assert!(!dir.join("settings.json.tmp").exists());

        std::fs::write(&path, "{\"schema_version\":1,\"theme\":\"neon\"}").unwrap();
        assert!(load_settings_file(&path).is_err());

        for version in [0, SETTINGS_SCHEMA_VERSION + 1] {
            let settings = AppSettings {
                schema_version: version,
                ..AppSettings::default()
            };
            save_settings_file(&path, &settings).unwrap();
            assert!(
                load_settings_file(&path).is_err(),
                "schema version {version} should be rejected"
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn older_and_unknown_settings_load_safely() {
        {
            // Legacy settings default new fields.
            for version in [1, SETTINGS_SCHEMA_VERSION] {
                let legacy = json!({
                    "schema_version": version,
                    "theme": "reggae",
                    "layout": "single_deck",
                    "output_device": null,
                    "deck_a_input_device": null,
                    "deck_b_input_device": null
                });
                let parsed: AppSettings = serde_json::from_value(legacy).unwrap();
                assert_eq!(parsed.console_mode, ConsoleMode::Selector);
                assert_eq!(parsed.key_notation, KeyNotation::Standard);
                assert_eq!(parsed.schema_version, version);
                assert_eq!(parsed.dvs, [DvsDeckSettings::default(); 2]);
                assert_eq!(parsed.dvs[0].lead_in_offset_secs, 0.0);
                assert_eq!(parsed.dvs[1].lead_in_offset_secs, 0.0);
                assert!(!parsed.dvs_enabled && parsed.check_for_updates);
                assert_eq!(parsed.midi, MidiSettings::default());
                assert_eq!(parsed.tooltip_mode, TooltipMode::Detailed);
                assert_eq!(parsed.locale, Locale::En);
                assert_eq!(parsed.automatic_backups, 10);
                assert!(parsed.backup_folders.is_empty());
            }

            // DVS decks round-trip separately, and a partial entry fills in the rest.
            use crate::audio::dvs::DvsMode;
            let mut settings = AppSettings {
                dvs_enabled: true,
                check_for_updates: false,
                ..AppSettings::default()
            };
            settings.dvs[1].mode = DvsMode::Rel;
            settings.dvs[1].threshold_tenths_db = -355;
            settings.dvs[1].lead_in_offset_secs = 23.25;
            let mut raw = serde_json::to_value(&settings).unwrap();
            assert_eq!(raw["dvs"][1]["lead_in_offset_secs"], json!(23.25));
            let parsed: AppSettings = serde_json::from_value(raw.clone()).unwrap();
            assert_eq!(parsed, settings);
            assert_eq!(parsed.dvs[1].lead_in_offset_secs, 23.25);
            raw["dvs"] = json!([{ "mode": "abs" }, {}]);
            let parsed: AppSettings = serde_json::from_value(raw).unwrap();
            assert_eq!(parsed.dvs[0].mode, DvsMode::Abs);
            assert_eq!(parsed.dvs[0].hold_ms, 300);
            assert_eq!(parsed.dvs[0].lead_in_offset_secs, 0.0);
            assert_eq!(parsed.dvs[1], DvsDeckSettings::default());

            for mode in ConsoleMode::ALL {
                let settings = AppSettings {
                    console_mode: mode,
                    ..AppSettings::default()
                };
                let raw = serde_json::to_string(&settings).unwrap();
                let parsed: AppSettings = serde_json::from_str(&raw).unwrap();
                assert_eq!(parsed.console_mode, mode);
            }

            // Phase 1 files without device fields load as None for every theme/layout pair.
            for theme in Theme::ALL {
                for layout in LayoutMode::ALL {
                    let json = json!({
                        "schema_version": SETTINGS_SCHEMA_VERSION,
                        "theme": theme.key(),
                        "layout": layout.key()
                    });
                    let parsed: AppSettings = serde_json::from_value(json).unwrap();
                    parsed.validate().unwrap();
                    assert_eq!(parsed.theme, theme);
                    assert_eq!(parsed.layout, layout);
                    assert_eq!(parsed.output_device, None);
                    assert_eq!(parsed.deck_a_input_device, None);
                    assert_eq!(parsed.deck_b_input_device, None);
                }
            }
        }
        {
            // Refusing a skin name used to reset every setting.
            let mut saved = serde_json::to_value(AppSettings {
                layout: LayoutMode::SingleDeck,
                dvs_enabled: true,
                locale: Locale::Es,
                ..AppSettings::default()
            })
            .unwrap();
            for (theme, expected, written) in [
                (json!("rasta"), Theme::Reggae, "reggae"),
                (json!("vintage_rasta"), Theme::Roots, "roots"),
                (json!("neon"), Theme::Matte, "matte"),
                (json!(7), Theme::Matte, "matte"),
            ] {
                saved["theme"] = theme;
                let loaded: AppSettings = serde_json::from_value(saved.clone()).unwrap();
                assert_eq!(loaded.theme, expected);
                assert_eq!(loaded.layout, LayoutMode::SingleDeck);
                assert!(loaded.dvs_enabled);
                assert_eq!(loaded.locale, Locale::Es);
                assert_eq!(serde_json::to_value(&loaded).unwrap()["theme"], written);
            }
        }
        {
            // Old and unknown isolator and deck knob modes load safely.
            // A 0.2.1 file has neither field: both load as their defaults and then round-trip.
            let legacy = json!({
                "schema_version": SETTINGS_SCHEMA_VERSION,
                "theme": "reggae",
                "layout": "single_deck",
                "dvs_enabled": true
            });
            let parsed: AppSettings = serde_json::from_value(legacy).unwrap();
            assert_eq!(parsed.isolator_mode, IsolatorMode::SoundSystem);
            assert_eq!(parsed.deck_knob_mode, [DeckKnobMode::Gain; 2]);
            assert_eq!(parsed.theme, Theme::Reggae);
            assert_eq!(parsed.layout, LayoutMode::SingleDeck);
            assert!(parsed.dvs_enabled);
            let round_tripped: AppSettings =
                serde_json::from_value(serde_json::to_value(&parsed).unwrap()).unwrap();
            assert_eq!(round_tripped, parsed);

            // Saved choices round-trip under stable snake_case names.
            let chosen = AppSettings {
                isolator_mode: IsolatorMode::Club,
                deck_knob_mode: [DeckKnobMode::Vol, DeckKnobMode::Gain],
                ..AppSettings::default()
            };
            let saved = serde_json::to_value(&chosen).unwrap();
            assert_eq!(saved["isolator_mode"], json!("club"));
            assert_eq!(saved["deck_knob_mode"], json!(["vol", "gain"]));
            assert_eq!(
                serde_json::from_value::<AppSettings>(saved).unwrap(),
                chosen
            );

            // Unknown values fall back to the defaults without losing the other settings.
            let mut unknown = serde_json::to_value(AppSettings {
                theme: Theme::Roots,
                layout: LayoutMode::SingleDeck,
                dvs_enabled: true,
                locale: Locale::Es,
                ..AppSettings::default()
            })
            .unwrap();
            unknown["isolator_mode"] = json!("surround");
            unknown["deck_knob_mode"] = json!(["vol", "mystery"]);
            let loaded: AppSettings = serde_json::from_value(unknown).unwrap();
            assert_eq!(loaded.isolator_mode, IsolatorMode::SoundSystem);
            assert_eq!(loaded.deck_knob_mode, [DeckKnobMode::Gain; 2]);
            assert_eq!(loaded.theme, Theme::Roots);
            assert_eq!(loaded.layout, LayoutMode::SingleDeck);
            assert!(loaded.dvs_enabled);
            assert_eq!(loaded.locale, Locale::Es);

            // A language of a newer SLKTR, or a damaged value, shows English.
            let mut saved = serde_json::to_value(&loaded).unwrap();
            for language in [json!("fr"), json!("ES"), json!(7), json!(null)] {
                saved["locale"] = language;
                let read: AppSettings = serde_json::from_value(saved.clone()).unwrap();
                let expected = AppSettings {
                    locale: Locale::En,
                    ..loaded.clone()
                };
                assert_eq!(read, expected);
            }
            saved.as_object_mut().unwrap().remove("locale");
            let read: AppSettings = serde_json::from_value(saved).unwrap();
            assert_eq!(read.locale, Locale::En);
        }
        {
            // Waveform view and shape are kept and fall back to the defaults.
            let mut saved = serde_json::to_value(AppSettings {
                waveform_view: WaveformView::ThreeBand,
                waveform_shape: WaveformShape::Continuous,
                dvs_enabled: true,
                ..AppSettings::default()
            })
            .unwrap();
            let load = |saved: &serde_json::Value| -> AppSettings {
                serde_json::from_value(saved.clone()).unwrap()
            };
            let kept = load(&saved);
            assert_eq!(kept.waveform_view, WaveformView::ThreeBand);
            assert_eq!(kept.waveform_shape, WaveformShape::Continuous);

            saved["waveform_view"] = json!("stem_split");
            saved["waveform_shape"] = json!(7);
            let unknown = load(&saved);
            let fields = saved.as_object_mut().unwrap();
            fields.remove("waveform_view");
            fields.remove("waveform_shape");
            for settings in [unknown, load(&saved)] {
                assert_eq!(settings.waveform_view, WaveformView::Mono);
                assert_eq!(settings.waveform_shape, WaveformShape::Bars);
                assert!(settings.dvs_enabled);
            }
        }
    }

    #[test]
    fn audio_routing_migrates_persists_and_rejects_shared_pairs() {
        {
            // Legacy device fields load into audio routing.
            let dir = temp_settings_dir();
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("settings.json");
            let load = |phones: serde_json::Value| {
                let legacy = json!({
                    "schema_version": SETTINGS_SCHEMA_VERSION,
                    "theme": "reggae",
                    "layout": "dual_deck",
                    "output_device": "Interface",
                    "deck_a_input_device": "Line A",
                    "deck_b_input_device": "Line B",
                    "mic_input_device": "USB Mic",
                    "phones_output": phones
                });
                std::fs::write(&path, legacy.to_string()).unwrap();
                load_settings_file(&path).unwrap().unwrap()
            };

            let routing = load(json!("main_ch34")).audio_routing;
            assert_eq!(
                routing.master.device,
                Some(DeviceRef::from_name("Interface"))
            );
            assert_eq!(
                routing.cue,
                Some(OutputAssignment {
                    device: None,
                    pair: ChannelPair::CH_3_4,
                })
            );
            for (input, name) in [
                (&routing.decks[0], "Line A"),
                (&routing.decks[1], "Line B"),
                (&routing.mic, "USB Mic"),
            ] {
                assert_eq!(input.device, Some(DeviceRef::from_name(name)));
                assert_eq!(input.pair, ChannelPair::CH_1_2, "{name}");
            }

            assert_eq!(
                load(json!({ "device": "USB Headset" })).audio_routing.cue,
                Some(OutputAssignment {
                    device: Some(DeviceRef::from_name("USB Headset")),
                    pair: ChannelPair::CH_1_2,
                })
            );
            assert_eq!(load(json!("off")).audio_routing.cue, None);

            // Main and phones on one stereo device: drop the cue, keep the other settings.
            let clash = load(json!({ "device": "Interface" }));
            assert_eq!(clash.audio_routing.cue, None);
            assert_eq!(clash.theme, Theme::Reggae);
            let _ = std::fs::remove_dir_all(dir);
        }
        {
            // Legacy settings reset the output device once and persist.
            let dir = temp_settings_dir();
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("settings.json");
            let legacy = json!({
                "schema_version": 1,
                "theme": "reggae",
                "layout": "single_deck",
                "output_device": "Speakers (Realtek)",
                "deck_a_input_device": "Line In 1/2",
                "deck_b_input_device": null
            });
            std::fs::write(&path, legacy.to_string()).unwrap();

            let migrated = load_settings_file(&path).unwrap().unwrap();
            assert_eq!(migrated.schema_version, SETTINGS_SCHEMA_VERSION);
            assert_eq!(migrated.output_device, None);
            assert_eq!(migrated.theme, Theme::Reggae);
            assert_eq!(migrated.layout, LayoutMode::SingleDeck);
            assert_eq!(migrated.deck_a_input_device.as_deref(), Some("Line In 1/2"));

            // The reset is written straight back, so later launches keep their new output choice.
            let on_disk: AppSettings =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(on_disk, migrated);
            assert_eq!(on_disk.output_device, None);

            let mut next = on_disk;
            next.output_device = Some("Speakers (Realtek)".into());
            save_settings_file(&path, &next).unwrap();
            next.sync_legacy_routing_fields();
            assert_eq!(load_settings_file(&path).unwrap().unwrap(), next);
            let _ = std::fs::remove_dir_all(dir);
        }
        {
            // Audio routing persists stays cleared and rejects shared output pairs.
            use crate::audio::routing::InputMode;

            let dir = temp_settings_dir();
            let path = dir.join("settings.json");
            let interface = DeviceRef::with_id("wasapi:1", "Interface");
            let input = |first, mode| InputAssignment {
                device: Some(interface.clone()),
                pair: ChannelPair::new(first),
                mode,
            };
            // Stale legacy names must not replace explicit routing.
            let mut settings = AppSettings {
                output_device: Some("Old Speakers".into()),
                phones_output: PhonesOutput::MainCh34,
                audio_routing: AudioRoutingConfig {
                    master: OutputAssignment {
                        device: Some(interface.clone()),
                        pair: ChannelPair::CH_3_4,
                    },
                    cue: Some(OutputAssignment {
                        device: Some(DeviceRef::with_id("wasapi:2", "USB Headset")),
                        pair: ChannelPair::CH_1_2,
                    }),
                    booth: Some(OutputAssignment {
                        device: None,
                        pair: ChannelPair::CH_5_6,
                    }),
                    booth_gain_tenth_db: -35,
                    sample_rate: Some(44_100),
                    buffer_frames: Some(256),
                    decks: [input(0, InputMode::Thru), input(2, InputMode::Dvs)],
                    mic: input(4, InputMode::Live),
                },
                ..AppSettings::default()
            };
            save_settings_file(&path, &settings).unwrap();
            assert_eq!(load_settings_file(&path).unwrap().as_ref(), Some(&settings));
            assert_eq!(
                load_settings_file(&path)
                    .unwrap()
                    .unwrap()
                    .audio_routing
                    .sample_rate,
                Some(44_100)
            );
            // Old files without the field keep the 48 kHz default (None).
            let old: AudioRoutingConfig =
                serde_json::from_value(json!({ "master": { "pair": "1/2" } })).unwrap();
            assert_eq!(old.sample_rate, None);

            settings.mirror_routing_to_legacy_fields();
            assert_eq!(settings.output_device.as_deref(), Some("Interface"));
            assert_eq!(
                settings.phones_output,
                PhonesOutput::Device("USB Headset".into())
            );

            settings.audio_routing = AudioRoutingConfig::default();
            settings.mirror_routing_to_legacy_fields();
            save_settings_file(&path, &settings).unwrap();
            assert_eq!(
                load_settings_file(&path).unwrap().unwrap().audio_routing,
                AudioRoutingConfig::default()
            );
            let _ = std::fs::remove_dir_all(dir);

            // Two outputs may share channels 1/2 only when they are on different devices.
            settings.audio_routing.booth = Some(OutputAssignment::default());
            assert!(settings.validate().is_err());
            settings.audio_routing.booth = Some(OutputAssignment {
                device: Some(DeviceRef::from_name("Booth Amp")),
                pair: ChannelPair::CH_1_2,
            });
            settings.validate().unwrap();
        }
    }

    #[test]
    fn damaged_layout_and_mixer_values_are_clamped() {
        {
            // Custom crossovers clamp to rising splits.
            let clamp = |sub_hz, bass_hz, mid_hz| {
                let out = CustomCrossoversHz {
                    sub_hz,
                    bass_hz,
                    mid_hz,
                }
                .clamped();
                [out.sub_hz, out.bass_hz, out.mid_hz]
            };
            assert_eq!(clamp(90.0, 300.0, 3_000.0), [90.0, 300.0, 3_000.0]);
            assert_eq!(clamp(0.0, 0.0, 0.0), [40.0, 100.0, 500.0]);
            assert_eq!(clamp(9e9, 9e9, 9e9), [1_000.0, 5_000.0, 12_000.0]);
            assert_eq!(
                clamp(f32::NAN, f32::INFINITY, f32::NAN),
                [90.0, 300.0, 3_000.0]
            );
            let [sub, bass, mid] = clamp(1_000.0, 100.0, 500.0);
            assert!(sub < bass && bass < mid, "{sub} {bass} {mid}");
        }
        {
            // Deck mixer settings clamp and load from old or damaged files.
            let wild = DeckMixerSettings {
                crossfader_cut_in_pct: 90.0,
                vinyl_start_ms: u16::MAX,
                vinyl_brake_ms: 0,
                ..DeckMixerSettings::default()
            }
            .sanitized();
            assert_eq!(wild.crossfader_cut_in_pct, 25.0);
            assert_eq!((wild.vinyl_start_ms, wild.vinyl_brake_ms), (2_000, 20));
            for curve in 0..3 {
                assert_eq!(
                    CrossfaderCurveSetting::from_choice(curve).to_choice(),
                    curve
                );
            }

            let partial: DeckMixerSettings =
                serde_json::from_value(json!({ "crossfader_curve": "cut" })).unwrap();
            assert_eq!(
                partial,
                DeckMixerSettings {
                    crossfader_curve: CrossfaderCurveSetting::Cut,
                    ..DeckMixerSettings::default()
                }
            );

            // A damaged section resets alone, not the whole file.
            let mut saved = serde_json::to_value(AppSettings {
                dvs_enabled: true,
                ..AppSettings::default()
            })
            .unwrap();
            saved["deck_mixer"] = json!({ "vinyl_start_ms": -5 });
            saved["layout_config"] = json!(7);
            let loaded: AppSettings = serde_json::from_value(saved).unwrap();
            assert_eq!(loaded.deck_mixer, DeckMixerSettings::default());
            assert_eq!(loaded.layout_config, LayoutConfig::default());
            assert!(loaded.dvs_enabled);
        }
        {
            // Layout config restores every module once.
            let default = LayoutConfig::default();
            assert_eq!(default.sanitized(), default);
            let damaged: LayoutConfig = serde_json::from_value(json!({
                "unit_slots": ["mic", "future_unit", "mic", "reverb"],
                "full_rows": ["sampler", "sampler"],
                "show_mic": true
            }))
            .unwrap();
            let fixed = damaged.sanitized();
            assert_eq!(
                fixed.unit_slots,
                [
                    UnitSlotId::Mic,
                    UnitSlotId::Reverb,
                    UnitSlotId::TapeEcho,
                    UnitSlotId::DubFilter,
                    UnitSlotId::AuxPunch,
                    UnitSlotId::DubSiren,
                ]
            );
            assert_eq!(
                fixed.full_rows,
                [FullRowId::Sampler, FullRowId::Library, FullRowId::FxRack]
            );
            assert!(fixed.show_mic && fixed.show_library);
        }
        {
            // Fx preset favorites ordering compaction and slot caps.
            let mut settings = AppSettings::default();
            assert!(settings.fx_preset_favorites.is_empty());
            assert!(settings.fx_favorite_indices(ModuleKind::Echo).is_empty());

            // Tape Echo caps at 3 slots (slot 4 is reserved for CLK).
            assert_eq!(ModuleKind::Echo.max_favorites(), 3);
            assert!(settings.toggle_fx_favorite(ModuleKind::Echo, 2));
            assert!(settings.toggle_fx_favorite(ModuleKind::Echo, 0));
            assert!(settings.toggle_fx_favorite(ModuleKind::Echo, 1));
            assert!(!settings.toggle_fx_favorite(ModuleKind::Echo, 3)); // 4th rejected
            assert_eq!(
                settings.fx_favorite_indices(ModuleKind::Echo),
                vec![2, 0, 1]
            );

            // Unstarring compacts remaining slots in order and frees capacity.
            assert!(!settings.toggle_fx_favorite(ModuleKind::Echo, 0));
            assert_eq!(settings.fx_favorite_indices(ModuleKind::Echo), vec![2, 1]);
            assert!(settings.toggle_fx_favorite(ModuleKind::Echo, 3));
            assert_eq!(
                settings.fx_favorite_indices(ModuleKind::Echo),
                vec![2, 1, 3]
            );

            // Other modules (e.g., Reverb) cap at 4 slots.
            assert_eq!(ModuleKind::Reverb.max_favorites(), 4);
            assert!(settings.toggle_fx_favorite(ModuleKind::Reverb, 0));
            assert!(settings.toggle_fx_favorite(ModuleKind::Reverb, 1));
            assert!(settings.toggle_fx_favorite(ModuleKind::Reverb, 2));
            assert!(settings.toggle_fx_favorite(ModuleKind::Reverb, 3));
            if ModuleKind::Reverb.presets().len() > 4 {
                assert!(!settings.toggle_fx_favorite(ModuleKind::Reverb, 4));
            }
            assert_eq!(
                settings.fx_favorite_indices(ModuleKind::Reverb),
                vec![0, 1, 2, 3]
            );

            // Backward-compatible serde round-trip and missing-field default.
            let json = serde_json::to_string(&settings).unwrap();
            let parsed: AppSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed.fx_favorite_indices(ModuleKind::Echo), vec![2, 1, 3]);
            assert_eq!(
                parsed.fx_favorite_indices(ModuleKind::Reverb),
                vec![0, 1, 2, 3]
            );

            let legacy = serde_json::json!({
                "schema_version": SETTINGS_SCHEMA_VERSION,
                "theme": "matte",
                "layout": "dual_deck"
            });
            let legacy_parsed: AppSettings = serde_json::from_value(legacy).unwrap();
            assert!(legacy_parsed.fx_preset_favorites.is_empty());
        }
    }
}
