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
use crate::midi::mapping::{MappingProfile, MappingTable};
use crate::midi::presets::validate_preset_name;
use crate::params::{IsolatorMode, ParamId, ParamStore};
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
}

impl Default for MidiSettings {
    fn default() -> Self {
        Self {
            input_port: None,
            output_port: None,
            feedback_enabled: true,
            soft_takeover: false,
            active_preset: None,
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
    /// Tooltip language. Older settings without this field load as English.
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
        }
    }
}

impl AppSettings {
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
}

impl ModuleKind {
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Siren => "siren",
            Self::Echo => "echo",
            Self::Reverb => "reverb",
            Self::Filter => "filter",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Siren => "Dub siren",
            Self::Echo => "Tape echo",
            Self::Reverb => "Reverb",
            Self::Filter => "Dub filter",
        }
    }

    pub fn presets(self) -> &'static [ModulePreset] {
        match self {
            Self::Siren => &SIREN_PRESETS,
            Self::Echo => &ECHO_PRESETS,
            Self::Reverb => &REVERB_PRESETS,
            Self::Filter => &FILTER_PRESETS,
        }
    }

    /// Maximum number of starred quick-recall pills shown in this module's header.
    /// Tape Echo reserves slot 4 for `CLK`, leaving 3 favorite slots; other modules allow 4.
    pub fn max_favorites(self) -> usize {
        match self {
            Self::Echo => 3,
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
const SIREN_PRESETS: [ModulePreset; 21] = [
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
        name: "Laser Zap",
        values: &[
            (ParamId::SIREN_WAVEFORM, 2.0),
            (ParamId::SIREN_LFO_SHAPE, 2.0),
            (ParamId::SIREN_PITCH_HZ, 1_050.0),
            (ParamId::SIREN_RATE_HZ, 9.0),
            (ParamId::SIREN_DEPTH, 0.80),
            (ParamId::SIREN_DRY, 0.72),
            (ParamId::SIREN_ECHO_SEND, 0.52),
            (ParamId::SIREN_REVERB_SEND, 0.12),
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
        name: "Submarine Ping",
        values: &[
            (ParamId::SIREN_WAVEFORM, 0.0),
            (ParamId::SIREN_LFO_SHAPE, 0.0),
            (ParamId::SIREN_PITCH_HZ, 105.0),
            (ParamId::SIREN_RATE_HZ, 0.18),
            (ParamId::SIREN_DEPTH, 0.55),
            (ParamId::SIREN_DRY, 0.62),
            (ParamId::SIREN_ECHO_SEND, 0.35),
            (ParamId::SIREN_REVERB_SEND, 0.60),
        ],
    },
    ModulePreset {
        name: "Riser Siren",
        values: &[
            (ParamId::SIREN_WAVEFORM, 2.0),
            (ParamId::SIREN_LFO_SHAPE, 3.0),
            (ParamId::SIREN_PITCH_HZ, 260.0),
            (ParamId::SIREN_RATE_HZ, 0.35),
            (ParamId::SIREN_DEPTH, 0.90),
            (ParamId::SIREN_DRY, 0.72),
            (ParamId::SIREN_ECHO_SEND, 0.55),
            (ParamId::SIREN_REVERB_SEND, 0.35),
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
        name: "FX 16",
        values: &[
            (ParamId::SIREN_WAVEFORM, 4.0),
            (ParamId::SIREN_LFO_SHAPE, 5.0),
            (ParamId::SIREN_PITCH_HZ, 655.0),
            (ParamId::SIREN_RATE_HZ, 2.8),
            (ParamId::SIREN_DEPTH, 1.0),
            (ParamId::SIREN_DRY, 1.0),
            (ParamId::SIREN_ECHO_SEND, 0.05),
            (ParamId::SIREN_REVERB_SEND, 0.04),
        ],
    },
    ModulePreset {
        name: "Soundboy",
        values: &[
            (ParamId::SIREN_WAVEFORM, 1.0),
            (ParamId::SIREN_LFO_SHAPE, 5.0),
            (ParamId::SIREN_PITCH_HZ, 825.0),
            (ParamId::SIREN_RATE_HZ, 5.6),
            (ParamId::SIREN_DEPTH, 0.96),
            (ParamId::SIREN_DRY, 0.55),
            (ParamId::SIREN_ECHO_SEND, 0.10),
            (ParamId::SIREN_REVERB_SEND, 0.05),
        ],
    },
    ModulePreset {
        name: "Bristol",
        values: &[
            (ParamId::SIREN_WAVEFORM, 4.0),
            (ParamId::SIREN_LFO_SHAPE, 5.0),
            (ParamId::SIREN_PITCH_HZ, 275.0),
            (ParamId::SIREN_RATE_HZ, 1.4),
            (ParamId::SIREN_DEPTH, 0.87),
            (ParamId::SIREN_DRY, 0.98),
            (ParamId::SIREN_ECHO_SEND, 0.18),
            (ParamId::SIREN_REVERB_SEND, 0.12),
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

const ECHO_PRESETS: [ModulePreset; 7] = [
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
        ],
    },
    ModulePreset {
        name: "Classic Dub",
        values: &[
            (ParamId::ECHO_SYNC, 1.0),
            (ParamId::ECHO_DIVISION, 1.0),
            (ParamId::ECHO_TIME_MS, 360.0),
            (ParamId::ECHO_FEEDBACK, 0.66),
            (ParamId::ECHO_TONE, 0.45),
            (ParamId::ECHO_MODULATION, 0.25),
            (ParamId::ECHO_RETURN, 0.70),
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
        ],
    },
    ModulePreset {
        name: "Feedback Wash",
        values: &[
            (ParamId::ECHO_SYNC, 1.0),
            (ParamId::ECHO_DIVISION, 0.0),
            (ParamId::ECHO_TIME_MS, 480.0),
            (ParamId::ECHO_FEEDBACK, 0.84),
            (ParamId::ECHO_TONE, 0.22),
            (ParamId::ECHO_MODULATION, 0.65),
            (ParamId::ECHO_RETURN, 0.85),
        ],
    },
    ModulePreset {
        name: "Fast Skank",
        values: &[
            (ParamId::ECHO_SYNC, 1.0),
            (ParamId::ECHO_DIVISION, 2.0),
            (ParamId::ECHO_TIME_MS, 160.0),
            (ParamId::ECHO_FEEDBACK, 0.55),
            (ParamId::ECHO_TONE, 0.82),
            (ParamId::ECHO_MODULATION, 0.10),
            (ParamId::ECHO_RETURN, 0.58),
        ],
    },
    ModulePreset {
        name: "Dark Tape",
        values: &[
            (ParamId::ECHO_SYNC, 1.0),
            (ParamId::ECHO_DIVISION, 1.0),
            (ParamId::ECHO_TIME_MS, 320.0),
            (ParamId::ECHO_FEEDBACK, 0.62),
            (ParamId::ECHO_TONE, 0.25),
            (ParamId::ECHO_MODULATION, 0.45),
            (ParamId::ECHO_RETURN, 0.68),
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
            (ParamId::REVERB_TONE, 0.85),
            (ParamId::REVERB_DAMPING, 0.25),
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
        name: "Cavern Wash",
        values: &[
            (ParamId::REVERB_TYPE, 0.0),
            (ParamId::REVERB_DECAY, 0.92),
            (ParamId::REVERB_TONE, 0.75),
            (ParamId::REVERB_DAMPING, 0.18),
            (ParamId::REVERB_RETURN, 0.88),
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
        name: "Tight Splash",
        values: &[
            (ParamId::REVERB_TYPE, 0.0),
            (ParamId::REVERB_DECAY, 0.42),
            (ParamId::REVERB_TONE, 0.85),
            (ParamId::REVERB_DAMPING, 0.20),
            (ParamId::REVERB_RETURN, 0.50),
        ],
    },
];

const FILTER_PRESETS: [ModulePreset; 7] = [
    ModulePreset {
        name: "Default",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 0.0),
            (ParamId::FILTER_CUTOFF_HZ, 20_000.0),
            (ParamId::FILTER_RESONANCE, 0.7),
            (ParamId::DUB_FILTER_ROUTING, 0.0),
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
        ],
    },
    ModulePreset {
        name: "Bypass",
        values: &[
            (ParamId::FILTER_ENABLED, 1.0),
            (ParamId::FILTER_MODE, 0.0),
            (ParamId::FILTER_CUTOFF_HZ, 20_000.0),
            (ParamId::FILTER_RESONANCE, 0.7),
            (ParamId::DUB_FILTER_ROUTING, 0.0),
        ],
    },
];

pub fn factory_presets() -> Vec<SoundPreset> {
    // Every global preset pins the colour filter neutral and both deck FX paths live; only the
    // module-specific voicings below are allowed to vary.
    let default = ParamStore::new();
    default.set(ParamId::COLOR_FILTER_SWEEP, 0.0);
    default.set_bool(ParamId::DECK_A_FX_ENABLED, true);
    default.set_bool(ParamId::DECK_B_FX_ENABLED, true);

    let heavy = ParamStore::new();
    for (index, gain) in [1.5, 0.0, -1.0, -4.0].into_iter().enumerate() {
        heavy.set(ParamId::BAND_GAIN[index], gain);
    }
    heavy.set(ParamId::BAND_ECHO_SEND[0], 0.08);
    heavy.set(ParamId::BAND_ECHO_SEND[1], 0.20);
    heavy.set(ParamId::BAND_ECHO_SEND[2], 0.32);
    heavy.set(ParamId::BAND_ECHO_SEND[3], 0.40);
    heavy.set(ParamId::BAND_REVERB_SEND[0], 0.02);
    heavy.set(ParamId::BAND_REVERB_SEND[1], 0.05);
    heavy.set(ParamId::BAND_REVERB_SEND[2], 0.12);
    heavy.set(ParamId::BAND_REVERB_SEND[3], 0.18);
    heavy.set(ParamId::ECHO_TIME_MS, 360.0);
    heavy.set(ParamId::ECHO_FEEDBACK, 0.68);
    heavy.set(ParamId::ECHO_TONE, 0.50);
    heavy.set(ParamId::ECHO_RETURN, 0.78);
    heavy.set(ParamId::REVERB_TYPE, 0.0);
    heavy.set(ParamId::REVERB_DECAY, 0.78);
    heavy.set(ParamId::REVERB_DAMPING, 0.50);
    heavy.set(ParamId::REVERB_RETURN, 0.62);
    heavy.set_bool(ParamId::FILTER_ENABLED, true);
    heavy.set(ParamId::FILTER_MODE, 0.0);
    heavy.set(ParamId::FILTER_CUTOFF_HZ, 1_100.0);
    heavy.set(ParamId::FILTER_RESONANCE, 1.0);
    heavy.set(ParamId::SIREN_ECHO_SEND, 0.45);
    heavy.set(ParamId::SIREN_REVERB_SEND, 0.18);
    heavy.set(ParamId::COLOR_FILTER_SWEEP, 0.0);
    heavy.set_bool(ParamId::COLOR_FILTER_ENABLED, false);
    heavy.set_bool(ParamId::DECK_A_FX_ENABLED, true);
    heavy.set_bool(ParamId::DECK_B_FX_ENABLED, true);

    let fx = ParamStore::new();
    fx.set_bool(ParamId::FILTER_ENABLED, true);
    fx.set(ParamId::FILTER_MODE, 0.0);
    fx.set(ParamId::FILTER_CUTOFF_HZ, 6_000.0);
    fx.set(ParamId::FILTER_RESONANCE, 0.8);
    fx.set_bool(ParamId::ECHO_SYNC, true);
    fx.set(ParamId::ECHO_DIVISION, 1.0);
    fx.set(ParamId::ECHO_FEEDBACK, 0.55);
    fx.set(ParamId::ECHO_TONE, 0.55);
    fx.set(ParamId::ECHO_RETURN, 0.62);
    fx.set(ParamId::REVERB_TYPE, 0.0);
    fx.set(ParamId::REVERB_DECAY, 0.72);
    fx.set(ParamId::REVERB_TONE, 0.60);
    fx.set(ParamId::REVERB_RETURN, 0.55);
    fx.set(ParamId::SIREN_WAVEFORM, 1.0);
    fx.set(ParamId::SIREN_LFO_SHAPE, 2.0);
    fx.set(ParamId::SIREN_PITCH_HZ, 780.0);
    fx.set(ParamId::SIREN_RATE_HZ, 6.0);
    fx.set(ParamId::SIREN_DEPTH, 0.80);
    fx.set(ParamId::SIREN_DRY, 0.85);
    fx.set(ParamId::SIREN_ECHO_SEND, 0.55);
    fx.set(ParamId::SIREN_REVERB_SEND, 0.22);
    for index in 0..crate::audio::sampler::PAD_COUNT {
        fx.set(ParamId::SAMPLE_ECHO_SEND[index], 0.22);
        fx.set(ParamId::SAMPLE_REVERB_SEND[index], 0.10);
    }
    fx.set(ParamId::COLOR_FILTER_SWEEP, 0.0);
    fx.set_bool(ParamId::COLOR_FILTER_ENABLED, false);
    fx.set_bool(ParamId::DECK_A_FX_ENABLED, true);
    fx.set_bool(ParamId::DECK_B_FX_ENABLED, true);

    let sound_system = ParamStore::new();
    sound_system.set_bool(ParamId::BUS_GLUE_ENABLED, true);
    sound_system.set(ParamId::BUS_GLUE_THRESHOLD_DB, -16.0);
    sound_system.set(ParamId::BUS_GLUE_MIX, 0.35);
    sound_system.set_bool(ParamId::ECHO_SYNC, true);
    sound_system.set(ParamId::ECHO_DIVISION, 1.0);
    sound_system.set(ParamId::ECHO_TIME_MS, 360.0);
    sound_system.set(ParamId::ECHO_FEEDBACK, 0.62);
    sound_system.set(ParamId::ECHO_TONE, 0.48);
    sound_system.set(ParamId::ECHO_MODULATION, 0.28);
    sound_system.set(ParamId::ECHO_RETURN, 0.66);
    sound_system.set(ParamId::REVERB_TYPE, 0.0);
    sound_system.set(ParamId::REVERB_DECAY, 0.78);
    sound_system.set(ParamId::REVERB_TONE, 0.72);
    sound_system.set(ParamId::REVERB_DAMPING, 0.30);
    sound_system.set(ParamId::REVERB_RETURN, 0.62);
    sound_system.set_bool(ParamId::FILTER_ENABLED, true);
    sound_system.set(ParamId::FILTER_MODE, 0.0);
    sound_system.set(ParamId::FILTER_CUTOFF_HZ, 8_000.0);
    sound_system.set(ParamId::FILTER_RESONANCE, 0.8);
    sound_system.set(ParamId::SIREN_ECHO_SEND, 0.35);
    sound_system.set(ParamId::SIREN_REVERB_SEND, 0.15);
    sound_system.set(ParamId::COLOR_FILTER_SWEEP, 0.0);
    sound_system.set_bool(ParamId::COLOR_FILTER_ENABLED, false);
    sound_system.set_bool(ParamId::DECK_A_FX_ENABLED, true);
    sound_system.set_bool(ParamId::DECK_B_FX_ENABLED, true);

    let steppers = ParamStore::new();
    steppers.set_bool(ParamId::BUS_GLUE_ENABLED, true);
    steppers.set(ParamId::BUS_GLUE_THRESHOLD_DB, -14.0);
    steppers.set(ParamId::BUS_GLUE_MIX, 0.30);
    steppers.set_bool(ParamId::ECHO_SYNC, true);
    steppers.set(ParamId::ECHO_DIVISION, 2.0);
    steppers.set(ParamId::ECHO_TIME_MS, 160.0);
    steppers.set(ParamId::ECHO_FEEDBACK, 0.56);
    steppers.set(ParamId::ECHO_TONE, 0.66);
    steppers.set(ParamId::ECHO_MODULATION, 0.12);
    steppers.set(ParamId::ECHO_RETURN, 0.58);
    steppers.set(ParamId::REVERB_TYPE, 1.0);
    steppers.set(ParamId::REVERB_DECAY, 0.48);
    steppers.set(ParamId::REVERB_TONE, 0.55);
    steppers.set(ParamId::REVERB_DAMPING, 0.62);
    steppers.set(ParamId::REVERB_RETURN, 0.45);
    steppers.set(ParamId::SIREN_ECHO_SEND, 0.40);
    steppers.set(ParamId::SIREN_REVERB_SEND, 0.15);
    steppers.set(ParamId::COLOR_FILTER_SWEEP, 0.0);
    steppers.set_bool(ParamId::COLOR_FILTER_ENABLED, false);
    steppers.set_bool(ParamId::DECK_A_FX_ENABLED, true);
    steppers.set_bool(ParamId::DECK_B_FX_ENABLED, true);

    vec![
        SoundPreset::from_store(&default, "Default"),
        SoundPreset::from_store(&heavy, "Heavy Dub"),
        SoundPreset::from_store(&fx, "Siren / FX Ready"),
        SoundPreset::from_store(&sound_system, "Sound System"),
        SoundPreset::from_store(&steppers, "Steppers / Club"),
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

    fn apply_module_preset_to_store(
        store: &ParamStore,
        module: ModuleKind,
        index: usize,
    ) -> Option<&'static str> {
        let preset = module.presets().get(index)?;
        preset.apply(store);
        Some(preset.name)
    }

    fn expected_module_params(module: ModuleKind) -> Vec<ParamId> {
        match module {
            ModuleKind::Siren => vec![
                ParamId::SIREN_WAVEFORM,
                ParamId::SIREN_LFO_SHAPE,
                ParamId::SIREN_PITCH_HZ,
                ParamId::SIREN_RATE_HZ,
                ParamId::SIREN_DEPTH,
                ParamId::SIREN_DRY,
                ParamId::SIREN_ECHO_SEND,
                ParamId::SIREN_REVERB_SEND,
            ],
            ModuleKind::Echo => vec![
                ParamId::ECHO_SYNC,
                ParamId::ECHO_DIVISION,
                ParamId::ECHO_TIME_MS,
                ParamId::ECHO_FEEDBACK,
                ParamId::ECHO_TONE,
                ParamId::ECHO_MODULATION,
                ParamId::ECHO_RETURN,
            ],
            ModuleKind::Reverb => vec![
                ParamId::REVERB_TYPE,
                ParamId::REVERB_DECAY,
                ParamId::REVERB_TONE,
                ParamId::REVERB_DAMPING,
                ParamId::REVERB_RETURN,
            ],
            ModuleKind::Filter => vec![
                ParamId::FILTER_ENABLED,
                ParamId::FILTER_MODE,
                ParamId::FILTER_CUTOFF_HZ,
                ParamId::FILTER_RESONANCE,
                ParamId::DUB_FILTER_ROUTING,
            ],
        }
    }

    #[test]
    fn module_presets_cover_modules_stay_in_spec_and_isolate_writes() {
        const MODULES: [ModuleKind; 4] = [
            ModuleKind::Siren,
            ModuleKind::Echo,
            ModuleKind::Reverb,
            ModuleKind::Filter,
        ];
        const EXPECTED_COUNTS: [usize; 4] = [21, 7, 7, 7];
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
            let mut expected = expected_module_params(module);
            expected.sort_by_key(|id| id.index());
            let allowed = expected
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>();

            let mut names = std::collections::HashSet::new();
            for preset in module.presets() {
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

    #[test]
    fn legacy_eight_pad_preset_only_applies_pad_fx_sends() {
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

    #[test]
    fn sound_preset_json_round_trips_fx_apply_and_apply_full_restores_snapshot() {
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

    #[test]
    fn legacy_and_unknown_preset_keys_take_fx_defaults_and_ignore_non_fx() {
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

    fn expected_fx_ids() -> Vec<ParamId> {
        let mut ids = vec![
            // Tape Echo
            ParamId::ECHO_SYNC,
            ParamId::ECHO_DIVISION,
            ParamId::ECHO_CLOCK_SYNC,
            ParamId::ECHO_ENABLED,
            ParamId::ECHO_TIME_MS,
            ParamId::ECHO_FEEDBACK,
            ParamId::ECHO_TONE,
            ParamId::ECHO_MODULATION,
            ParamId::ECHO_RETURN,
            ParamId::ECHO_SEND,
            ParamId::ECHO_SEND_BANDPASS_HZ,
            ParamId::ECHO_SEND_BANDPASS_Q,
            ParamId::ECHO_PUNCH,
            ParamId::DECK_A_ECHO_SEND,
            ParamId::DECK_B_ECHO_SEND,
            // Reverb
            ParamId::REVERB_TYPE,
            ParamId::REVERB_ENABLED,
            ParamId::REVERB_DECAY,
            ParamId::REVERB_DAMPING,
            ParamId::REVERB_TONE,
            ParamId::REVERB_RETURN,
            ParamId::REVERB_SEND,
            ParamId::REVERB_SEND_BANDPASS_HZ,
            ParamId::REVERB_SEND_BANDPASS_Q,
            ParamId::REVERB_PUNCH,
            ParamId::DECK_A_REVERB_SEND,
            ParamId::DECK_B_REVERB_SEND,
            // Dub Filter
            ParamId::FILTER_CUTOFF_HZ,
            ParamId::FILTER_RESONANCE,
            ParamId::FILTER_MODE,
            ParamId::FILTER_ENABLED,
            ParamId::DUB_FILTER_ROUTING,
            // Dub Siren
            ParamId::SIREN_WAVEFORM,
            ParamId::SIREN_PITCH_HZ,
            ParamId::SIREN_RATE_HZ,
            ParamId::SIREN_DEPTH,
            ParamId::SIREN_TRIGGER,
            ParamId::SIREN_ECHO_SEND,
            ParamId::SIREN_REVERB_SEND,
            ParamId::SIREN_DRY,
            ParamId::SIREN_LATCH,
            ParamId::SIREN_ENABLED,
            ParamId::SIREN_LFO_SHAPE,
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
            ParamId::MIC_HPF_HZ,
            ParamId::MIC_EQ_LOW_DB,
            ParamId::MIC_EQ_HIGH_DB,
            ParamId::MIC_MUTE,
            ParamId::MIC_TALKOVER_ENABLED,
            ParamId::MIC_TALKOVER_DEPTH_DB,
            ParamId::MIC_TALKOVER_THRESHOLD_DB,
            ParamId::MIC_ECHO_SEND,
            ParamId::MIC_REVERB_SEND,
        ];
        ids.extend(ParamId::SAMPLE_ECHO_SEND);
        ids.extend(ParamId::SAMPLE_REVERB_SEND);
        ids
    }

    #[test]
    fn fx_scope_is_exactly_the_fx_module_allowlist() {
        let mut expected = expected_fx_ids();
        expected.sort_by_key(|id| id.index());
        expected.dedup();
        let mut actual = ParamId::all()
            .filter(|&id| is_fx_scoped(id))
            .collect::<Vec<_>>();
        actual.sort_by_key(|id| id.index());
        assert_eq!(actual, expected);
        assert_eq!(actual.len(), 107);
        assert_eq!(non_fx_ids().len(), ParamId::COUNT - 107);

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

    #[test]
    fn sound_presets_only_write_fx_scoped_parameters() {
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

    #[test]
    fn factory_presets_stay_in_spec_reset_fx_and_keep_invariants() {
        let presets = factory_presets();
        assert_eq!(presets.len(), 5);
        for preset in &presets {
            assert_eq!(preset.parameters.len(), ParamId::COUNT);
        }
        assert_eq!(
            presets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            [
                "Default",
                "Heavy Dub",
                "Siren / FX Ready",
                "Sound System",
                "Steppers / Club"
            ]
        );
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

        let sound_system = ParamStore::new();
        by_name("Sound System").apply(&sound_system).unwrap();
        assert!(sound_system.get_bool(ParamId::BUS_GLUE_ENABLED));
        assert_eq!(sound_system.get(ParamId::BUS_GLUE_THRESHOLD_DB), -16.0);
        assert_eq!(sound_system.get(ParamId::BUS_GLUE_MIX), 0.35);

        let steppers = ParamStore::new();
        by_name("Steppers / Club").apply(&steppers).unwrap();
        assert!(steppers.get_bool(ParamId::BUS_GLUE_ENABLED));
        assert_eq!(steppers.get(ParamId::BUS_GLUE_THRESHOLD_DB), -14.0);
        assert_eq!(steppers.get(ParamId::BUS_GLUE_MIX), 0.30);

        // The neutral reference must not turn bus glue on.
        let default = ParamStore::new();
        by_name("Default").apply(&default).unwrap();
        assert!(!default.get_bool(ParamId::BUS_GLUE_ENABLED));
    }

    #[test]
    fn preset_and_mapping_files_round_trip_and_reject_other_schema_versions() {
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
            crate::midi::mapping::Dispatch::Action(crate::midi::mapping::MidiAction::TriggerPad(0))
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_json_round_trips_every_choice_under_stable_names() {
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
    fn legacy_settings_default_new_fields() {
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

    #[test]
    fn legacy_settings_reset_the_output_device_once_and_persist() {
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

    /// Refusing a skin name used to reset every setting.
    #[test]
    fn old_and_unknown_skins_load_and_keep_every_other_setting() {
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

    #[test]
    fn old_and_unknown_isolator_and_deck_knob_modes_load_safely() {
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
    }

    #[test]
    fn waveform_view_and_shape_are_kept_and_fall_back_to_the_defaults() {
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

    #[test]
    fn legacy_device_fields_load_into_audio_routing() {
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

    #[test]
    fn audio_routing_persists_stays_cleared_and_rejects_shared_output_pairs() {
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

    #[test]
    fn panel_widths_leave_room_for_the_track_table() {
        assert_eq!(clamp_sidebar_width(120.0, 1600.0, false), 180.0);
        assert_eq!(clamp_sidebar_width(500.0, 1600.0, false), 420.0);
        assert_eq!(clamp_sidebar_width(310.0, 1360.0, true), 310.0);
        // Narrow window with QUEUE open protects the center track table minimum width.
        assert_eq!(clamp_sidebar_width(420.0, 1020.0, true), 198.0);
        assert_eq!(clamp_queue_width(500., 1360., 420.), 368.);
        assert_eq!(clamp_queue_width(500., 1600., 420.), 420.);
        assert_eq!(clamp_queue_width(100., 1600., 420.), 200.);
    }

    #[test]
    fn presets_never_switch_the_mic_on_and_reset_missing_fx_rack_keys() {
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

    #[test]
    fn user_midi_presets_round_trip_and_protect_existing_files() {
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

    #[test]
    fn fx_preset_favorites_ordering_compaction_and_slot_caps() {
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
