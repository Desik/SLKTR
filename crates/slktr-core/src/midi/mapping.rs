//! Versioned MIDI mapping profiles, the built-in Akai profile and the single dispatch path.

use crate::audio::dvs::DvsMode;
use crate::midi::MidiEvent;
use crate::midi::feedback::{LedMessageKind, LedRule, LedStateSource};
use crate::params::{
    IsolatorMode, ParamId, ParamKind, ParamStore, band_fader_from_db, band_fader_to_db,
    band_knob_from_db, band_knob_to_db, channel_fader_from_db, channel_fader_to_db,
    gain_db_from_fader, gain_db_to_fader,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// v2 added channels. v3 adds 14-bit sources, pitch bend, relative encodings, response shaping,
/// soft-takeover and LED rules. Every v3 field is optional, so v1 and v2 files still load.
pub const MAPPING_SCHEMA_VERSION: u32 = 3;

const SENSITIVITY_RANGE: (f32, f32) = (0.05, 8.0);
const DEADZONE_MAX: f32 = 0.25;
/// CC `n` (0–31) carries the high 7 bits of a 14-bit control and CC `n + 32` the low 7 bits.
const LSB_OFFSET: u8 = 32;
const MAX_14BIT: u16 = 16_383;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingKind {
    Cc,
    Note,
    /// One pitch-bend control per channel. The binding's `number` is always 0.
    PitchBend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingMode {
    Absolute,
    Relative,
    Switch,
    Momentary,
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ParamLaw {
    #[default]
    Curve,
    Fader,
}

/// What `DECK_GAINS` bindings mean. Saved profiles carry `"trim"`; a missing field marks a
/// pre-0.2.2 profile whose absolute deck-gain bindings still move to `DECK_FADERS` on load.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeckGainRole {
    #[default]
    Trim,
}

/// The unity curve of a band gain. `centre` is the 12 o'clock knob curve, where 0.5 travel is
/// 0 dB; a missing value keeps the classic fader curve (0 dB at 0.72).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingUnity {
    Centre,
}

/// Any saved role counts as already migrated, so a value from a newer build cannot make the
/// old-file rule run again. Only a missing field returns `None`.
fn saved_deck_gain_role<'de, D>(deserializer: D) -> Result<Option<DeckGainRole>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let saved = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(saved.map(|_| DeckGainRole::Trim))
}

/// Reads `unity`. An unknown curve falls back to `None` (the fader curve) instead of refusing
/// the whole mapping file.
fn saved_unity<'de, D>(deserializer: D) -> Result<Option<BindingUnity>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let saved = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(saved.and_then(|value| (value.as_str() == Some("centre")).then_some(BindingUnity::Centre)))
}

/// How many bits the control sends. A 14-bit CC binding is stored under its MSB controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BindingResolution {
    #[default]
    #[serde(rename = "7bit")]
    SevenBit,
    #[serde(rename = "14bit")]
    FourteenBit,
}

/// How an endless encoder packs a signed step into a 7-bit value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RelativeEncoding {
    /// 1..=63 is up, 127..=65 is down.
    #[default]
    TwosComplement,
    /// 64 is rest, above is up, below is down.
    BinaryOffset,
    /// Bit 6 is the sign, bits 0–5 are the step.
    SignMagnitude,
}

pub fn decode_relative(encoding: RelativeEncoding, value: u8) -> i8 {
    let value = value & 0x7F;
    match encoding {
        RelativeEncoding::TwosComplement => match value {
            0 | 64 => 0,
            1..=63 => value as i8,
            _ => (i16::from(value) - 128) as i8,
        },
        RelativeEncoding::BinaryOffset => (i16::from(value) - 64) as i8,
        RelativeEncoding::SignMagnitude => {
            let step = (value & 0x3F) as i8;
            if value & 0x40 != 0 { -step } else { step }
        }
    }
}

/// Response of an absolute control over its 0..=1 travel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BindingCurve {
    #[default]
    Linear,
    /// Moves fast at the bottom of the travel.
    Logarithmic,
    /// Moves slowly at the bottom of the travel.
    Exponential,
    /// Slow at both ends, fast in the middle.
    SCurve,
}

impl BindingCurve {
    /// Maps 0..=1 to 0..=1. Both ends are exact on every curve, and 0.5 is exact on `Linear` and
    /// `SCurve`.
    pub fn apply(self, x: f32) -> f32 {
        if x.is_nan() || x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        match self {
            Self::Linear => x,
            Self::Logarithmic => (1.0 + 9.0 * x).log10(),
            Self::Exponential => (10.0_f32.powf(x) - 1.0) / 9.0,
            Self::SCurve => x * x * (3.0 - 2.0 * x),
        }
        .clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiAction {
    PlayPause,
    DeckPlayPause(usize),
    DeckCue(usize),
    DeckARewind,
    DeckBRewind,
    ToggleRecord,
    /// Marks this moment of the running recording.
    AddMarker,
    TapTempo,
    TriggerPad(usize),
    CycleFilterMode,
    CratePrev,
    CrateNext,
    CrateLoadSelected,
    CrateToggle,
    /// Global Stop / Panic: pause decks, stop sampler, mute live inputs, clear FX tails.
    GlobalStop,
    /// Runtime-only per-deck FX HOLD paddle. Note On / CC >= 64 presses; release lets go.
    DeckFxHold(usize),
    /// Runtime-only momentary Mic Push-to-Talk. Note On / CC >= 64 presses; release lets go.
    MicPtt,
    /// Trigger one of a deck's four hot-cue pads. Cues live in `TrackAnalysisCache`, not in
    /// `ParamStore`, so these are one-shot actions rather than transient parameters.
    HotCue {
        deck: usize,
        slot: usize,
    },
    /// Select what controls a deck. The mode lives in `AppSettings`, not in `ParamStore`.
    DeckDvsMode {
        deck: usize,
        mode: DvsMode,
    },
}

impl MidiAction {
    /// Actions whose press and release are both meaningful. These dispatch as
    /// [`Dispatch::ActionHold`] rather than a one-shot [`Dispatch::Action`].
    pub fn is_momentary(self) -> bool {
        matches!(self, Self::DeckFxHold(_) | Self::MicPtt)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dispatch {
    Handled,
    Action(MidiAction),
    /// Momentary action edge: `true` is press/held, `false` is release.
    ActionHold(MidiAction, bool),
    Unhandled,
}

#[derive(Clone, Debug)]
enum Target {
    Param { id: ParamId, law: ParamLaw },
    Action(MidiAction),
}

/// Identifies one physical control as a mapping table keys it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingKey {
    pub kind: BindingKind,
    pub number: u8,
    /// The binding's configured channel: `None` listens on all channels.
    pub channel: Option<u8>,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub channel: Option<u8>,
    pub kind: BindingKind,
    pub number: u8,
    pub mode: BindingMode,
    pub resolution: BindingResolution,
    pub encoding: Option<RelativeEncoding>,
    pub sensitivity: Option<f32>,
    pub curve: BindingCurve,
    pub deadzone: f32,
    pub invert: bool,
    /// `None` follows the global soft-takeover setting.
    pub soft_takeover: Option<bool>,
    /// Whether a band gain uses the 12 o'clock knob curve.
    pub unity: Option<BindingUnity>,
    target: Target,
}

impl Binding {
    pub fn target(&self) -> LearnTarget {
        match self.target {
            Target::Param { id, .. } => LearnTarget::Param(id),
            Target::Action(action) => LearnTarget::Action(action),
        }
    }

    pub fn key(&self) -> BindingKey {
        BindingKey {
            kind: self.kind,
            number: self.number,
            channel: self.channel,
        }
    }
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BindingSpec {
    /// MIDI channels are numbered 1–16. Legacy and built-in mappings listen on all channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<u8>,
    pub kind: BindingKind,
    pub number: u8,
    pub mode: BindingMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub law: Option<ParamLaw>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<MidiAction>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub resolution: BindingResolution,
    /// Step format of a relative encoder. `None` means two's complement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<RelativeEncoding>,
    /// Step multiplier of a relative encoder, 0.05..=8.0. `None` means 1.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<f32>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub curve: BindingCurve,
    /// Ignored travel, 0.0..=0.25: either side of the centre on centred controls such as pitch
    /// and crossfader, and at the bottom on all others.
    #[serde(default, skip_serializing_if = "is_default")]
    pub deadzone: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub invert: bool,
    /// `None` follows the global soft-takeover setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_takeover: Option<bool>,
    /// `centre` selects the 12 o'clock knob curve for a band gain.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "saved_unity"
    )]
    pub unity: Option<BindingUnity>,
}

impl BindingSpec {
    /// A spec with no target yet, listening on all channels, with every option at its default.
    pub fn new(kind: BindingKind, number: u8, mode: BindingMode) -> Self {
        Self {
            channel: None,
            kind,
            number,
            mode,
            param: None,
            law: None,
            action: None,
            resolution: BindingResolution::default(),
            encoding: None,
            sensitivity: None,
            curve: BindingCurve::default(),
            deadzone: 0.0,
            invert: false,
            soft_takeover: None,
            unity: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MappingProfile {
    pub schema_version: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub bindings: Vec<BindingSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leds: Vec<LedRule>,
    /// Always written as `Some(Trim)`. `None` is a pre-0.2.2 file that still needs migration.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "saved_deck_gain_role"
    )]
    pub deck_gain_role: Option<DeckGainRole>,
}

impl Default for MappingProfile {
    fn default() -> Self {
        Self {
            schema_version: MAPPING_SCHEMA_VERSION,
            name: String::new(),
            description: None,
            bindings: Vec::new(),
            leds: Vec::new(),
            deck_gain_role: Some(DeckGainRole::Trim),
        }
    }
}

#[derive(Clone, Debug)]
pub struct MappingTable {
    bindings: Vec<Binding>,
    leds: Vec<LedRule>,
}

impl Default for MappingTable {
    fn default() -> Self {
        Self::builtin()
    }
}

/// UI-side learn state. The mapping itself remains in `MappingTable`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LearnTarget {
    Param(ParamId),
    Action(MidiAction),
}

impl From<ParamId> for LearnTarget {
    fn from(id: ParamId) -> Self {
        Self::Param(id)
    }
}

impl From<MidiAction> for LearnTarget {
    fn from(action: MidiAction) -> Self {
        Self::Action(action)
    }
}

/// Finds a parameter by its key. Deck A's oldest parameters have no deck letter in their key
/// (`deck_pitch`, `sub_gain`), so `deck_a_<name>` is also accepted when `deck_b_<name>` exists.
fn param_from_key(key: &str) -> Option<ParamId> {
    ParamId::from_key(key).or_else(|| {
        let name = key.strip_prefix("deck_a_")?;
        ParamId::from_key(&format!("deck_b_{name}"))?;
        ParamId::from_key(&format!("deck_{name}")).or_else(|| ParamId::from_key(name))
    })
}

impl LearnTarget {
    /// Parses `param:<key>` or `action:<name>[:a|b[:slot|mode]]`. Slots and pads count from 1.
    pub fn parse_canonical(s: &str) -> Result<LearnTarget, String> {
        let text = s.trim().to_ascii_lowercase();
        if let Some(key) = text.strip_prefix("param:") {
            return param_from_key(key)
                .map(Self::Param)
                .ok_or_else(|| format!("unknown parameter {key:?}"));
        }
        let Some(action) = text.strip_prefix("action:") else {
            return Err(format!(
                "invalid MIDI target {s:?}: use param:<key> or action:<name>"
            ));
        };

        let deck = |letter: &str| match letter {
            "a" => Ok(0),
            "b" => Ok(1),
            _ => Err(format!("invalid deck {letter:?} in {s:?}: use a or b")),
        };
        let slot = |number: &str, count: usize| match number.parse::<usize>() {
            Ok(slot) if (1..=count).contains(&slot) => Ok(slot - 1),
            _ => Err(format!(
                "invalid number {number:?} in {s:?}: use 1 to {count}"
            )),
        };
        let parts = action.split(':').collect::<Vec<_>>();
        let action = match parts.as_slice() {
            ["play_pause"] => MidiAction::PlayPause,
            ["deck_play_pause", d] => MidiAction::DeckPlayPause(deck(d)?),
            ["deck_cue", d] => MidiAction::DeckCue(deck(d)?),
            ["deck_a_rewind"] => MidiAction::DeckARewind,
            ["deck_b_rewind"] => MidiAction::DeckBRewind,
            ["toggle_record"] => MidiAction::ToggleRecord,
            ["add_marker"] => MidiAction::AddMarker,
            ["tap_tempo"] => MidiAction::TapTempo,
            ["trigger_pad", n] => {
                MidiAction::TriggerPad(slot(n, crate::audio::sampler::PAD_COUNT)?)
            }
            ["cycle_filter_mode"] => MidiAction::CycleFilterMode,
            ["crate_prev"] => MidiAction::CratePrev,
            ["crate_next"] => MidiAction::CrateNext,
            ["crate_load_selected"] => MidiAction::CrateLoadSelected,
            ["crate_toggle"] => MidiAction::CrateToggle,
            ["global_stop"] => MidiAction::GlobalStop,
            ["deck_fx_hold", d] => MidiAction::DeckFxHold(deck(d)?),
            ["mic_ptt"] => MidiAction::MicPtt,
            ["hot_cue", d, n] => MidiAction::HotCue {
                deck: deck(d)?,
                slot: slot(n, 4)?,
            },
            ["dvs_mode", d, mode] => MidiAction::DeckDvsMode {
                deck: deck(d)?,
                mode: match *mode {
                    "int" => DvsMode::Int,
                    "abs" => DvsMode::Abs,
                    "rel" => DvsMode::Rel,
                    "thru" => DvsMode::Thru,
                    _ => {
                        return Err(format!(
                            "invalid DVS mode {mode:?} in {s:?}: use int, abs, rel or thru"
                        ));
                    }
                },
            },
            _ => return Err(format!("unknown MIDI action {s:?}")),
        };
        Ok(Self::Action(action))
    }

    /// The string [`Self::parse_canonical`] reads back to this target.
    pub fn canonical_key(&self) -> String {
        let deck = |deck: usize| if deck == 0 { "a" } else { "b" };
        let action = match *self {
            Self::Param(id) => {
                let key = id.key();
                // Name deck A in `deck_pitch`, `deck_gain` and `deck_loop`, to match deck B.
                if let Some(name) = key.strip_prefix("deck_") {
                    let alias = format!("deck_a_{name}");
                    if param_from_key(&alias) == Some(id) {
                        return format!("param:{alias}");
                    }
                }
                return format!("param:{key}");
            }
            Self::Action(action) => action,
        };
        let name = match action {
            MidiAction::PlayPause => "play_pause".to_owned(),
            MidiAction::DeckPlayPause(d) => format!("deck_play_pause:{}", deck(d)),
            MidiAction::DeckCue(d) => format!("deck_cue:{}", deck(d)),
            MidiAction::DeckARewind => "deck_a_rewind".to_owned(),
            MidiAction::DeckBRewind => "deck_b_rewind".to_owned(),
            MidiAction::ToggleRecord => "toggle_record".to_owned(),
            MidiAction::AddMarker => "add_marker".to_owned(),
            MidiAction::TapTempo => "tap_tempo".to_owned(),
            MidiAction::TriggerPad(pad) => format!("trigger_pad:{}", pad + 1),
            MidiAction::CycleFilterMode => "cycle_filter_mode".to_owned(),
            MidiAction::CratePrev => "crate_prev".to_owned(),
            MidiAction::CrateNext => "crate_next".to_owned(),
            MidiAction::CrateLoadSelected => "crate_load_selected".to_owned(),
            MidiAction::CrateToggle => "crate_toggle".to_owned(),
            MidiAction::GlobalStop => "global_stop".to_owned(),
            MidiAction::DeckFxHold(d) => format!("deck_fx_hold:{}", deck(d)),
            MidiAction::MicPtt => "mic_ptt".to_owned(),
            MidiAction::HotCue { deck: d, slot } => format!("hot_cue:{}:{}", deck(d), slot + 1),
            MidiAction::DeckDvsMode { deck: d, mode } => {
                let mode = match mode {
                    DvsMode::Int => "int",
                    DvsMode::Abs => "abs",
                    DvsMode::Rel => "rel",
                    DvsMode::Thru => "thru",
                };
                format!("dvs_mode:{}:{mode}", deck(d))
            }
        };
        format!("action:{name}")
    }
}

/// The physical control a binding listens to, for binding without a live MIDI message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingSource {
    /// 1–16, or `None` for all channels.
    pub channel: Option<u8>,
    pub kind: BindingKind,
    /// CC or note number. For 14-bit CC this is the MSB controller, 0–31. Unused for pitch bend.
    pub number: u8,
    pub resolution: BindingResolution,
    /// Set for an endless encoder; `None` for a fader, knob or button.
    pub encoding: Option<RelativeEncoding>,
}

impl From<MidiEvent> for BindingSource {
    fn from(event: MidiEvent) -> Self {
        let (kind, number) = event_address(event);
        Self {
            channel: Some(event.channel()),
            kind,
            number,
            resolution: BindingResolution::SevenBit,
            encoding: None,
        }
    }
}

impl BindingSource {
    fn validate(&self) -> Result<(), String> {
        validate_channel(self.channel)?;
        if self.number > 127 {
            return Err(format!("invalid MIDI number {}", self.number));
        }
        if self.encoding.is_some() && self.kind != BindingKind::Cc {
            return Err("relative encoding needs a CC".to_owned());
        }
        let mode = if self.encoding.is_some() {
            BindingMode::Relative
        } else {
            BindingMode::Absolute
        };
        validate_resolution(self.kind, self.number, mode, self.resolution).map(|_| ())
    }
}

/// The MSB of a just-learned control, waiting briefly for a matching LSB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingMsb {
    pub channel: u8,
    pub controller: u8,
    pub value: u8,
    pub at: Instant,
}

#[derive(Clone, Debug, Default)]
pub struct LearnSession {
    active: bool,
    armed: Option<LearnTarget>,
    mapped: Option<(LearnTarget, MidiEvent, bool)>,
    deadline: Option<Instant>,
    pending_msb: Option<PendingMsb>,
}

impl LearnSession {
    /// How soon CC `n + 32` must follow CC `n` to count as its low 7 bits.
    pub const PAIR_WINDOW: Duration = Duration::from_millis(30);

    pub fn new() -> Self {
        Self::default()
    }

    pub fn active(&self) -> bool {
        self.active
    }

    /// The armed target, or `None` once its timeout has passed.
    pub fn armed(&self) -> Option<LearnTarget> {
        self.armed.filter(|_| !self.is_expired())
    }

    pub fn selected(&self) -> Option<LearnTarget> {
        self.armed().or_else(|| self.mapped.map(|m| m.0))
    }

    /// The armed parameter, if any. Retained for callers that only need a parameter target.
    pub fn armed_param(&self) -> Option<ParamId> {
        match self.armed() {
            Some(LearnTarget::Param(id)) => Some(id),
            _ => None,
        }
    }

    pub fn is_selected(&self, target: impl Into<LearnTarget>) -> bool {
        self.selected() == Some(target.into())
    }

    pub fn confirmation(&self) -> Option<(MidiEvent, bool)> {
        self.mapped.map(|(_, event, saved)| (event, saved))
    }

    pub fn confirm(&mut self, event: MidiEvent, saved: bool) {
        let Some(target) = self.armed() else {
            return;
        };
        self.clear_armed();
        self.mapped = Some((target, event, saved));
        if let MidiEvent::Control {
            channel,
            controller,
            value,
        } = event
            && controller < LSB_OFFSET
        {
            self.pending_msb = Some(PendingMsb {
                channel,
                controller,
                value,
                at: Instant::now(),
            });
        }
    }

    pub fn pending_msb(&self) -> Option<PendingMsb> {
        self.pending_msb
    }

    /// Call with every event that follows [`Self::confirm`]. If `event` is the LSB of the control
    /// just learned, turns that binding into a 14-bit one and returns true. The caller must then
    /// save the mapping and must not dispatch `event`.
    pub fn try_upgrade_14bit(&mut self, event: MidiEvent, table: &mut MappingTable) -> bool {
        self.try_upgrade_14bit_at(event, table, Instant::now())
    }

    /// As [`Self::try_upgrade_14bit`], for an event that arrived at `now`.
    pub fn try_upgrade_14bit_at(
        &mut self,
        event: MidiEvent,
        table: &mut MappingTable,
        now: Instant,
    ) -> bool {
        let Some(msb) = self.pending_msb else {
            return false;
        };
        if now.saturating_duration_since(msb.at) > Self::PAIR_WINDOW {
            self.pending_msb = None;
            return false;
        }
        let is_lsb = matches!(event, MidiEvent::Control { channel, controller, .. }
            if channel == msb.channel && controller == msb.controller + LSB_OFFSET);
        if !is_lsb {
            return false;
        }
        self.pending_msb = None;
        self.mapped
            .is_some_and(|(target, ..)| table.upgrade_to_14bit(target, msb.channel, msb.controller))
    }

    pub fn toggle(&mut self) -> bool {
        self.active = !self.active;
        if !self.active {
            self.clear_armed();
        }
        self.active
    }

    pub fn exit(&mut self) {
        self.active = false;
        self.clear_armed();
    }

    /// Arms a control while learn is active. Repeated presses keep the same target armed.
    /// Inert legacy inserts stay dispatchable from old profiles but are not learn targets.
    pub fn arm(&mut self, id: ParamId) -> bool {
        self.active && self.arm_target(id.into(), None)
    }

    /// Arms a performance action while learn is active.
    pub fn arm_action(&mut self, action: MidiAction) -> bool {
        self.active && self.arm_target(action.into(), None)
    }

    /// Turns learn on if needed and arms `target`, for remote callers. After `timeout` the target
    /// no longer counts as armed; the caller should then clear or exit the session. Returns false
    /// if the target cannot be learned.
    pub fn arm_with_timeout(&mut self, target: LearnTarget, timeout: Option<Duration>) -> bool {
        if !self.arm_target(target, timeout) {
            return false;
        }
        self.active = true;
        true
    }

    fn arm_target(&mut self, target: LearnTarget, timeout: Option<Duration>) -> bool {
        if matches!(target, LearnTarget::Param(id) if !id.is_midi_learnable()) {
            return false;
        }
        self.clear_armed();
        self.armed = Some(target);
        self.deadline = timeout.and_then(|timeout| Instant::now().checked_add(timeout));
        true
    }

    /// True when a target was armed with a timeout that has now passed.
    pub fn is_expired(&self) -> bool {
        self.armed.is_some()
            && self
                .deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
    }

    /// Time left to move a control: 0 once expired, `None` without an armed timeout.
    pub fn timeout_remaining_ms(&self) -> Option<u64> {
        self.armed?;
        let left = self.deadline?.saturating_duration_since(Instant::now());
        Some(u64::try_from(left.as_millis()).unwrap_or(u64::MAX))
    }

    pub fn clear_armed(&mut self) {
        self.mapped = None;
        self.armed = None;
        self.deadline = None;
        self.pending_msb = None;
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Pickup {
    last_hw: Option<f32>,
    picked_up: bool,
}

#[derive(Clone, Copy, Debug)]
struct TakeoverEntry {
    key: BindingKey,
    target: ParamId,
    pickup: Pickup,
}

/// Stops a parameter from jumping when a physical control is not where the software value is.
/// The control takes over only once it reaches or crosses the current value. State is kept per
/// binding, so two controls on one parameter pick up independently.
#[derive(Clone, Debug, Default)]
pub struct SoftTakeoverTracker {
    entries: Vec<TakeoverEntry>,
}

impl SoftTakeoverTracker {
    /// How far software may drift from the last hardware position before pickup is lost.
    const RELEASE: f32 = 0.05;
    /// How close the control must come to pick up without crossing.
    const PICKUP: f32 = 0.025;

    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Forgets every control, for example after a preset or controller change.
    pub fn reset(&mut self) {
        self.entries.clear();
    }

    /// Forgets every binding that targets `id`, for example after an isolator mode change.
    pub fn reset_param(&mut self, id: ParamId) {
        self.entries.retain(|entry| entry.target != id);
    }

    /// Forgets one binding, for example after it was learned again or upgraded to 14 bits.
    pub fn forget(&mut self, key: BindingKey) {
        self.entries.retain(|entry| entry.key != key);
    }

    /// Drops every entry whose address and target no longer match a binding in `table`.
    pub fn retain_in_table(&mut self, table: &MappingTable) {
        self.entries.retain(|entry| {
            table.bindings.iter().any(|binding| {
                binding.key() == entry.key
                    && matches!(binding.target, Target::Param { id, .. } if id == entry.target)
            })
        });
    }

    /// Returns the position to apply, or `None` while the control has not picked up. Both
    /// positions are normalized to 0..=1.
    pub fn filter(
        &mut self,
        key: BindingKey,
        target: ParamId,
        hw_norm: f32,
        current_norm: f32,
    ) -> Option<f32> {
        if !hw_norm.is_finite() {
            return None;
        }
        let index = match self.entries.iter().position(|entry| entry.key == key) {
            Some(index) => {
                if self.entries[index].target != target {
                    self.entries[index] = TakeoverEntry {
                        key,
                        target,
                        pickup: Pickup::default(),
                    };
                }
                index
            }
            None => {
                self.entries.push(TakeoverEntry {
                    key,
                    target,
                    pickup: Pickup::default(),
                });
                self.entries.len() - 1
            }
        };
        let state = &mut self.entries[index].pickup;
        let previous = state.last_hw.replace(hw_norm);
        let distance = (hw_norm - current_norm).abs();

        // After pickup the software value is the last hardware position, unless software moved it.
        let still_held = state.picked_up
            && (distance <= Self::RELEASE
                || previous.is_some_and(|last| (last - current_norm).abs() <= Self::RELEASE));
        let crossed =
            previous.is_some_and(|last| (last - current_norm) * (hw_norm - current_norm) <= 0.0);
        state.picked_up = still_held || distance <= Self::PICKUP || crossed;
        state.picked_up.then_some(hw_norm)
    }
}

/// One control message, reduced to what a binding needs.
#[derive(Clone, Copy, Debug)]
enum Input {
    Note { on: bool },
    Value { value: u16, centre: u16, max: u16 },
}

impl Input {
    fn seven_bit(value: u8) -> Self {
        Self::Value {
            value: u16::from(value.min(127)),
            centre: 64,
            max: 127,
        }
    }

    fn fourteen_bit(value: u16) -> Self {
        Self::Value {
            value: value.min(MAX_14BIT),
            centre: 8_192,
            max: MAX_14BIT,
        }
    }

    fn is_on(self) -> bool {
        match self {
            Self::Note { on } => on,
            Self::Value { value, centre, .. } => value >= centre,
        }
    }
}

impl From<MidiEvent> for Input {
    fn from(event: MidiEvent) -> Self {
        match event {
            MidiEvent::Control { value, .. } => Self::seven_bit(value),
            MidiEvent::Note { velocity, .. } => Self::Note { on: velocity > 0 },
            MidiEvent::PitchBend { value, .. } => Self::fourteen_bit(value),
        }
    }
}

fn event_address(event: MidiEvent) -> (BindingKind, u8) {
    match event {
        MidiEvent::Control { controller, .. } => (BindingKind::Cc, controller),
        MidiEvent::Note { note, .. } => (BindingKind::Note, note),
        MidiEvent::PitchBend { .. } => (BindingKind::PitchBend, 0),
    }
}

impl MappingTable {
    pub fn builtin() -> Self {
        Self::from_profile(&akai_profile()).unwrap_or_else(|_| Self {
            bindings: Vec::new(),
            leds: Vec::new(),
        })
    }

    pub fn from_profile(profile: &MappingProfile) -> Result<Self, String> {
        if profile.schema_version == 0 || profile.schema_version > MAPPING_SCHEMA_VERSION {
            return Err(format!(
                "unsupported mapping schema version {}",
                profile.schema_version
            ));
        }

        let migrate = profile.deck_gain_role.is_none();
        let mut bindings = Vec::new();
        for spec in &profile.bindings {
            validate_channel(spec.channel)?;
            if !mode_is_valid(spec.kind, spec.mode) {
                continue;
            }
            let resolution =
                validate_resolution(spec.kind, spec.number, spec.mode, spec.resolution)?;
            let mut unity = spec.unity;
            let target = if let Some(key) = &spec.param {
                let Some(mut id) = param_from_key(key) else {
                    continue;
                };
                let mut law = spec.law.unwrap_or_default();
                if migrate {
                    if let Some(deck) = ParamId::DECK_GAINS.iter().position(|&gain| gain == id) {
                        // An endless encoder is trim, not a channel fader.
                        if spec.mode != BindingMode::Relative {
                            id = ParamId::DECK_FADERS[deck];
                            law = ParamLaw::Fader;
                        }
                    } else if let Some((deck, band)) = id.band_gain_slot()
                        && is_old_generic_eq(spec, deck, band)
                    {
                        unity = Some(BindingUnity::Centre);
                    }
                }
                Target::Param { id, law }
            } else if let Some(action) = spec.action {
                Target::Action(action)
            } else {
                continue;
            };
            let number = if spec.kind == BindingKind::PitchBend {
                0
            } else {
                spec.number
            };
            // One message maps to one target. A later profile entry replaces an earlier one.
            bindings.retain(|binding: &Binding| {
                binding.kind != spec.kind
                    || binding.number != number
                    || binding.channel != spec.channel
            });
            bindings.push(Binding {
                channel: spec.channel,
                kind: spec.kind,
                number,
                mode: spec.mode,
                resolution,
                encoding: spec.encoding,
                sensitivity: spec
                    .sensitivity
                    .filter(|value| value.is_finite())
                    .map(|value| value.clamp(SENSITIVITY_RANGE.0, SENSITIVITY_RANGE.1)),
                curve: spec.curve,
                deadzone: if spec.deadzone.is_finite() {
                    spec.deadzone.clamp(0.0, DEADZONE_MAX)
                } else {
                    0.0
                },
                invert: spec.invert,
                soft_takeover: spec.soft_takeover,
                unity,
                target,
            });
        }
        for led in &profile.leds {
            validate_channel(Some(led.channel))?;
            if led.number > 127 || led.on_value > 127 || led.off_value > 127 {
                return Err(format!("LED rule {} has a value above 127", led.number));
            }
        }
        Ok(Self {
            bindings,
            leds: profile.leds.clone(),
        })
    }

    pub fn to_profile(&self, name: &str) -> MappingProfile {
        MappingProfile {
            schema_version: MAPPING_SCHEMA_VERSION,
            name: name.to_owned(),
            description: None,
            bindings: self
                .bindings
                .iter()
                .map(|binding| {
                    let (param, law, action) = match binding.target {
                        Target::Param { id, law } => (Some(id.key()), Some(law), None),
                        Target::Action(action) => (None, None, Some(action)),
                    };
                    BindingSpec {
                        channel: binding.channel,
                        kind: binding.kind,
                        number: binding.number,
                        mode: binding.mode,
                        param,
                        law,
                        action,
                        resolution: binding.resolution,
                        encoding: binding.encoding,
                        sensitivity: binding.sensitivity,
                        curve: binding.curve,
                        deadzone: binding.deadzone,
                        invert: binding.invert,
                        soft_takeover: binding.soft_takeover,
                        unity: binding.unity,
                    }
                })
                .collect(),
            leds: self.leds.clone(),
            deck_gain_role: Some(DeckGainRole::Trim),
        }
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    pub fn leds(&self) -> &[LedRule] {
        &self.leds
    }

    /// Arms one controller message for a parameter and replaces its previous binding.
    pub fn learn_binding(&mut self, id: ParamId, event: MidiEvent) {
        self.install(id.into(), event.into());
    }

    pub fn clear_param(&mut self, id: ParamId) {
        self.bindings.retain(
            |binding| !matches!(binding.target, Target::Param { id: target, .. } if target == id),
        );
    }

    /// Binds one controller message to a performance action and replaces its previous binding.
    pub fn learn_action_binding(&mut self, action: MidiAction, event: MidiEvent) {
        self.install(action.into(), event.into());
    }

    pub fn clear_action(&mut self, action: MidiAction) {
        self.bindings.retain(
            |binding| !matches!(binding.target, Target::Action(target) if target == action),
        );
    }

    /// Binds the control that sent `event`, with an explicit resolution or encoder format.
    pub fn learn_binding_ex(
        &mut self,
        target: LearnTarget,
        event: MidiEvent,
        resolution: BindingResolution,
        encoding: Option<RelativeEncoding>,
    ) -> Result<(), String> {
        self.bind_explicit(
            target,
            BindingSource {
                resolution,
                encoding,
                ..event.into()
            },
        )
    }

    /// Binds a described control and replaces the target's previous binding. On an error the
    /// table is unchanged.
    pub fn bind_explicit(
        &mut self,
        target: LearnTarget,
        source: BindingSource,
    ) -> Result<(), String> {
        source.validate()?;
        if matches!(target, LearnTarget::Param(id) if !id.is_midi_learnable()) {
            return Err(format!("{} cannot be mapped", target.canonical_key()));
        }
        self.install(target, source);
        Ok(())
    }

    /// Adjusts `sensitivity` and `invert` on the binding for `target`, if one exists.
    pub fn set_target_options(
        &mut self,
        target: LearnTarget,
        sensitivity: Option<f32>,
        invert: Option<bool>,
    ) {
        if let Some(binding) = self.bindings.iter_mut().find(|b| b.target() == target) {
            if let Some(sens) = sensitivity {
                binding.sensitivity = Some(sens.clamp(0.01, 10.0));
            }
            if let Some(inv) = invert {
                binding.invert = inv;
            }
        }
    }

    fn install(&mut self, target: LearnTarget, source: BindingSource) {
        let (target, momentary, unity) = match target {
            LearnTarget::Param(id) => {
                self.clear_param(id);
                let law = if source.kind == BindingKind::Note {
                    ParamLaw::Curve
                } else {
                    default_law(id)
                };
                let unity = id.band_gain_slot().map(|_| BindingUnity::Centre);
                (Target::Param { id, law }, momentary_param(id), unity)
            }
            LearnTarget::Action(action) => {
                self.clear_action(action);
                (Target::Action(action), action.is_momentary(), None)
            }
        };
        let mode = match source.kind {
            BindingKind::Note if momentary => BindingMode::Momentary,
            BindingKind::Note => BindingMode::Toggle,
            _ if source.encoding.is_some() => BindingMode::Relative,
            _ => BindingMode::Absolute,
        };
        let (number, resolution) = if source.kind == BindingKind::PitchBend {
            (0, BindingResolution::FourteenBit)
        } else {
            (source.number, source.resolution)
        };

        // Replace a conflicting omni default, but keep the opposite deck's explicit binding.
        self.bindings.retain(|b| {
            b.kind != source.kind
                || b.number != number
                || (b.channel.is_some() && b.channel != source.channel)
        });
        if source.kind == BindingKind::Cc {
            if resolution == BindingResolution::FourteenBit {
                self.clear_lsb(source.channel, number);
            } else if let Some(msb) = number.checked_sub(LSB_OFFSET) {
                // This CC is now a control of its own, so it cannot also be an LSB.
                for b in &mut self.bindings {
                    if b.kind == BindingKind::Cc
                        && b.number == msb
                        && (b.channel.is_none()
                            || source.channel.is_none()
                            || b.channel == source.channel)
                    {
                        b.resolution = BindingResolution::SevenBit;
                    }
                }
            }
        }
        self.bindings.push(Binding {
            channel: source.channel,
            kind: source.kind,
            number,
            mode,
            resolution,
            encoding: source.encoding,
            sensitivity: None,
            curve: BindingCurve::default(),
            deadzone: 0.0,
            invert: false,
            soft_takeover: None,
            unity,
            target,
        });
    }

    /// Removes the binding that a new 14-bit control's LSB would otherwise hide.
    fn clear_lsb(&mut self, channel: Option<u8>, msb_cc: u8) {
        self.bindings.retain(|b| {
            b.kind != BindingKind::Cc
                || b.number != msb_cc + LSB_OFFSET
                || (channel.is_some() && b.channel != channel)
        });
    }

    /// Turns the 7-bit binding of `target` into a 14-bit one. Buttons stay 7-bit: they gain
    /// nothing, and the upgrade would hide CC `msb_cc + 32`.
    fn upgrade_to_14bit(&mut self, target: LearnTarget, channel: u8, msb_cc: u8) -> bool {
        if !matches!(target, LearnTarget::Param(id) if id.spec().kind == ParamKind::Continuous) {
            return false;
        }
        let Some(binding) = self.bindings.iter_mut().find(|b| {
            b.kind == BindingKind::Cc
                && b.number == msb_cc
                && b.channel == Some(channel)
                && b.mode == BindingMode::Absolute
                && b.target() == target
        }) else {
            return false;
        };
        binding.resolution = BindingResolution::FourteenBit;
        self.clear_lsb(Some(channel), msb_cc);
        true
    }

    fn binding_for(&self, event: MidiEvent) -> Option<&Binding> {
        let (kind, number) = event_address(event);
        self.binding_at(kind, number, event.channel())
    }

    fn binding_at(&self, kind: BindingKind, number: u8, channel: u8) -> Option<&Binding> {
        self.binding_index_at(kind, number, channel)
            .map(|index| &self.bindings[index])
    }

    fn binding_index_for(&self, event: MidiEvent) -> Option<usize> {
        let (kind, number) = event_address(event);
        self.binding_index_at(kind, number, event.channel())
    }

    fn binding_index_at(&self, kind: BindingKind, number: u8, channel: u8) -> Option<usize> {
        self.bindings
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                b.kind == kind && b.number == number && b.channel.is_none_or(|c| c == channel)
            })
            .max_by_key(|(_, b)| b.channel.is_some())
            .map(|(index, _)| index)
    }

    /// The key of the binding currently mapped to `target`, if any.
    pub fn binding_key_for_target(&self, target: LearnTarget) -> Option<BindingKey> {
        self.bindings
            .iter()
            .find(|binding| binding.target() == target)
            .map(Binding::key)
    }

    /// The target of the binding that matches `event`, without changing pickup state.
    pub fn target_for_event(&self, event: MidiEvent) -> Option<LearnTarget> {
        self.binding_for(event).map(Binding::target)
    }

    /// The target of the binding a resolved message matched.
    pub fn resolved_target(&self, resolved: &ResolvedDispatch) -> Option<LearnTarget> {
        self.bindings.get(resolved.binding).map(Binding::target)
    }

    pub fn mapped_param(&self, event: MidiEvent) -> Option<ParamId> {
        match self.binding_for(event)?.target {
            Target::Param { id, .. } => Some(id),
            Target::Action(_) => None,
        }
    }

    /// The parameter `event` holds on or lets go of, if its binding is momentary. Bindings that
    /// toggle, or set a value, are left to [`Self::dispatch`].
    pub fn momentary_param(&self, event: MidiEvent) -> Option<ParamId> {
        let binding = self.binding_for(event)?;
        let Target::Param { id, .. } = binding.target else {
            return None;
        };
        let holds = match binding.mode {
            BindingMode::Momentary => true,
            BindingMode::Switch | BindingMode::Absolute => id.spec().kind == ParamKind::Boolean,
            BindingMode::Toggle | BindingMode::Relative => false,
        };
        (holds && momentary_param(id)).then_some(id)
    }

    /// Whether CC `msb_cc` on `channel` is the high half of a 14-bit control. Its CC `msb_cc + 32`
    /// must then be combined with it instead of being dispatched alone.
    pub fn is_14bit_cc(&self, channel: u8, msb_cc: u8) -> bool {
        self.binding_at(BindingKind::Cc, msb_cc, channel)
            .is_some_and(|b| b.resolution == BindingResolution::FourteenBit)
    }

    pub fn dispatch(&self, event: MidiEvent, params: &ParamStore) -> Dispatch {
        self.dispatch_with_takeover(event, params, None, false)
    }

    /// Resolves one message without changing a parameter: runs soft-takeover once and captures
    /// the accepted position. Pass the result to [`Self::apply`] after stopping AutoDJ if needed.
    /// Returns `None` when no binding matches the message.
    pub fn resolve(
        &self,
        event: MidiEvent,
        params: &ParamStore,
        soft_takeover: Option<&mut SoftTakeoverTracker>,
        global_soft_takeover: bool,
    ) -> Option<ResolvedDispatch> {
        let index = self.binding_index_for(event)?;
        let binding = &self.bindings[index];
        let tracker = soft_takeover.filter(|_| binding.wants_takeover(global_soft_takeover));
        self.resolve_binding(index, binding, Input::from(event), params, tracker)
    }

    /// Resolves a combined MSB/LSB value for MSB controller `controller` without changing a
    /// parameter. A 7-bit binding gets the high 7 bits. Returns `None` when nothing matches.
    pub fn resolve_14bit(
        &self,
        channel: u8,
        controller: u8,
        value_14bit: u16,
        params: &ParamStore,
        soft_takeover: Option<&mut SoftTakeoverTracker>,
        global_soft_takeover: bool,
    ) -> Option<ResolvedDispatch> {
        let index = self.binding_index_at(BindingKind::Cc, controller, channel)?;
        let binding = &self.bindings[index];
        let value = value_14bit.min(MAX_14BIT);
        let input = match binding.resolution {
            BindingResolution::FourteenBit => Input::fourteen_bit(value),
            BindingResolution::SevenBit => Input::seven_bit((value >> 7) as u8),
        };
        let tracker = soft_takeover.filter(|_| binding.wants_takeover(global_soft_takeover));
        self.resolve_binding(index, binding, input, params, tracker)
    }

    fn resolve_binding(
        &self,
        index: usize,
        binding: &Binding,
        input: Input,
        params: &ParamStore,
        tracker: Option<&mut SoftTakeoverTracker>,
    ) -> Option<ResolvedDispatch> {
        let resolved = binding.resolve(input, params, tracker);
        Some(ResolvedDispatch {
            binding: index,
            input,
            absolute: resolved.absolute,
            accepted: resolved.accepted,
            param: resolved.param,
        })
    }

    /// Applies a resolved message. A rejected or ignored movement does nothing.
    pub fn apply(&self, resolved: &ResolvedDispatch, params: &ParamStore) -> Dispatch {
        if !resolved.accepted {
            return Dispatch::Handled;
        }
        let binding = &self.bindings[resolved.binding];
        binding.apply(resolved.input, resolved.absolute, params)
    }

    /// Dispatches one message. Soft-takeover applies to absolute, continuous parameters when
    /// `soft_takeover` is given and the binding, or else `global_soft_takeover`, asks for it.
    pub fn dispatch_with_takeover(
        &self,
        event: MidiEvent,
        params: &ParamStore,
        soft_takeover: Option<&mut SoftTakeoverTracker>,
        global_soft_takeover: bool,
    ) -> Dispatch {
        let Some(resolved) = self.resolve(event, params, soft_takeover, global_soft_takeover)
        else {
            return Dispatch::Unhandled;
        };
        self.apply(&resolved, params)
    }

    /// Dispatches a combined MSB/LSB value for MSB controller `controller`. A 7-bit binding gets
    /// the high 7 bits.
    pub fn dispatch_14bit(
        &self,
        channel: u8,
        controller: u8,
        value_14bit: u16,
        params: &ParamStore,
        soft_takeover: Option<&mut SoftTakeoverTracker>,
        global_soft_takeover: bool,
    ) -> Dispatch {
        let Some(resolved) = self.resolve_14bit(
            channel,
            controller,
            value_14bit,
            params,
            soft_takeover,
            global_soft_takeover,
        ) else {
            return Dispatch::Unhandled;
        };
        self.apply(&resolved, params)
    }
}

/// One mapped message after soft-takeover resolution, ready to apply. Holds the accepted absolute
/// position so parameter restores between resolving and applying cannot change or reject it.
#[derive(Clone, Debug)]
pub struct ResolvedDispatch {
    binding: usize,
    input: Input,
    absolute: Option<f32>,
    accepted: bool,
    param: Option<ParamId>,
}

impl ResolvedDispatch {
    /// True when the movement was accepted; false for a hidden band gain or a pickup wait.
    pub fn accepted(&self) -> bool {
        self.accepted
    }

    /// The parameter the matched binding targets, if it is a parameter binding.
    pub fn mapped_param(&self) -> Option<ParamId> {
        self.param
    }
}

struct ResolvedBinding {
    accepted: bool,
    absolute: Option<f32>,
    param: Option<ParamId>,
}

impl Binding {
    fn wants_takeover(&self, global: bool) -> bool {
        self.soft_takeover.unwrap_or(global)
    }

    fn resolve(
        &self,
        input: Input,
        params: &ParamStore,
        tracker: Option<&mut SoftTakeoverTracker>,
    ) -> ResolvedBinding {
        let Target::Param { id, law } = self.target else {
            return ResolvedBinding {
                accepted: true,
                absolute: None,
                param: None,
            };
        };
        // In Standard mode band 0 is hidden behind shared LOW (band 1). Its stored value stays
        // for Sound System, so a bound SUB gain control must not touch anything here.
        if let Some((_, 0)) = id.band_gain_slot()
            && params.isolator_mode() == IsolatorMode::Standard
        {
            return ResolvedBinding {
                accepted: false,
                absolute: None,
                param: Some(id),
            };
        }
        if let (Input::Value { value, centre, max }, BindingMode::Absolute) = (input, self.mode)
            && id.spec().kind == ParamKind::Continuous
        {
            let amount = self.absolute_amount(id, law, self.unity, value, centre, max);
            if let Some(tracker) = tracker {
                let current = get_normalized(id, law, self.unity, params);
                let accepted = tracker.filter(self.key(), id, amount, current);
                return ResolvedBinding {
                    accepted: accepted.is_some(),
                    absolute: accepted,
                    param: Some(id),
                };
            }
            return ResolvedBinding {
                accepted: true,
                absolute: Some(amount),
                param: Some(id),
            };
        }
        ResolvedBinding {
            accepted: true,
            absolute: None,
            param: Some(id),
        }
    }

    fn apply(&self, input: Input, absolute: Option<f32>, params: &ParamStore) -> Dispatch {
        let on = input.is_on() != self.invert;
        match self.target {
            Target::Param { id, law } => {
                self.apply_param(id, law, self.unity, input, absolute, params);
                Dispatch::Handled
            }
            Target::Action(action) if action.is_momentary() => Dispatch::ActionHold(action, on),
            Target::Action(action) => match input {
                Input::Value { value, .. } if self.mode == BindingMode::Relative => {
                    match self.relative_step(value).signum() {
                        0 => Dispatch::Handled,
                        direction => Dispatch::Action(directional_action(action, direction)),
                    }
                }
                _ if on => Dispatch::Action(action),
                _ => Dispatch::Handled,
            },
        }
    }

    fn relative_step(&self, value: u16) -> i8 {
        let step = decode_relative(self.encoding.unwrap_or_default(), value as u8);
        if self.invert { -step } else { step }
    }

    fn apply_param(
        &self,
        id: ParamId,
        law: ParamLaw,
        unity: Option<BindingUnity>,
        input: Input,
        absolute: Option<f32>,
        params: &ParamStore,
    ) {
        // In Standard mode band 0 is hidden behind shared LOW (band 1). Its stored value stays
        // for Sound System, so a bound SUB gain control must not touch anything here.
        if let Some((_, 0)) = id.band_gain_slot()
            && params.isolator_mode() == IsolatorMode::Standard
        {
            return;
        }
        let spec = id.spec();
        let on = input.is_on() != self.invert;
        match (input, self.mode) {
            (Input::Note { .. }, BindingMode::Momentary) => set_momentary(id, on, params),
            (Input::Note { .. }, BindingMode::Toggle) => {
                if on {
                    toggle_param(id, spec.kind, spec.variants.len(), params);
                }
            }
            (Input::Value { .. }, BindingMode::Switch) => set_switch(id, on, params),
            (Input::Value { value, .. }, BindingMode::Relative) => {
                let step = self.relative_step(value);
                if spec.kind == ParamKind::Boolean {
                    if step != 0 {
                        set_boolean(id, step > 0, params);
                    }
                } else {
                    let delta = f32::from(step) * self.sensitivity.unwrap_or(1.0) / 64.0;
                    let current = get_normalized(id, law, unity, params);
                    let mut next = (current + delta).clamp(0.0, 1.0);
                    // A step that would jump across 0 dB on a centred gain stops at 0.5.
                    if is_centred_gain(id, unity) && (current - 0.5) * (next - 0.5) < 0.0 {
                        next = 0.5;
                    }
                    set_normalized(id, law, unity, next, params);
                }
            }
            (Input::Value { value, centre, max }, BindingMode::Absolute) => {
                if spec.kind == ParamKind::Boolean {
                    set_boolean(id, on, params);
                    return;
                }
                let amount = absolute
                    .unwrap_or_else(|| self.absolute_amount(id, law, unity, value, centre, max));
                set_normalized(id, law, unity, amount, params);
            }
            _ => {}
        }
    }

    /// Absolute travel shaped by centre split, deadzone, curve and invert.
    fn absolute_amount(
        &self,
        id: ParamId,
        law: ParamLaw,
        unity: Option<BindingUnity>,
        value: u16,
        centre: u16,
        max: u16,
    ) -> f32 {
        // Bipolar controls (crossfader, pitch, colour sweep, trim and knob-curve bands)
        // use CC 64, or 8192 at 14 bits, as physical centre detent: each half of the
        // travel maps to half of the range, so the detent lands on exact 0.0 while both
        // ends still reach exact min/max.
        let amount = if uses_centre_split(id, law, unity) {
            if value <= centre {
                f32::from(value) / (2.0 * f32::from(centre))
            } else {
                0.5 + f32::from(value - centre) / (2.0 * f32::from(max - centre))
            }
        } else {
            f32::from(value) / f32::from(max)
        };
        let centred = shapes_around_centre(id, law, unity);
        self.shape(amount, centred)
    }

    /// Applies invert, deadzone and curve to an absolute position. On `centred` controls the
    /// deadzone and the curve work outwards from the centre, so the centre stays exact.
    fn shape(&self, amount: f32, centred: bool) -> f32 {
        let amount = if self.invert { 1.0 - amount } else { amount };
        if !centred {
            return self
                .curve
                .apply((amount - self.deadzone) / (1.0 - self.deadzone));
        }
        let offset = amount - 0.5;
        let half = ((offset.abs() - self.deadzone) / (0.5 - self.deadzone)).clamp(0.0, 1.0);
        match self.curve {
            BindingCurve::Linear | BindingCurve::SCurve => {
                self.curve.apply(0.5 + 0.5 * half.copysign(offset))
            }
            curve => 0.5 + 0.5 * curve.apply(half).copysign(offset),
        }
    }
}

fn validate_channel(channel: Option<u8>) -> Result<(), String> {
    match channel {
        Some(channel) if !(1..=16).contains(&channel) => {
            Err(format!("invalid MIDI channel {channel}"))
        }
        _ => Ok(()),
    }
}

/// Checks a binding's resolution. Pitch bend is always 14-bit, whatever the file says.
fn validate_resolution(
    kind: BindingKind,
    number: u8,
    mode: BindingMode,
    resolution: BindingResolution,
) -> Result<BindingResolution, String> {
    if kind == BindingKind::PitchBend {
        return Ok(BindingResolution::FourteenBit);
    }
    if resolution == BindingResolution::FourteenBit {
        if kind != BindingKind::Cc || mode == BindingMode::Relative {
            return Err("14-bit resolution needs an absolute CC or pitch bend".to_owned());
        }
        if number >= LSB_OFFSET {
            return Err(format!("14-bit CC must be 0 to 31, not {number}"));
        }
    }
    Ok(resolution)
}

fn mode_is_valid(kind: BindingKind, mode: BindingMode) -> bool {
    match kind {
        BindingKind::Cc => matches!(
            mode,
            BindingMode::Absolute | BindingMode::Relative | BindingMode::Switch
        ),
        BindingKind::Note => matches!(mode, BindingMode::Momentary | BindingMode::Toggle),
        BindingKind::PitchBend => matches!(mode, BindingMode::Absolute | BindingMode::Switch),
    }
}

fn default_law(id: ParamId) -> ParamLaw {
    if ParamId::BAND_GAIN.contains(&id)
        || ParamId::BAND_GAIN_B.contains(&id)
        || ParamId::DECK_FADERS.contains(&id)
        || id == ParamId::MASTER_GAIN
    {
        ParamLaw::Fader
    } else {
        ParamLaw::Curve
    }
}

/// The four EQ knobs of the old Generic 2-Deck Controller: CC 7, 11, 15 and 23 on channel 1
/// or 2 are bands 3, 2, 1 and 0 of deck A or B.
fn is_old_generic_eq(spec: &BindingSpec, deck: usize, band: usize) -> bool {
    const GENERIC_EQ_CC: [u8; 4] = [23, 15, 11, 7];
    spec.kind == BindingKind::Cc
        && spec.channel == Some(deck as u8 + 1)
        && spec.number == GENERIC_EQ_CC[band]
}

/// Trim (`DECK_GAINS`) and knob-curve band gains are centred at 0.5 travel = 0 dB.
fn is_centred_gain(id: ParamId, unity: Option<BindingUnity>) -> bool {
    ParamId::DECK_GAINS.contains(&id)
        || (id.band_gain_slot().is_some() && unity == Some(BindingUnity::Centre))
}

fn uses_centre_split(id: ParamId, law: ParamLaw, unity: Option<BindingUnity>) -> bool {
    let spec = id.spec();
    is_centred_gain(id, unity) || (law == ParamLaw::Curve && spec.min < 0.0 && spec.max > 0.0)
}

fn shapes_around_centre(id: ParamId, law: ParamLaw, unity: Option<BindingUnity>) -> bool {
    let spec = id.spec();
    is_centred_gain(id, unity)
        || (law == ParamLaw::Curve && spec.min < 0.0 && spec.min == -spec.max)
}

/// `(deck, band)` when `id` is a latched band kill.
fn band_kill_slot(id: ParamId) -> Option<(usize, usize)> {
    ParamId::BAND_KILLS
        .iter()
        .enumerate()
        .find_map(|(deck, kills)| {
            kills
                .iter()
                .position(|&kill| kill == id)
                .map(|band| (deck, band))
        })
}

fn momentary_param(id: ParamId) -> bool {
    ParamId::BAND_KILL_MOMENTARY.contains(&id)
        || ParamId::BAND_KILL_MOMENTARY_B.contains(&id)
        || ParamId::DECK_NUDGES.contains(&id)
        || id == ParamId::SIREN_TRIGGER
        || id == ParamId::ECHO_PUNCH
        || id == ParamId::REVERB_PUNCH
}

fn get_normalized(
    id: ParamId,
    law: ParamLaw,
    unity: Option<BindingUnity>,
    params: &ParamStore,
) -> f32 {
    if ParamId::DECK_GAINS.contains(&id) {
        return id.spec().normalize(params.get(id));
    }
    if ParamId::DECK_FADERS.contains(&id) {
        return channel_fader_from_db(params.get(id));
    }
    if let Some((deck, band)) = id.band_gain_slot() {
        // Pickup and relative steps compare what plays, not a stored boost above the cap or a
        // hidden SUB value in Standard mode.
        let db = params.effective_band_db(deck, band);
        let cap = params.isolator_mode().cap_db();
        if unity == Some(BindingUnity::Centre) {
            return band_knob_from_db(db, cap);
        }
        return match law {
            ParamLaw::Fader => band_fader_from_db(db, cap),
            ParamLaw::Curve => id.spec().normalize(db),
        };
    }
    match law {
        ParamLaw::Fader => gain_db_to_fader(params.get(id)),
        ParamLaw::Curve => id.spec().normalize(params.get(id)),
    }
}

fn set_normalized(
    id: ParamId,
    law: ParamLaw,
    unity: Option<BindingUnity>,
    amount: f32,
    params: &ParamStore,
) {
    let amount = amount.clamp(0.0, 1.0);
    let value = if ParamId::DECK_GAINS.contains(&id) {
        id.spec().denormalize(amount)
    } else if ParamId::DECK_FADERS.contains(&id) {
        channel_fader_to_db(amount)
    } else if id.band_gain_slot().is_some() {
        let cap = params.isolator_mode().cap_db();
        if unity == Some(BindingUnity::Centre) {
            band_knob_to_db(amount, cap)
        } else {
            match law {
                ParamLaw::Fader => band_fader_to_db(amount, cap),
                ParamLaw::Curve => id.spec().denormalize(amount),
            }
        }
    } else {
        match law {
            ParamLaw::Fader => gain_db_from_fader(amount),
            ParamLaw::Curve => id.spec().denormalize(amount),
        }
    };
    params.set(id, value);
}

/// Sets a boolean. Turning a latched band kill off clears every latch linked to it in the
/// current mode, so a hidden latch in Standard cannot keep LOW silent.
fn set_boolean(id: ParamId, on: bool, params: &ParamStore) {
    if let Some((deck, band)) = band_kill_slot(id)
        && !on
    {
        params.set_bool(id, false);
        let ids = ParamId::BAND_KILLS[deck];
        for &linked in params.isolator_mode().linked_bands(band) {
            params.set_bool(ids[linked], false);
        }
        return;
    }
    params.set_bool(id, on);
}

fn set_switch(id: ParamId, on: bool, params: &ParamStore) {
    let spec = id.spec();
    match spec.kind {
        ParamKind::Boolean => set_boolean(id, on, params),
        ParamKind::Choice => params.set(id, if on { 1.0 } else { 0.0 }),
        ParamKind::Continuous => params.set(id, if on { spec.max } else { spec.min }),
    }
}

fn set_momentary(id: ParamId, on: bool, params: &ParamStore) {
    let spec = id.spec();
    match spec.kind {
        ParamKind::Boolean => params.set_bool(id, on),
        ParamKind::Choice | ParamKind::Continuous => {
            if on {
                params.set(id, spec.max);
            } else {
                params.set(id, spec.default);
            }
        }
    }
}

fn toggle_param(id: ParamId, kind: ParamKind, variants: usize, params: &ParamStore) {
    match kind {
        ParamKind::Boolean => {
            if let Some((deck, band)) = band_kill_slot(id) {
                params.toggle_band_kill(deck, band);
            } else {
                params.set_bool(id, !params.get_bool(id));
            }
        }
        ParamKind::Choice if variants > 0 => {
            params.set(id, ((params.get_choice(id) + 1) % variants) as f32);
        }
        ParamKind::Choice => {}
        ParamKind::Continuous => {
            let spec = id.spec();
            let midpoint = (spec.min + spec.max) * 0.5;
            params.set(
                id,
                if params.get(id) > midpoint {
                    spec.min
                } else {
                    spec.max
                },
            );
        }
    }
}

fn directional_action(action: MidiAction, direction: i8) -> MidiAction {
    match action {
        MidiAction::CrateNext | MidiAction::CratePrev => {
            if direction > 0 {
                MidiAction::CrateNext
            } else {
                MidiAction::CratePrev
            }
        }
        other => other,
    }
}

pub(crate) fn param_spec(
    kind: BindingKind,
    number: u8,
    mode: BindingMode,
    id: ParamId,
) -> BindingSpec {
    BindingSpec {
        param: Some(id.key()),
        law: (kind != BindingKind::Note).then(|| default_law(id)),
        ..BindingSpec::new(kind, number, mode)
    }
}

fn cc_spec(number: u8, mode: BindingMode, param: ParamId, law: ParamLaw) -> BindingSpec {
    BindingSpec {
        law: Some(law),
        ..param_spec(BindingKind::Cc, number, mode, param)
    }
}

fn note_spec(number: u8, mode: BindingMode, param: ParamId) -> BindingSpec {
    param_spec(BindingKind::Note, number, mode, param)
}

pub(crate) fn action_spec(number: u8, action: MidiAction) -> BindingSpec {
    BindingSpec {
        action: Some(action),
        ..BindingSpec::new(BindingKind::Note, number, BindingMode::Toggle)
    }
}

/// A button light: full on while `source` is active, otherwise off.
pub(crate) fn note_led(channel: u8, number: u8, source: LedStateSource) -> LedRule {
    LedRule {
        channel,
        kind: LedMessageKind::Note,
        number,
        source,
        on_value: 127,
        off_value: 0,
        invert: false,
    }
}

pub(crate) fn akai_profile() -> MappingProfile {
    use BindingMode::{Absolute, Momentary, Switch, Toggle};
    use ParamLaw::{Curve, Fader};

    let mut bindings = vec![
        cc_spec(1, Absolute, ParamId::CROSSFADER, Curve),
        cc_spec(2, Absolute, ParamId::DECK_B_FADER, Fader),
        cc_spec(3, Absolute, ParamId::DECK_B_PITCH, Curve),
        // 8-fader layout: 1-4 Deck A bands, 5-8 Deck B bands, 9 Master.
        cc_spec(19, Absolute, ParamId::BAND_GAIN[0], Fader),
        cc_spec(23, Absolute, ParamId::BAND_GAIN[1], Fader),
        cc_spec(27, Absolute, ParamId::BAND_GAIN[2], Fader),
        cc_spec(31, Absolute, ParamId::BAND_GAIN[3], Fader),
        cc_spec(35, Absolute, ParamId::BAND_GAIN_B[0], Fader),
        cc_spec(39, Absolute, ParamId::BAND_GAIN_B[1], Fader),
        cc_spec(43, Absolute, ParamId::BAND_GAIN_B[2], Fader),
        cc_spec(47, Absolute, ParamId::BAND_GAIN_B[3], Fader),
        cc_spec(51, Absolute, ParamId::MASTER_GAIN, Fader),
        cc_spec(62, Absolute, ParamId::MASTER_GAIN, Fader),
        cc_spec(52, Absolute, ParamId::MASTER_GAIN, Fader),
        cc_spec(44, Absolute, ParamId::ECHO_SEND, Curve),
        cc_spec(45, Absolute, ParamId::REVERB_SEND, Curve),
        cc_spec(16, Absolute, ParamId::DECK_A_ECHO_SEND, Curve),
        cc_spec(20, Absolute, ParamId::DECK_A_REVERB_SEND, Curve),
        cc_spec(24, Absolute, ParamId::DECK_B_ECHO_SEND, Curve),
        cc_spec(28, Absolute, ParamId::DECK_B_REVERB_SEND, Curve),
        cc_spec(17, Absolute, ParamId::ECHO_TIME_MS, Curve),
        cc_spec(21, Absolute, ParamId::ECHO_FEEDBACK, Curve),
        cc_spec(25, Absolute, ParamId::ECHO_TONE, Curve),
        cc_spec(29, Absolute, ParamId::ECHO_RETURN, Curve),
        cc_spec(48, Absolute, ParamId::ECHO_MODULATION, Curve),
        cc_spec(34, Absolute, ParamId::REVERB_DECAY, Curve),
        cc_spec(38, Absolute, ParamId::REVERB_DAMPING, Curve),
        cc_spec(55, Absolute, ParamId::REVERB_RETURN, Curve),
        cc_spec(59, Absolute, ParamId::FILTER_CUTOFF_HZ, Curve),
        cc_spec(18, Absolute, ParamId::FILTER_RESONANCE, Curve),
        cc_spec(56, Switch, ParamId::FILTER_ENABLED, Curve),
        cc_spec(22, Absolute, ParamId::SIREN_PITCH_HZ, Curve),
        cc_spec(26, Absolute, ParamId::SIREN_RATE_HZ, Curve),
        cc_spec(30, Absolute, ParamId::SIREN_DEPTH, Curve),
        cc_spec(60, Switch, ParamId::SIREN_TRIGGER, Curve),
        note_spec(1, Toggle, ParamId::BAND_KILL[0]),
        note_spec(4, Toggle, ParamId::BAND_KILL[1]),
        note_spec(7, Toggle, ParamId::BAND_KILL[2]),
        note_spec(10, Toggle, ParamId::BAND_KILL[3]),
        note_spec(13, Momentary, ParamId::BAND_KILL_MOMENTARY[0]),
        note_spec(16, Momentary, ParamId::BAND_KILL_MOMENTARY[1]),
        note_spec(19, Momentary, ParamId::BAND_KILL_MOMENTARY[2]),
        note_spec(22, Momentary, ParamId::BAND_KILL_MOMENTARY[3]),
        note_spec(2, Toggle, ParamId::FILTER_ENABLED),
        note_spec(8, Toggle, ParamId::DECK_LOOP),
        note_spec(11, Momentary, ParamId::SIREN_TRIGGER),
        note_spec(27, Momentary, ParamId::SIREN_TRIGGER),
        note_spec(29, Momentary, ParamId::ECHO_PUNCH),
        note_spec(30, Momentary, ParamId::REVERB_PUNCH),
        action_spec(3, MidiAction::TriggerPad(0)),
        action_spec(6, MidiAction::TriggerPad(1)),
        action_spec(9, MidiAction::TriggerPad(2)),
        action_spec(12, MidiAction::TriggerPad(3)),
        action_spec(15, MidiAction::TriggerPad(4)),
        action_spec(18, MidiAction::TriggerPad(5)),
        action_spec(21, MidiAction::TriggerPad(6)),
        action_spec(24, MidiAction::TriggerPad(7)),
        action_spec(25, MidiAction::PlayPause),
        action_spec(26, MidiAction::ToggleRecord),
        action_spec(28, MidiAction::TapTempo),
        action_spec(5, MidiAction::CycleFilterMode),
        action_spec(31, MidiAction::CratePrev),
        action_spec(32, MidiAction::CrateNext),
        action_spec(33, MidiAction::CrateLoadSelected),
        action_spec(34, MidiAction::CrateToggle),
        note_spec(35, Momentary, ParamId::DECK_A_NUDGE),
        note_spec(36, Momentary, ParamId::DECK_B_NUDGE),
        note_spec(37, Toggle, ParamId::DECK_A_CUE),
        note_spec(38, Toggle, ParamId::DECK_B_CUE),
        action_spec(39, MidiAction::DeckPlayPause(1)),
        action_spec(40, MidiAction::DeckCue(1)),
        action_spec(41, MidiAction::DeckARewind),
        action_spec(42, MidiAction::DeckBRewind),
        // Note 14 is the first free note in the built-in map; bind it to Global Stop / Panic.
        action_spec(14, MidiAction::GlobalStop),
        // Pads 9-16 use the unused note numbers above the rewind buttons.
        action_spec(43, MidiAction::TriggerPad(8)),
        action_spec(44, MidiAction::TriggerPad(9)),
        action_spec(45, MidiAction::TriggerPad(10)),
        action_spec(46, MidiAction::TriggerPad(11)),
        action_spec(47, MidiAction::TriggerPad(12)),
        action_spec(48, MidiAction::TriggerPad(13)),
        action_spec(49, MidiAction::TriggerPad(14)),
        action_spec(50, MidiAction::TriggerPad(15)),
    ];

    // Keep the table deterministic for JSON round-trips and tests.
    bindings.sort_by_key(|binding| (binding.kind as u8, binding.number, binding.mode as u8));

    MappingProfile {
        schema_version: MAPPING_SCHEMA_VERSION,
        name: "8-Fader Console".to_owned(),
        description: Some("Eight-fader mixer such as the Akai MIDI Mix.".to_owned()),
        bindings,
        // The bindings listen on all channels, but a light needs one. The MIDI Mix uses 1.
        leds: vec![
            note_led(1, 25, LedStateSource::DeckPlay(0)),
            note_led(1, 26, LedStateSource::Recording),
            note_led(1, 2, LedStateSource::FilterEnabled),
            note_led(1, 8, LedStateSource::DeckLoop(0)),
            note_led(1, 37, LedStateSource::DeckHeadphoneCue(0)),
            note_led(1, 38, LedStateSource::DeckHeadphoneCue(1)),
            note_led(1, 39, LedStateSource::DeckPlay(1)),
        ],
        deck_gain_role: Some(DeckGainRole::Trim),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ten parameters appended for SLKTR 0.1.0, indices 139–148.
    const PHASE5_PARAMS: [ParamId; 10] = [
        ParamId::COLOR_FILTER_ENABLED,
        ParamId::COLOR_FILTER_SWEEP,
        ParamId::COLOR_FILTER_RESONANCE,
        ParamId::BUS_GLUE_ENABLED,
        ParamId::BUS_GLUE_THRESHOLD_DB,
        ParamId::BUS_GLUE_MIX,
        ParamId::DECK_A_FX_ENABLED,
        ParamId::DECK_B_FX_ENABLED,
        ParamId::PHONES_LEVEL,
        ParamId::SIREN_LFO_SHAPE,
    ];

    const MIC_AND_FX_RACK_PARAMS: [ParamId; 14] = [
        ParamId::MIC_ENABLED,
        ParamId::MIC_GAIN_DB,
        ParamId::MIC_HPF_HZ,
        ParamId::MIC_MUTE,
        ParamId::MIC_TALKOVER_ENABLED,
        ParamId::MIC_ECHO_SEND,
        ParamId::MIC_REVERB_SEND,
        ParamId::ECHO_PING_PONG,
        ParamId::ECHO_SATURATION,
        ParamId::ECHO_TO_REVERB_SEND,
        ParamId::REVERB_PRE_DELAY_MS,
        ParamId::FX_RETURN_HPF_HZ,
        ParamId::FX_RETURN_LEVEL,
        ParamId::FX_RETURN_KILL,
    ];

    /// Saves the table as JSON and loads it back, as closing and reopening the app does.
    fn reloaded(table: &MappingTable) -> MappingTable {
        let json = serde_json::to_string(&table.to_profile("saved")).unwrap();
        let profile: MappingProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(profile.schema_version, MAPPING_SCHEMA_VERSION);
        MappingTable::from_profile(&profile).unwrap()
    }

    fn cc(number: u8, value: u8) -> MidiEvent {
        MidiEvent::Control {
            channel: 1,
            controller: number,
            value,
        }
    }

    fn note(number: u8, velocity: u8) -> MidiEvent {
        MidiEvent::Note {
            channel: 1,
            note: number,
            velocity,
        }
    }

    #[test]
    fn builtin_map_buttons_and_encoders_drive_controls() {
        {
            // Builtin map drives each control and nothing else.
            let table = MappingTable::builtin();
            // Sends one message to a fresh console and checks every parameter afterwards.
            let check = |params: &ParamStore, event, id: ParamId, expected: f32| {
                let before = params.snapshot();
                assert_eq!(table.dispatch(event, params), Dispatch::Handled);
                for (other, value) in before {
                    let expected = if other == id { expected } else { value };
                    assert!(
                        (params.get(other) - expected).abs() < 1.0e-5,
                        "{event:?}: {} is {}, expected {expected}",
                        other.name(),
                        params.get(other)
                    );
                }
            };

            for (controller, id, low, high) in [
                (19, ParamId::BAND_GAIN[0], -60.0, 12.0),
                (23, ParamId::BAND_GAIN[1], -60.0, 12.0),
                (27, ParamId::BAND_GAIN[2], -60.0, 12.0),
                (31, ParamId::BAND_GAIN[3], -60.0, 12.0),
                (35, ParamId::BAND_GAIN_B[0], -60.0, 12.0),
                (39, ParamId::BAND_GAIN_B[1], -60.0, 12.0),
                (43, ParamId::BAND_GAIN_B[2], -60.0, 12.0),
                (47, ParamId::BAND_GAIN_B[3], -60.0, 12.0),
                (51, ParamId::MASTER_GAIN, -60.0, 12.0),
                (2, ParamId::DECK_B_FADER, -60.0, 0.0),
                (1, ParamId::CROSSFADER, -1.0, 1.0),
            ] {
                let params = ParamStore::new();
                check(&params, cc(controller, 127), id, high);
                check(&params, cc(controller, 0), id, low);
            }

            for (number, id, held) in [
                (13, ParamId::BAND_KILL_MOMENTARY[0], 1.0),
                (11, ParamId::SIREN_TRIGGER, 1.0),
                (29, ParamId::ECHO_PUNCH, 1.0),
                (30, ParamId::REVERB_PUNCH, 1.0),
                (35, ParamId::DECK_A_NUDGE, 3.5),
                (36, ParamId::DECK_B_NUDGE, 3.5),
            ] {
                let params = ParamStore::new();
                check(&params, note(number, 127), id, held);
                check(&params, note(number, 0), id, 0.0);
            }

            for (number, id) in [
                (1, ParamId::BAND_KILL[0]),
                (37, ParamId::DECK_A_CUE),
                (38, ParamId::DECK_B_CUE),
            ] {
                let params = ParamStore::new();
                check(&params, note(number, 127), id, 1.0);
                check(&params, note(number, 0), id, 1.0);
                check(&params, note(number, 127), id, 0.0);
            }

            let buttons = [
                (3, MidiAction::TriggerPad(0)),
                (14, MidiAction::GlobalStop),
                (25, MidiAction::PlayPause),
                (31, MidiAction::CratePrev),
                (32, MidiAction::CrateNext),
                (33, MidiAction::CrateLoadSelected),
                (34, MidiAction::CrateToggle),
                (39, MidiAction::DeckPlayPause(1)),
                (40, MidiAction::DeckCue(1)),
                (41, MidiAction::DeckARewind),
                (42, MidiAction::DeckBRewind),
            ];
            let second_pad_row = (43..=50).zip((8..=15).map(MidiAction::TriggerPad));
            let params = ParamStore::new();
            for (number, action) in buttons.into_iter().chain(second_pad_row) {
                assert_eq!(
                    table.dispatch(note(number, 127), &params),
                    Dispatch::Action(action),
                    "note {number}"
                );
                assert_eq!(
                    table.dispatch(note(number, 0), &params),
                    Dispatch::Handled,
                    "note {number} release"
                );
            }
        }
        {
            // Relative encoders move parameters toggles and the crate cursor.
            let profile = MappingProfile {
                name: "test".to_owned(),
                bindings: vec![cc_spec(
                    99,
                    BindingMode::Relative,
                    ParamId::MASTER_GAIN,
                    ParamLaw::Fader,
                )],
                ..MappingProfile::default()
            };
            let table = MappingTable::from_profile(&profile).unwrap();
            let params = ParamStore::new();
            params.set(ParamId::MASTER_GAIN, 0.0);
            table.dispatch(cc(99, 1), &params);
            assert!(params.get(ParamId::MASTER_GAIN) > 0.0);
            let up = params.get(ParamId::MASTER_GAIN);
            table.dispatch(cc(99, 127), &params);
            assert!(params.get(ParamId::MASTER_GAIN) < up);

            let bindings = PHASE5_PARAMS
                .into_iter()
                .enumerate()
                .map(|(offset, id)| {
                    cc_spec(
                        90 + offset as u8,
                        BindingMode::Relative,
                        id,
                        ParamLaw::Curve,
                    )
                })
                .collect();
            let profile = MappingProfile {
                name: "phase5-encoders".to_owned(),
                bindings,
                ..MappingProfile::default()
            };
            let table = MappingTable::from_profile(&profile).unwrap();
            let params = ParamStore::new();

            for (offset, id) in PHASE5_PARAMS.into_iter().enumerate() {
                let number = 90 + offset as u8;
                let spec = id.spec();
                if spec.kind == ParamKind::Boolean {
                    params.set_bool(id, false);
                    table.dispatch(cc(number, 1), &params);
                    assert!(params.get_bool(id), "{} encoder up was not ON", id.name());
                    table.dispatch(cc(number, 127), &params);
                    assert!(
                        !params.get_bool(id),
                        "{} encoder down was not OFF",
                        id.name()
                    );
                } else {
                    params.set(id, spec.denormalize(0.5));
                    let before = params.get(id);
                    let up_delta = if spec.kind == ParamKind::Choice {
                        10
                    } else {
                        1
                    };
                    table.dispatch(cc(number, up_delta), &params);
                    let up = params.get(id);
                    assert!(up > before, "{} encoder up did not rise", id.name());
                    let down_delta = if spec.kind == ParamKind::Choice {
                        118
                    } else {
                        127
                    };
                    table.dispatch(cc(number, down_delta), &params);
                    assert!(
                        params.get(id) < up,
                        "{} encoder down did not fall",
                        id.name()
                    );
                }
            }

            let crate_encoder = table_of(BindingSpec {
                action: Some(MidiAction::CrateNext),
                ..BindingSpec::new(BindingKind::Cc, 99, BindingMode::Relative)
            });
            for (value, expected) in [
                (1, Dispatch::Action(MidiAction::CrateNext)),
                (127, Dispatch::Action(MidiAction::CratePrev)),
                (64, Dispatch::Handled),
            ] {
                assert_eq!(crate_encoder.dispatch(cc(99, value), &params), expected);
            }
        }
        {
            // Relative encodings decode and scale with sensitivity.
            use RelativeEncoding::{BinaryOffset, SignMagnitude, TwosComplement};
            for (encoding, value, step) in [
                (TwosComplement, 0, 0),
                (TwosComplement, 1, 1),
                (TwosComplement, 63, 63),
                (TwosComplement, 64, 0),
                (TwosComplement, 65, -63),
                (TwosComplement, 127, -1),
                (BinaryOffset, 0, -64),
                (BinaryOffset, 63, -1),
                (BinaryOffset, 64, 0),
                (BinaryOffset, 65, 1),
                (BinaryOffset, 127, 63),
                (SignMagnitude, 0, 0),
                (SignMagnitude, 1, 1),
                (SignMagnitude, 63, 63),
                (SignMagnitude, 64, 0),
                (SignMagnitude, 65, -1),
                (SignMagnitude, 127, -63),
            ] {
                assert_eq!(
                    decode_relative(encoding, value),
                    step,
                    "{encoding:?} {value}"
                );
            }

            // The last sensitivity is out of range and clamps to 8.
            for (sensitivity, factor) in [(None, 1.0), (Some(0.5), 0.5), (Some(99.0), 8.0)] {
                for (encoding, down) in [
                    (TwosComplement, 126),
                    (BinaryOffset, 62),
                    (SignMagnitude, 66),
                ] {
                    let table = table_of(BindingSpec {
                        encoding: Some(encoding),
                        sensitivity,
                        ..cc_spec(
                            9,
                            BindingMode::Relative,
                            ParamId::ECHO_SEND,
                            ParamLaw::Curve,
                        )
                    });
                    let params = ParamStore::new();
                    params.set(ParamId::ECHO_SEND, 0.5);
                    table.dispatch(cc(9, down), &params);
                    let expected = 0.5 - 2.0 * factor / 64.0;
                    assert!((params.get(ParamId::ECHO_SEND) - expected).abs() < 1.0e-5);
                }
            }
        }
    }

    #[test]
    fn learned_bindings_dispatch_persist_and_clear() {
        {
            // Learn bindings dispatch clear and replace duplicate messages.
            let mut table = MappingTable::builtin();
            let params = ParamStore::new();
            table.learn_binding(ParamId::MASTER_GAIN, cc(99, 0));
            table.dispatch(cc(99, 127), &params);
            assert!((params.get(ParamId::MASTER_GAIN) - 12.0).abs() < 1.0e-5);
            table.clear_param(ParamId::MASTER_GAIN);
            assert_eq!(table.dispatch(cc(99, 127), &params), Dispatch::Unhandled);

            let mut table = MappingTable::builtin();
            table.learn_binding(ParamId::SIREN_TRIGGER, note(40, 127));
            table.dispatch(note(40, 127), &params);
            assert!(params.get_bool(ParamId::SIREN_TRIGGER));
            table.dispatch(note(40, 0), &params);
            assert!(!params.get_bool(ParamId::SIREN_TRIGGER));

            let mut table = MappingTable::builtin();
            let params = ParamStore::new();
            table.learn_binding(ParamId::MASTER_GAIN, cc(99, 0));
            table.learn_binding(ParamId::ECHO_FEEDBACK, cc(99, 0));
            table.dispatch(cc(99, 127), &params);
            assert!(
                (params.get(ParamId::ECHO_FEEDBACK) - 1.05).abs() < 1.0e-5,
                "duplicate message should replace the previous target"
            );
            assert_eq!(params.get(ParamId::MASTER_GAIN), 0.0);

            let mut learn = LearnSession::new();
            assert!(!learn.arm(ParamId::MASTER_GAIN));
            learn.toggle();
            assert!(learn.arm(ParamId::MASTER_GAIN));
            assert_eq!(
                learn.armed(),
                Some(LearnTarget::Param(ParamId::MASTER_GAIN))
            );
            assert!(learn.is_selected(ParamId::MASTER_GAIN));
            learn.confirm(cc(21, 127), true);
            assert_eq!(learn.armed(), None);
            assert!(learn.is_selected(ParamId::MASTER_GAIN));
            assert_eq!(
                learn.confirmation(),
                Some((
                    MidiEvent::Control {
                        channel: 1,
                        controller: 21,
                        value: 127
                    },
                    true
                ))
            );
            learn.clear_armed();
            assert_eq!(learn.armed(), None);
            assert_eq!(learn.confirmation(), None);
            assert!(!learn.is_selected(ParamId::MASTER_GAIN));
            learn.exit();
            assert!(!learn.active());
        }
        {
            // Learned parameters cover their range and survive a save.
            let targets = || {
                (70..).zip(
                    PHASE5_PARAMS
                        .into_iter()
                        .chain(MIC_AND_FX_RACK_PARAMS)
                        .collect::<Vec<_>>(),
                )
            };
            let mut table = MappingTable::builtin();
            let mut learn = LearnSession::new();
            learn.toggle();
            for (number, id) in targets() {
                assert!(learn.arm(id), "{} must be learnable", id.name());
                table.learn_binding(id, cc(number, 0));
            }

            for table in [&table, &reloaded(&table)] {
                let params = ParamStore::new();
                for (number, id) in targets() {
                    let spec = id.spec();
                    for (value, expected) in [(127, spec.max), (0, spec.min)] {
                        assert_eq!(
                            table.dispatch(cc(number, value), &params),
                            Dispatch::Handled
                        );
                        assert!(
                            (params.get(id) - expected).abs() < 1.0e-4,
                            "{} at CC value {value}: {}",
                            id.name(),
                            params.get(id)
                        );
                    }
                }
                // Bindings that were not learned survive the save too.
                assert_eq!(
                    table.dispatch(note(3, 127), &params),
                    Dispatch::Action(MidiAction::TriggerPad(0))
                );
            }

            // A file from a newer version may name a parameter that does not exist here.
            let mut profile = table.to_profile("future");
            profile.bindings.push(BindingSpec {
                param: Some("future_parameter".into()),
                ..BindingSpec::new(BindingKind::Cc, 120, BindingMode::Absolute)
            });
            let table = MappingTable::from_profile(&profile).unwrap();
            assert_eq!(
                table.dispatch(cc(120, 127), &ParamStore::new()),
                Dispatch::Unhandled
            );
        }
        {
            // Learned notes toggle switches and step choices.
            let mut table = MappingTable::builtin();
            let params = ParamStore::new();
            for (number, id) in (80..).zip(PHASE5_PARAMS) {
                // A press steps to the next value and wraps. A release changes nothing.
                let steps = match id.spec().kind {
                    ParamKind::Boolean => 2,
                    ParamKind::Choice => id.spec().variants.len(),
                    ParamKind::Continuous => continue,
                };
                table.learn_binding(id, note(number, 127));
                params.set(id, 0.0);
                for step in 1..=steps {
                    table.dispatch(note(number, 127), &params);
                    table.dispatch(note(number, 0), &params);
                    assert_eq!(
                        params.get_choice(id),
                        step % steps,
                        "{} after press {step}",
                        id.name()
                    );
                }
            }
        }
        {
            // Learned actions dispatch hold survive a save and clear.
            let params = ParamStore::new();
            for (action, momentary) in [
                (MidiAction::DeckFxHold(0), true),
                (MidiAction::DeckFxHold(1), true),
                (MidiAction::MicPtt, true),
                (MidiAction::HotCue { deck: 1, slot: 3 }, false),
                (MidiAction::HotCue { deck: 0, slot: 2 }, false),
                (MidiAction::GlobalStop, false),
                (MidiAction::DeckARewind, false),
                (MidiAction::DeckBRewind, false),
            ] {
                let mut learn = LearnSession::new();
                learn.toggle();
                assert!(learn.arm_action(action));
                assert_eq!(learn.armed(), Some(LearnTarget::Action(action)));

                for message in [note as fn(u8, u8) -> MidiEvent, cc] {
                    let mut table = MappingTable::builtin();
                    table.clear_action(action);
                    table.learn_action_binding(action, message(101, 127));
                    for table in [&table, &reloaded(&table)] {
                        let (press, release) = if momentary {
                            (
                                Dispatch::ActionHold(action, true),
                                Dispatch::ActionHold(action, false),
                            )
                        } else {
                            (Dispatch::Action(action), Dispatch::Handled)
                        };
                        assert_eq!(table.dispatch(message(101, 127), &params), press);
                        assert_eq!(table.dispatch(message(101, 0), &params), release);
                    }
                    table.clear_action(action);
                    assert_eq!(
                        table.dispatch(message(101, 127), &params),
                        Dispatch::Unhandled,
                        "{action:?}"
                    );
                }
            }

            // Clearing also removes the built-in button, and the saved name must not change.
            let mut table = MappingTable::builtin();
            table.clear_action(MidiAction::DeckARewind);
            assert_eq!(table.dispatch(note(41, 127), &params), Dispatch::Unhandled);
            let json = serde_json::to_string(&table.to_profile("names")).unwrap();
            assert!(json.contains("\"global_stop\""), "{json}");
        }
        {
            // Learning two decks survives save and replaces legacy omni.
            let legacy: MappingProfile = serde_json::from_str(
                r#"{"schema_version":1,"name":"legacy",
            "bindings":[{"kind":"note","number":1,"mode":"toggle","action":"play_pause"}]}"#,
            )
            .unwrap();
            let mut table = MappingTable::from_profile(&legacy).unwrap();
            let params = ParamStore::new();
            let cue = |status| super::super::parse_message(&[status, 1, 127]).unwrap();
            assert_eq!(
                table.dispatch(cue(0x91), &params),
                Dispatch::Action(MidiAction::PlayPause)
            );
            table.learn_action_binding(MidiAction::DeckCue(0), cue(0x90));
            table.learn_action_binding(MidiAction::DeckCue(1), cue(0x91));
            let json = serde_json::to_string(&table.to_profile("dual")).unwrap();
            let restored =
                MappingTable::from_profile(&serde_json::from_str(&json).unwrap()).unwrap();
            assert_eq!(
                restored.dispatch(cue(0x90), &params),
                Dispatch::Action(MidiAction::DeckCue(0))
            );
            assert_eq!(
                restored.dispatch(cue(0x91), &params),
                Dispatch::Action(MidiAction::DeckCue(1))
            );
            assert_eq!(restored.dispatch(cue(0x92), &params), Dispatch::Unhandled);
        }
    }

    #[test]
    fn profiles_round_trip_and_validate_schema() {
        {
            // Mapping profile load validates schema and keeps legacy inserts inert.
            let profile = MappingProfile {
                name: "legacy-inserts".to_owned(),
                bindings: vec![
                    cc_spec(
                        120,
                        BindingMode::Absolute,
                        ParamId::DUB_DRIVE_ENABLED,
                        ParamLaw::Curve,
                    ),
                    cc_spec(
                        121,
                        BindingMode::Absolute,
                        ParamId::TREMOLO_RATE_HZ,
                        ParamLaw::Curve,
                    ),
                ],
                ..MappingProfile::default()
            };
            let table = MappingTable::from_profile(&profile).unwrap();
            let params = ParamStore::new();
            table.dispatch(cc(120, 127), &params);
            assert!(params.get_bool(ParamId::DUB_DRIVE_ENABLED));
            table.dispatch(cc(121, 127), &params);
            assert!((params.get(ParamId::TREMOLO_RATE_HZ) - 18.0).abs() < 1.0e-4);

            let mut learn = LearnSession::new();
            learn.toggle();
            assert!(!learn.arm(ParamId::DUB_DRIVE_ENABLED));
            assert!(!learn.arm(ParamId::TREMOLO_DEPTH));
            assert_eq!(learn.armed(), None);
            assert!(learn.arm(ParamId::COLOR_FILTER_SWEEP));

            let builtin = MappingTable::builtin();
            assert!(
                builtin
                    .bindings()
                    .iter()
                    .all(|binding| match &binding.target {
                        Target::Param { id, .. } => id.is_midi_learnable(),
                        Target::Action(_) => true,
                    })
            );

            let mut profile = akai_profile();
            profile.schema_version = MAPPING_SCHEMA_VERSION + 1;
            assert!(
                MappingTable::from_profile(&profile).is_err(),
                "future schema version should be rejected"
            );
            profile.schema_version = 0;
            assert!(
                MappingTable::from_profile(&profile).is_err(),
                "zero schema version should be rejected"
            );
        }
        {
            // Canonical targets round trip.
            let mut keys = [
                "param:deck_a_pitch",
                "param:deck_b_pitch",
                "param:sub_gain",
                "action:play_pause",
                "action:deck_a_rewind",
                "action:deck_b_rewind",
                "action:toggle_record",
                "action:add_marker",
                "action:tap_tempo",
                "action:trigger_pad:1",
                "action:trigger_pad:16",
                "action:cycle_filter_mode",
                "action:crate_prev",
                "action:crate_next",
                "action:crate_load_selected",
                "action:crate_toggle",
                "action:global_stop",
                "action:mic_ptt",
            ]
            .map(str::to_owned)
            .to_vec();
            for deck in ["a", "b"] {
                for name in [
                    "deck_play_pause:?",
                    "deck_cue:?",
                    "deck_fx_hold:?",
                    "hot_cue:?:1",
                    "hot_cue:?:4",
                    "dvs_mode:?:int",
                    "dvs_mode:?:abs",
                    "dvs_mode:?:rel",
                    "dvs_mode:?:thru",
                ] {
                    keys.push(format!("action:{}", name.replace('?', deck)));
                }
            }
            for key in keys {
                let target = LearnTarget::parse_canonical(&key).unwrap();
                assert_eq!(target.canonical_key(), key);
            }
            for id in ParamId::all() {
                let target = LearnTarget::Param(id);
                assert_eq!(
                    LearnTarget::parse_canonical(&target.canonical_key()),
                    Ok(target)
                );
            }
            assert_eq!(
                LearnTarget::parse_canonical("param:deck_a_sub_gain"),
                Ok(LearnTarget::Param(ParamId::BAND_GAIN[0]))
            );
            assert_eq!(
                LearnTarget::parse_canonical("action:dvs_mode:a:rel"),
                Ok(LearnTarget::Action(MidiAction::DeckDvsMode {
                    deck: 0,
                    mode: DvsMode::Rel
                }))
            );
            for bad in [
                "",
                "deck_pitch",
                "param:nope",
                "action:nope",
                "action:trigger_pad:0",
                "action:trigger_pad:17",
                "action:hot_cue:a:5",
                "action:hot_cue:c:1",
                "action:deck_cue",
                "action:dvs_mode:a:vinyl",
                "action:play_pause:a",
            ] {
                assert!(LearnTarget::parse_canonical(bad).is_err(), "{bad:?}");
            }
        }
        {
            // V2 files load with defaults and v3 fields survive a round trip.
            let v2: MappingProfile = serde_json::from_str(
            r#"{"schema_version":2,"name":"old","bindings":[
                {"channel":2,"kind":"cc","number":3,"mode":"absolute","param":"deck_b_pitch","law":"curve"}]}"#,
        )
        .unwrap();
            let table = MappingTable::from_profile(&v2).unwrap();
            let binding = &table.bindings()[0];
            assert_eq!(binding.resolution, BindingResolution::SevenBit);
            assert_eq!((binding.deadzone, binding.invert), (0.0, false));
            assert_eq!(binding.soft_takeover, None);
            assert!(table.leds().is_empty());

            let v3: MappingProfile = serde_json::from_str(
            r#"{"schema_version":3,"name":"new","bindings":[
                {"kind":"cc","number":3,"mode":"absolute","param":"deck_a_pitch","resolution":"14bit",
                 "curve":"s_curve","deadzone":0.9,"invert":true,"soft_takeover":true},
                {"kind":"cc","number":99,"mode":"relative","param":"echo_send",
                 "encoding":"sign_magnitude","sensitivity":2.0},
                {"kind":"note","number":4,"mode":"toggle",
                 "action":{"deck_dvs_mode":{"deck":1,"mode":"thru"}}}],
              "leds":[{"channel":1,"kind":"note","number":4,
                 "source":{"deck_dvs_mode":{"deck":1,"mode":"thru"}},
                 "on_value":127,"off_value":0,"invert":false}]}"#,
        )
        .unwrap();
            let saved = MappingTable::from_profile(&v3).unwrap().to_profile("new");
            let saved: MappingProfile =
                serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
            let table = MappingTable::from_profile(&saved).unwrap();
            let pitch = &table.bindings()[0];
            assert_eq!(pitch.target(), ParamId::DECK_A_PITCH.into());
            assert_eq!(pitch.resolution, BindingResolution::FourteenBit);
            assert_eq!(pitch.curve, BindingCurve::SCurve);
            assert_eq!((pitch.deadzone, pitch.invert), (0.25, true));
            assert_eq!(pitch.soft_takeover, Some(true));
            let encoder = &table.bindings()[1];
            assert_eq!(encoder.encoding, Some(RelativeEncoding::SignMagnitude));
            assert_eq!(encoder.sensitivity, Some(2.0));
            assert_eq!(table.leds().len(), 1);

            let mut bad = saved;
            bad.leds[0].channel = 17;
            assert!(MappingTable::from_profile(&bad).is_err());
        }
    }

    fn table_of(spec: BindingSpec) -> MappingTable {
        MappingTable::from_profile(&MappingProfile {
            bindings: vec![spec],
            ..MappingProfile::default()
        })
        .unwrap()
    }

    #[test]
    fn curves_and_14bit_controls_reach_exact_points() {
        {
            // Curves deadzones and invert shape absolute controls.
            for curve in [
                BindingCurve::Linear,
                BindingCurve::Logarithmic,
                BindingCurve::Exponential,
                BindingCurve::SCurve,
            ] {
                assert_eq!(curve.apply(0.0), 0.0);
                assert_eq!(curve.apply(1.0), 1.0);
                assert_eq!(curve.apply(f32::NAN), 0.0);
                let mut last = 0.0;
                for step in 1..=100 {
                    let value = curve.apply(step as f32 / 100.0);
                    assert!(value > last, "{curve:?} must rise at step {step}");
                    last = value;
                }

                // The centre detent survives every curve, a deadzone and invert.
                for invert in [false, true] {
                    let table = table_of(BindingSpec {
                        curve,
                        invert,
                        deadzone: 0.02,
                        ..cc_spec(
                            1,
                            BindingMode::Absolute,
                            ParamId::CROSSFADER,
                            ParamLaw::Curve,
                        )
                    });
                    let params = ParamStore::new();
                    for centre in [62, 64, 66] {
                        params.set(ParamId::CROSSFADER, 0.7);
                        table.dispatch(cc(1, centre), &params);
                        assert_eq!(params.get(ParamId::CROSSFADER), 0.0, "{curve:?} {centre}");
                    }
                    let sign = if invert { -1.0 } else { 1.0 };
                    table.dispatch(cc(1, 127), &params);
                    assert_eq!(params.get(ParamId::CROSSFADER), sign);
                    table.dispatch(cc(1, 0), &params);
                    assert_eq!(params.get(ParamId::CROSSFADER), -sign);
                }
            }
            assert_eq!(BindingCurve::Linear.apply(0.5), 0.5);
            assert_eq!(BindingCurve::SCurve.apply(0.5), 0.5);
            assert!(BindingCurve::Logarithmic.apply(0.5) > 0.5);
            assert!(BindingCurve::Exponential.apply(0.5) < 0.5);

            // Other controls have their deadzone at the bottom, and inverted buttons swap on and off.
            let table = table_of(BindingSpec {
                deadzone: 0.1,
                ..cc_spec(
                    2,
                    BindingMode::Absolute,
                    ParamId::ECHO_SEND,
                    ParamLaw::Curve,
                )
            });
            let params = ParamStore::new();
            table.dispatch(cc(2, 12), &params);
            assert_eq!(params.get(ParamId::ECHO_SEND), 0.0);
            table.dispatch(cc(2, 127), &params);
            assert_eq!(params.get(ParamId::ECHO_SEND), 1.0);
            let table = table_of(BindingSpec {
                invert: true,
                ..cc_spec(
                    3,
                    BindingMode::Switch,
                    ParamId::FILTER_ENABLED,
                    ParamLaw::Curve,
                )
            });
            table.dispatch(cc(3, 0), &params);
            assert!(params.get_bool(ParamId::FILTER_ENABLED));
            table.dispatch(cc(3, 127), &params);
            assert!(!params.get_bool(ParamId::FILTER_ENABLED));
        }
        {
            // Pitch reaches exact centre and ends at 14 bits.
            let id = ParamId::DECK_A_PITCH;
            let mut table = MappingTable::builtin();
            let mut source = BindingSource {
                channel: Some(1),
                kind: BindingKind::Cc,
                number: 0,
                resolution: BindingResolution::FourteenBit,
                encoding: None,
            };
            table.bind_explicit(id.into(), source).unwrap();
            assert!(table.is_14bit_cc(1, 0));
            assert!(!table.is_14bit_cc(2, 0));
            let bend = |value| MidiEvent::PitchBend { channel: 2, value };
            table.learn_binding(ParamId::DECK_B_PITCH, bend(0));

            let params = ParamStore::new();
            for (value, expected) in [(0, -12.0), (8_192, 0.0), (16_383, 12.0)] {
                params.set(id, 5.0);
                params.set(ParamId::DECK_B_PITCH, 5.0);
                assert_eq!(
                    table.dispatch_14bit(1, 0, value, &params, None, false),
                    Dispatch::Handled
                );
                table.dispatch(bend(value), &params);
                assert_eq!(params.get(id), expected);
                assert_eq!(params.get(ParamId::DECK_B_PITCH), expected);
            }
            table.dispatch_14bit(1, 0, 8_193, &params, None, false);
            assert!(params.get(id) > 0.0 && params.get(id) < 0.01);

            // Invalid sources are refused and leave the table alone.
            source.number = 40;
            assert!(table.bind_explicit(id.into(), source).is_err());
            source.number = 0;
            source.encoding = Some(RelativeEncoding::BinaryOffset);
            assert!(table.bind_explicit(id.into(), source).is_err());
            assert!(table.is_14bit_cc(1, 0));
        }
        {
            // Learning a paired cc upgrades it to 14 bits within the window.
            let lsb = cc(39, 5);
            for (id, delay_ms, upgraded) in [
                (ParamId::DECK_A_PITCH, 5, true),
                (ParamId::DECK_A_PITCH, 31, false),
                (ParamId::FILTER_ENABLED, 5, false),
            ] {
                let mut table = MappingTable::builtin();
                let mut learn = LearnSession::new();
                assert!(learn.arm_with_timeout(id.into(), Some(Duration::from_secs(60))));
                assert!(learn.active() && learn.timeout_remaining_ms().is_some());
                table.learn_binding(id, cc(7, 64));
                learn.confirm(cc(7, 64), true);
                let at = learn.pending_msb().unwrap().at + Duration::from_millis(delay_ms);
                assert!(!learn.try_upgrade_14bit_at(cc(8, 1), &mut table, at));
                assert_eq!(
                    learn.try_upgrade_14bit_at(lsb, &mut table, at),
                    upgraded,
                    "{} after {delay_ms} ms",
                    id.name()
                );
                assert_eq!(table.is_14bit_cc(1, 7), upgraded);
            }

            // A control bound to the LSB number afterwards must not be swallowed.
            let mut table = MappingTable::builtin();
            table
                .learn_binding_ex(
                    ParamId::DECK_A_PITCH.into(),
                    cc(7, 0),
                    BindingResolution::FourteenBit,
                    None,
                )
                .unwrap();
            table.learn_binding(ParamId::ECHO_SEND, lsb);
            assert!(!table.is_14bit_cc(1, 7));

            let mut learn = LearnSession::new();
            learn.arm_with_timeout(ParamId::ECHO_SEND.into(), Some(Duration::ZERO));
            assert!(learn.is_expired());
            assert_eq!(learn.armed(), None);
            assert_eq!(learn.timeout_remaining_ms(), Some(0));
        }
    }

    #[test]
    fn soft_takeover_pickup_follows_bindings() {
        {
            // Soft takeover waits for pickup and rearms after a software jump.
            let id = ParamId::ECHO_SEND;
            let mut table = table_of(cc_spec(5, BindingMode::Absolute, id, ParamLaw::Curve));
            let params = ParamStore::new();
            let mut tracker = SoftTakeoverTracker::new();
            params.set(id, 0.5);
            let mut send = |table: &MappingTable, value: u8| {
                table.dispatch_with_takeover(cc(5, value), &params, Some(&mut tracker), true);
                params.get(id)
            };
            assert_eq!(send(&table, 0), 0.5);
            assert_eq!(send(&table, 40), 0.5);
            // Crosses 0.5 without landing near it.
            assert!((send(&table, 90) - 90.0 / 127.0).abs() < 1.0e-6);
            // A fast move after pickup is followed.
            assert!((send(&table, 20) - 20.0 / 127.0).abs() < 1.0e-6);

            params.set(id, 0.9);
            assert_eq!(send(&table, 25), 0.9);
            assert_eq!(send(&table, 60), 0.9);
            // Near enough counts as reaching it.
            assert!((send(&table, 113) - 113.0 / 127.0).abs() < 1.0e-6);

            // A binding can opt out of the global setting.
            params.set(id, 0.1);
            table.bindings[0].soft_takeover = Some(false);
            assert_eq!(send(&table, 127), 1.0);

            tracker.reset_param(id);
            assert_eq!(tracker.filter(table.bindings[0].key(), id, 0.2, 0.8), None);
        }
        {
            // Two controls on one parameter pick up independently.
            let id = ParamId::ECHO_SEND;
            let table = MappingTable::from_profile(&MappingProfile {
                bindings: vec![
                    cc_spec(5, BindingMode::Absolute, id, ParamLaw::Curve),
                    cc_spec(6, BindingMode::Absolute, id, ParamLaw::Curve),
                ],
                ..MappingProfile::default()
            })
            .unwrap();
            let params = ParamStore::new();
            let mut tracker = SoftTakeoverTracker::new();
            params.set(id, 0.5);
            let send = |number: u8, value: u8, tracker: &mut SoftTakeoverTracker| {
                table.dispatch_with_takeover(cc(number, value), &params, Some(tracker), true);
                params.get(id)
            };
            // A moves past the value without landing near it: rejected, remembers 90/127.
            assert_eq!(send(5, 90, &mut tracker), 0.5);
            // B starts at 0. Shared state would read A's 90/127 as a crossing and jump.
            assert_eq!(send(6, 0, &mut tracker), 0.5);
            // Each control needs its own crossing.
            assert!((send(5, 20, &mut tracker) - 20.0 / 127.0).abs() < 1.0e-6);
            assert!((send(6, 90, &mut tracker) - 90.0 / 127.0).abs() < 1.0e-6);

            tracker.reset_param(id);
            params.set(id, 0.5);
            assert_eq!(send(5, 20, &mut tracker), 0.5);
            assert_eq!(send(6, 90, &mut tracker), 0.5);
        }
        {
            // Reset param clears every binding on only that parameter.
            let target = ParamId::ECHO_SEND;
            let other = ParamId::REVERB_SEND;
            let table = MappingTable::from_profile(&MappingProfile {
                bindings: vec![
                    cc_spec(5, BindingMode::Absolute, target, ParamLaw::Curve),
                    cc_spec(6, BindingMode::Absolute, target, ParamLaw::Curve),
                    cc_spec(7, BindingMode::Absolute, other, ParamLaw::Curve),
                ],
                ..MappingProfile::default()
            })
            .unwrap();
            let params = ParamStore::new();
            let mut tracker = SoftTakeoverTracker::new();
            params.set(target, 0.5);
            params.set(other, 0.5);
            let send = |number: u8, value: u8, tracker: &mut SoftTakeoverTracker| {
                table.dispatch_with_takeover(cc(number, value), &params, Some(tracker), true);
            };
            // Pick up all three near the current value.
            send(5, 64, &mut tracker);
            send(6, 64, &mut tracker);
            send(7, 64, &mut tracker);
            assert!(params.get(target) > 0.5 && params.get(other) > 0.5);

            tracker.reset_param(target);
            let target_value = params.get(target);
            send(5, 0, &mut tracker);
            send(6, 0, &mut tracker);
            assert_eq!(params.get(target), target_value);
            // The unrelated parameter keeps its pickup and follows the far move.
            send(7, 0, &mut tracker);
            assert_eq!(params.get(other), 0.0);
        }
        {
            // Mapping changes keep pickup only for unchanged bindings.
            let a = ParamId::ECHO_SEND;
            let b = ParamId::REVERB_SEND;
            let mut table = MappingTable::from_profile(&MappingProfile {
                bindings: vec![
                    cc_spec(5, BindingMode::Absolute, a, ParamLaw::Curve),
                    cc_spec(6, BindingMode::Absolute, b, ParamLaw::Curve),
                ],
                ..MappingProfile::default()
            })
            .unwrap();
            let params = ParamStore::new();
            let mut tracker = SoftTakeoverTracker::new();
            params.set(a, 0.5);
            params.set(b, 0.5);
            for number in [5, 6] {
                table.dispatch_with_takeover(cc(number, 64), &params, Some(&mut tracker), true);
            }
            assert!(params.get(a) > 0.5 && params.get(b) > 0.5);

            // Move b to another control; a stays on the same binding.
            table.learn_binding(b, cc(7, 0));
            tracker.retain_in_table(&table);
            table.dispatch_with_takeover(cc(5, 127), &params, Some(&mut tracker), true);
            assert_eq!(params.get(a), 1.0);
            let b_value = params.get(b);
            table.dispatch_with_takeover(cc(7, 0), &params, Some(&mut tracker), true);
            assert_eq!(params.get(b), b_value);
            assert_eq!(table.dispatch(cc(6, 127), &params), Dispatch::Unhandled);

            // Forgetting one binding makes that control pick up again.
            let key = table.binding_key_for_target(a.into()).unwrap();
            tracker.forget(key);
            params.set(a, 0.5);
            table.dispatch_with_takeover(cc(5, 0), &params, Some(&mut tracker), true);
            assert_eq!(params.get(a), 0.5);
        }
        {
            // Resolved pickup position survives a parameter change before apply.
            let id = ParamId::ECHO_SEND;
            let table = table_of(cc_spec(5, BindingMode::Absolute, id, ParamLaw::Curve));
            let params = ParamStore::new();
            let mut tracker = SoftTakeoverTracker::new();
            params.set(id, 0.5);

            let rejected = table
                .resolve(cc(5, 90), &params, Some(&mut tracker), true)
                .unwrap();
            assert!(!rejected.accepted());
            table.apply(&rejected, &params);
            assert_eq!(params.get(id), 0.5);

            let crossing = table
                .resolve(cc(5, 20), &params, Some(&mut tracker), true)
                .unwrap();
            assert!(crossing.accepted());
            // A restore between resolve and apply must not change or reject the accepted value.
            params.set(id, 0.95);
            assert_eq!(table.apply(&crossing, &params), Dispatch::Handled);
            assert!((params.get(id) - 20.0 / 127.0).abs() < 1.0e-6);
        }
    }

    fn cc_on(channel: u8, controller: u8, value: u8) -> MidiEvent {
        MidiEvent::Control {
            channel,
            controller,
            value,
        }
    }

    fn binding_at_event(table: &MappingTable, channel: Option<u8>, number: u8) -> &Binding {
        table
            .bindings()
            .iter()
            .find(|binding| {
                binding.channel == channel
                    && binding.number == number
                    && binding.kind == BindingKind::Cc
            })
            .unwrap()
    }

    fn param_target(binding: &Binding) -> (ParamId, ParamLaw) {
        match &binding.target {
            Target::Param { id, law } => (*id, *law),
            Target::Action(_) => panic!("expected a parameter target"),
        }
    }

    fn old_profile() -> MappingProfile {
        let binding = |number, channel, mode| BindingSpec {
            channel: Some(channel),
            ..BindingSpec::new(BindingKind::Cc, number, mode)
        };
        let mut relative = binding(50, 3, BindingMode::Relative);
        relative.param = Some("deck_gain".into());
        relative.law = Some(ParamLaw::Fader);
        relative.encoding = Some(RelativeEncoding::TwosComplement);
        relative.sensitivity = Some(2.0);
        MappingProfile {
            schema_version: MAPPING_SCHEMA_VERSION,
            name: "old".to_owned(),
            description: None,
            bindings: vec![
                BindingSpec {
                    param: Some("deck_gain".into()),
                    law: Some(ParamLaw::Fader),
                    curve: BindingCurve::Exponential,
                    deadzone: 0.03,
                    invert: true,
                    soft_takeover: Some(true),
                    ..binding(19, 1, BindingMode::Absolute)
                },
                BindingSpec {
                    param: Some("deck_b_gain".into()),
                    law: Some(ParamLaw::Fader),
                    resolution: BindingResolution::FourteenBit,
                    soft_takeover: Some(false),
                    ..binding(20, 2, BindingMode::Absolute)
                },
                relative,
                BindingSpec {
                    param: Some("sub_gain".into()),
                    law: Some(ParamLaw::Fader),
                    ..binding(23, 1, BindingMode::Absolute)
                },
                BindingSpec {
                    param: Some("bass_gain".into()),
                    law: Some(ParamLaw::Fader),
                    ..binding(15, 1, BindingMode::Absolute)
                },
                BindingSpec {
                    param: Some("deck_b_tops_gain".into()),
                    law: Some(ParamLaw::Fader),
                    ..binding(7, 2, BindingMode::Absolute)
                },
                BindingSpec {
                    param: Some("sub_gain".into()),
                    law: Some(ParamLaw::Fader),
                    ..binding(23, 3, BindingMode::Absolute)
                },
                BindingSpec {
                    param: Some("bass_gain".into()),
                    law: Some(ParamLaw::Fader),
                    ..binding(24, 1, BindingMode::Absolute)
                },
                BindingSpec {
                    param: Some("sub_gain".into()),
                    law: Some(ParamLaw::Fader),
                    ..binding(23, 2, BindingMode::Absolute)
                },
                BindingSpec {
                    param: Some("master_gain".into()),
                    law: Some(ParamLaw::Fader),
                    curve: BindingCurve::Logarithmic,
                    deadzone: 0.07,
                    invert: true,
                    soft_takeover: Some(true),
                    ..binding(8, 1, BindingMode::Absolute)
                },
            ],
            leds: vec![
                note_led(1, 7, LedStateSource::DeckPlay(0)),
                note_led(2, 14, LedStateSource::DeckSync(1)),
            ],
            deck_gain_role: None,
        }
    }

    #[test]
    fn old_profiles_migrate_once() {
        {
            // Old profiles migrate deck gains and generic eq once.
            assert_eq!(
                serde_json::to_value(MappingProfile::default()).unwrap()["deck_gain_role"],
                serde_json::json!("trim")
            );
            let old = old_profile();
            let old_json = serde_json::to_string(&old).unwrap();
            assert!(!old_json.contains("deck_gain_role"));
            let loaded: MappingProfile = serde_json::from_str(&old_json).unwrap();
            assert!(loaded.deck_gain_role.is_none());

            let first = MappingTable::from_profile(&loaded).unwrap();
            let second = MappingTable::from_profile(&loaded).unwrap();
            // Loading leaves the source profile alone and is repeatable.
            assert!(loaded.deck_gain_role.is_none());
            assert_eq!(
                serde_json::to_string(&first.to_profile(&old.name)).unwrap(),
                serde_json::to_string(&second.to_profile(&old.name)).unwrap()
            );

            // Absolute deck gains become channel faders with every other option kept.
            let migrated = binding_at_event(&first, Some(1), 19);
            assert_eq!(
                param_target(migrated),
                (ParamId::DECK_FADERS[0], ParamLaw::Fader)
            );
            assert_eq!(migrated.curve, BindingCurve::Exponential);
            assert_eq!(migrated.deadzone, 0.03);
            assert!(migrated.invert);
            assert_eq!(migrated.soft_takeover, Some(true));

            let migrated = binding_at_event(&first, Some(2), 20);
            assert_eq!(
                param_target(migrated),
                (ParamId::DECK_FADERS[1], ParamLaw::Fader)
            );
            assert_eq!(migrated.resolution, BindingResolution::FourteenBit);
            assert_eq!(migrated.soft_takeover, Some(false));

            // An endless encoder stays trim on DECK_GAINS.
            let relative = binding_at_event(&first, Some(3), 50);
            assert_eq!(
                param_target(relative),
                (ParamId::DECK_GAINS[0], ParamLaw::Fader)
            );
            assert_eq!(relative.mode, BindingMode::Relative);
            assert_eq!(relative.encoding, Some(RelativeEncoding::TwosComplement));
            assert_eq!(relative.sensitivity, Some(2.0));

            // The exact old Generic EQ bindings get the knob curve; other band bindings do not.
            for (channel, number, band) in [(1, 23, 0), (1, 15, 1), (2, 7, 3)] {
                let binding = binding_at_event(&first, Some(channel), number);
                assert_eq!(
                    param_target(binding),
                    (
                        ParamId::BAND_GAINS[channel as usize - 1][band],
                        ParamLaw::Fader
                    )
                );
                assert_eq!(binding.unity, Some(BindingUnity::Centre));
            }
            for (channel, number, id) in [
                (3, 23, ParamId::BAND_GAIN[0]),
                (1, 24, ParamId::BAND_GAIN[1]),
                (2, 23, ParamId::BAND_GAIN[0]),
            ] {
                let binding = binding_at_event(&first, Some(channel), number);
                assert_eq!(param_target(binding).0, id);
                assert_eq!(binding.unity, None);
            }

            // Unrelated bindings and LEDs save byte-for-byte as before, and the role is now written.
            let saved_json = serde_json::to_string(&first.to_profile(&old.name)).unwrap();
            assert!(saved_json.contains("\"deck_gain_role\":\"trim\""));
            let old_value: serde_json::Value = serde_json::from_str(&old_json).unwrap();
            let saved_value: serde_json::Value = serde_json::from_str(&saved_json).unwrap();
            assert_eq!(saved_value["leds"], old_value["leds"]);
            let old_unrelated = old_value["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|binding| binding["number"] == 8)
                .unwrap();
            let saved_unrelated = saved_value["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|binding| binding["number"] == 8)
                .unwrap();
            assert_eq!(
                serde_json::to_string(old_unrelated).unwrap(),
                serde_json::to_string(saved_unrelated).unwrap()
            );
        }
        {
            // Saved profiles do not migrate again and keep new trim bindings.
            let old = old_profile();
            let migrated = MappingTable::from_profile(&old).unwrap();
            let saved_json = serde_json::to_string(&migrated.to_profile(&old.name)).unwrap();
            let saved: MappingProfile = serde_json::from_str(&saved_json).unwrap();
            assert_eq!(saved.deck_gain_role, Some(DeckGainRole::Trim));
            let restored = MappingTable::from_profile(&saved).unwrap();
            assert_eq!(
                serde_json::to_string(&restored.to_profile(&old.name)).unwrap(),
                saved_json
            );

            // A trim learned in 0.2.2 stays on DECK_GAINS across a save and reload.
            let mut table = restored;
            table
                .bind_explicit(
                    ParamId::DECK_GAINS[0].into(),
                    BindingSource {
                        channel: Some(4),
                        kind: BindingKind::Cc,
                        number: 40,
                        resolution: BindingResolution::SevenBit,
                        encoding: None,
                    },
                )
                .unwrap();
            let saved_json = serde_json::to_string(&table.to_profile("trim")).unwrap();
            let reloaded =
                MappingTable::from_profile(&serde_json::from_str(&saved_json).unwrap()).unwrap();
            let trim = binding_at_event(&reloaded, Some(4), 40);
            assert_eq!(
                param_target(trim),
                (ParamId::DECK_GAINS[0], ParamLaw::Curve)
            );
            assert_eq!(trim.unity, None);
            let params = ParamStore::new();
            reloaded.dispatch(cc_on(4, 40, 64), &params);
            assert_eq!(params.get(ParamId::DECK_GAINS[0]), 0.0);
            reloaded.dispatch(cc_on(4, 40, 127), &params);
            assert_eq!(params.get(ParamId::DECK_GAINS[0]), 12.0);
        }
        {
            // Old profiles with missing law and unknown unity or role load.
            let missing_law: MappingProfile = serde_json::from_str(
                r#"{"schema_version":3,"name":"old","bindings":[
                {"channel":1,"kind":"cc","number":19,"mode":"absolute","param":"deck_gain"},
                {"channel":2,"kind":"cc","number":19,"mode":"absolute","param":"deck_b_gain"},
                {"channel":1,"kind":"cc","number":23,"mode":"absolute","param":"sub_gain"}]}"#,
            )
            .unwrap();
            assert!(missing_law.deck_gain_role.is_none());
            let table = MappingTable::from_profile(&missing_law).unwrap();
            for (channel, deck) in [(1, 0), (2, 1)] {
                assert_eq!(
                    param_target(binding_at_event(&table, Some(channel), 19)),
                    (ParamId::DECK_FADERS[deck], ParamLaw::Fader)
                );
            }
            let sub = binding_at_event(&table, Some(1), 23);
            assert_eq!(param_target(sub), (ParamId::BAND_GAIN[0], ParamLaw::Curve));
            assert_eq!(sub.unity, Some(BindingUnity::Centre));

            // Values from a newer build must not refuse the file or trigger the migration again.
            let future: MappingProfile = serde_json::from_str(
            r#"{"schema_version":3,"name":"future","deck_gain_role":"volume","bindings":[
                {"channel":1,"kind":"cc","number":19,"mode":"absolute","param":"deck_gain","law":"fader"},
                {"channel":1,"kind":"cc","number":23,"mode":"absolute","param":"sub_gain",
                 "law":"fader","unity":"top"}]}"#,
        )
        .unwrap();
            assert!(future.deck_gain_role.is_some());
            assert!(future.bindings[1].unity.is_none());
            let table = MappingTable::from_profile(&future).unwrap();
            assert_eq!(
                param_target(binding_at_event(&table, Some(1), 19)),
                (ParamId::DECK_GAINS[0], ParamLaw::Fader)
            );
            let sub = binding_at_event(&table, Some(1), 23);
            assert_eq!(sub.unity, None);
            let params = ParamStore::new();
            table.dispatch(cc(23, 127), &params);
            assert_eq!(params.get(ParamId::BAND_GAIN[0]), 12.0);
            assert!(
                (get_normalized(ParamId::BAND_GAIN[0], ParamLaw::Fader, None, &params) - 1.0).abs()
                    < 1.0e-6
            );
        }
    }

    #[test]
    fn band_and_trim_laws_hit_exact_marks_in_every_mode() {
        {
            // Trim and knob bands hit exact unity and cap in every mode.
            for mode in IsolatorMode::ALL {
                let params = ParamStore::new();
                params.apply_isolator_mode(mode);
                let cap = mode.cap_db();
                let trim = table_of(BindingSpec {
                    curve: BindingCurve::Exponential,
                    deadzone: 0.02,
                    ..cc_spec(
                        10,
                        BindingMode::Absolute,
                        ParamId::DECK_GAINS[0],
                        ParamLaw::Fader,
                    )
                });
                trim.dispatch(cc(10, 64), &params);
                assert_eq!(
                    params.get(ParamId::DECK_GAINS[0]),
                    0.0,
                    "{mode:?} trim centre"
                );
                trim.dispatch(cc(10, 0), &params);
                assert_eq!(
                    params.get(ParamId::DECK_GAINS[0]),
                    -12.0,
                    "{mode:?} trim min"
                );
                trim.dispatch(cc(10, 127), &params);
                assert_eq!(
                    params.get(ParamId::DECK_GAINS[0]),
                    12.0,
                    "{mode:?} trim max"
                );
                trim.dispatch(cc(10, 48), &params);
                assert!(params.get(ParamId::DECK_GAINS[0]) < 0.0);
                trim.dispatch(cc(10, 96), &params);
                assert!(params.get(ParamId::DECK_GAINS[0]) > 0.0);

                let trim14 = table_of(BindingSpec {
                    resolution: BindingResolution::FourteenBit,
                    ..cc_spec(
                        11,
                        BindingMode::Absolute,
                        ParamId::DECK_GAINS[1],
                        ParamLaw::Curve,
                    )
                });
                trim14.dispatch_14bit(1, 11, 8_192, &params, None, false);
                assert_eq!(
                    params.get(ParamId::DECK_GAINS[1]),
                    0.0,
                    "{mode:?} 14-bit trim"
                );
                trim14.dispatch_14bit(1, 11, 16_383, &params, None, false);
                assert_eq!(params.get(ParamId::DECK_GAINS[1]), 12.0);
                trim14.dispatch_14bit(1, 11, 0, &params, None, false);
                assert_eq!(params.get(ParamId::DECK_GAINS[1]), -12.0);

                // Band 1 is a real control in every mode; band 0 is ignored in Standard.
                let band = ParamId::BAND_GAINS[0][1];
                let knob = table_of(BindingSpec {
                    unity: Some(BindingUnity::Centre),
                    curve: BindingCurve::Logarithmic,
                    deadzone: 0.02,
                    ..cc_spec(20, BindingMode::Absolute, band, ParamLaw::Fader)
                });
                knob.dispatch(cc(20, 64), &params);
                assert_eq!(params.get(band), 0.0, "{mode:?} knob centre");
                knob.dispatch(cc(20, 0), &params);
                assert_eq!(params.get(band), -60.0, "{mode:?} knob kill");
                knob.dispatch(cc(20, 127), &params);
                assert_eq!(params.get(band), cap, "{mode:?} knob cap");
                knob.dispatch(cc(20, 48), &params);
                assert!(params.get(band) < 0.0);
                knob.dispatch(cc(20, 96), &params);
                assert!(params.get(band) > 0.0);

                let band14 = ParamId::BAND_GAINS[1][2];
                let knob14 = table_of(BindingSpec {
                    unity: Some(BindingUnity::Centre),
                    resolution: BindingResolution::FourteenBit,
                    ..cc_spec(21, BindingMode::Absolute, band14, ParamLaw::Fader)
                });
                knob14.dispatch_14bit(1, 21, 8_192, &params, None, false);
                assert_eq!(params.get(band14), 0.0, "{mode:?} 14-bit knob");
                knob14.dispatch_14bit(1, 21, 16_383, &params, None, false);
                assert_eq!(params.get(band14), cap);
                knob14.dispatch_14bit(1, 21, 0, &params, None, false);
                assert_eq!(params.get(band14), -60.0);
            }
        }
        {
            // Fader law bands keep zero at 0 72 and builtin uses no unity.
            let params = ParamStore::new();
            let id = ParamId::BAND_GAINS[0][0];
            params.set(id, 0.0);
            assert!((get_normalized(id, ParamLaw::Fader, None, &params) - 0.72).abs() < 1.0e-6);
            set_normalized(id, ParamLaw::Fader, None, 0.72, &params);
            assert!(params.get(id).abs() < 1.0e-6);

            let table = table_of(BindingSpec {
                law: Some(ParamLaw::Fader),
                ..param_spec(BindingKind::Cc, 19, BindingMode::Absolute, id)
            });
            assert_eq!(table.bindings()[0].unity, None);
            table.dispatch(cc(19, 64), &params);
            let db = params.get(id);
            assert!(
                (-20.0..-15.0).contains(&db),
                "fader CC 64 should be about -18 dB, got {db}"
            );
            params.apply_isolator_mode(IsolatorMode::Club);
            table.dispatch(cc(19, 127), &params);
            assert_eq!(params.get(id), 6.0);
            table.dispatch(cc(19, 0), &params);
            assert_eq!(params.get(id), -60.0);

            let builtin = MappingTable::builtin();
            for binding in builtin.bindings() {
                if matches!(&binding.target, Target::Param { id, .. } if id.band_gain_slot().is_some())
                {
                    assert_eq!(binding.unity, None);
                }
            }
            let params = ParamStore::new();
            builtin.dispatch(cc(19, 127), &params);
            assert_eq!(params.get(ParamId::BAND_GAIN[0]), 12.0);
            builtin.dispatch(cc(19, 64), &params);
            let db = params.get(ParamId::BAND_GAIN[0]);
            assert!(
                (-20.0..-15.0).contains(&db),
                "built-in fader band should stay at 0.72, got {db} dB"
            );
        }
        {
            // Relative encoders stop at unity on trim and knob bands.
            let trim = table_of(cc_spec(
                9,
                BindingMode::Relative,
                ParamId::DECK_GAINS[0],
                ParamLaw::Fader,
            ));
            let params = ParamStore::new();
            params.set(ParamId::DECK_GAINS[0], -2.0);
            trim.dispatch(cc(9, 8), &params);
            assert_eq!(params.get(ParamId::DECK_GAINS[0]), 0.0);
            trim.dispatch(cc(9, 8), &params);
            let boost = params.get(ParamId::DECK_GAINS[0]);
            assert!(boost > 0.0);
            trim.dispatch(cc(9, 113), &params);
            assert_eq!(params.get(ParamId::DECK_GAINS[0]), 0.0);

            let band_id = ParamId::BAND_GAINS[0][1];
            let band = table_of(BindingSpec {
                unity: Some(BindingUnity::Centre),
                ..cc_spec(10, BindingMode::Relative, band_id, ParamLaw::Fader)
            });
            let params = ParamStore::new();
            params.apply_isolator_mode(IsolatorMode::Club);
            params.set(band_id, band_knob_to_db(0.45, 6.0));
            band.dispatch(cc(10, 4), &params);
            assert_eq!(params.get(band_id), 0.0);
            band.dispatch(cc(10, 4), &params);
            assert!(params.get(band_id) > 0.0);
            band.dispatch(cc(10, 121), &params);
            assert_eq!(params.get(band_id), 0.0);
        }
        {
            // Soft takeover reads effective band gain above the mode cap.
            let id = ParamId::BAND_GAINS[0][1];
            let table = table_of(BindingSpec {
                unity: Some(BindingUnity::Centre),
                ..cc_spec(5, BindingMode::Absolute, id, ParamLaw::Fader)
            });
            let params = ParamStore::new();
            params.apply_isolator_mode(IsolatorMode::Club);
            params.set(id, 10.0);
            let mut tracker = SoftTakeoverTracker::new();
            assert_eq!(params.effective_band_db(0, 1), 6.0);
            assert_eq!(
                get_normalized(id, ParamLaw::Fader, Some(BindingUnity::Centre), &params),
                band_knob_from_db(6.0, 6.0)
            );
            table.dispatch_with_takeover(cc(5, 120), &params, Some(&mut tracker), true);
            assert_eq!(params.get(id), 10.0);
            table.dispatch_with_takeover(cc(5, 127), &params, Some(&mut tracker), true);
            assert_eq!(params.get(id), 6.0);

            // A curve-law band also reads the capped value, not the stored +10 dB.
            let curve_band = ParamId::BAND_GAINS[0][2];
            let table = table_of(cc_spec(
                6,
                BindingMode::Absolute,
                curve_band,
                ParamLaw::Curve,
            ));
            let params = ParamStore::new();
            params.apply_isolator_mode(IsolatorMode::Club);
            params.set(curve_band, 10.0);
            assert_eq!(
                get_normalized(curve_band, ParamLaw::Curve, None, &params),
                curve_band.spec().normalize(6.0)
            );
            let mut tracker = SoftTakeoverTracker::new();
            table.dispatch_with_takeover(cc(6, 10), &params, Some(&mut tracker), true);
            assert_eq!(params.get(curve_band), 10.0);
        }
        {
            // Standard mode ignores sub gain and sub kill cuts low.
            let table = MappingTable::from_profile(&MappingProfile {
                bindings: vec![
                    BindingSpec {
                        unity: Some(BindingUnity::Centre),
                        ..cc_spec(
                            10,
                            BindingMode::Absolute,
                            ParamId::BAND_GAINS[0][0],
                            ParamLaw::Fader,
                        )
                    },
                    BindingSpec {
                        unity: Some(BindingUnity::Centre),
                        ..cc_spec(
                            11,
                            BindingMode::Relative,
                            ParamId::BAND_GAINS[0][0],
                            ParamLaw::Fader,
                        )
                    },
                    cc_spec(
                        12,
                        BindingMode::Absolute,
                        ParamId::BAND_GAINS[0][1],
                        ParamLaw::Fader,
                    ),
                    param_spec(
                        BindingKind::Note,
                        1,
                        BindingMode::Toggle,
                        ParamId::BAND_KILLS[0][0],
                    ),
                    param_spec(
                        BindingKind::Cc,
                        20,
                        BindingMode::Switch,
                        ParamId::BAND_KILLS[0][0],
                    ),
                ],
                ..MappingProfile::default()
            })
            .unwrap();
            let params = ParamStore::new();
            params.apply_isolator_mode(IsolatorMode::Standard);
            params.set(ParamId::BAND_GAINS[0][0], -6.0);
            params.set(ParamId::BAND_GAINS[0][1], -2.0);
            let before = params.snapshot();
            table.dispatch(cc(10, 127), &params);
            table.dispatch(cc(11, 20), &params);
            for (id, value) in before {
                assert_eq!(
                    params.get(id),
                    value,
                    "Standard mode SUB binding changed {}",
                    id.name()
                );
            }

            // A note toggle uses toggle_band_kill: clearing one LOW latch clears both.
            params.set_bool(ParamId::BAND_KILLS[0][1], true);
            assert!(params.effective_band_killed(0, 1));
            table.dispatch(note(1, 127), &params);
            assert!(!params.get_bool(ParamId::BAND_KILLS[0][0]));
            assert!(!params.get_bool(ParamId::BAND_KILLS[0][1]));
            assert!(!params.effective_band_killed(0, 1));
            table.dispatch(note(1, 127), &params);
            assert!(params.get_bool(ParamId::BAND_KILLS[0][0]));
            assert!(params.effective_band_killed(0, 1));

            // A CC switch that sets a kill off also clears a linked latch.
            params.set_bool(ParamId::BAND_KILLS[0][0], false);
            params.set_bool(ParamId::BAND_KILLS[0][1], true);
            assert!(params.effective_band_killed(0, 1));
            table.dispatch(cc(20, 0), &params);
            assert!(!params.get_bool(ParamId::BAND_KILLS[0][0]));
            assert!(!params.get_bool(ParamId::BAND_KILLS[0][1]));
            assert!(!params.effective_band_killed(0, 1));
            table.dispatch(cc(20, 127), &params);
            assert!(params.effective_band_killed(0, 1));

            // The stored SUB value stays for when Sound System returns.
            assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), -6.0);
            params.apply_isolator_mode(IsolatorMode::SoundSystem);
            assert_eq!(params.effective_band_db(0, 0), -6.0);
            table.dispatch(cc(10, 127), &params);
            assert_eq!(params.get(ParamId::BAND_GAINS[0][0]), 12.0);
        }
        {
            // Learned band gains use knob curve and survive upgrade and save.
            let mut table = MappingTable::builtin();
            let id = ParamId::BAND_GAINS[0][1];
            let mut learn = LearnSession::new();
            learn.toggle();
            assert!(learn.arm(id));
            table.learn_binding(id, cc(7, 64));
            learn.confirm(cc(7, 64), true);
            let binding = table
                .bindings()
                .iter()
                .find(|binding| binding.target() == id.into())
                .unwrap();
            assert_eq!(binding.unity, Some(BindingUnity::Centre));
            assert_eq!(param_target(binding), (id, ParamLaw::Fader));

            let at = learn.pending_msb().unwrap().at;
            assert!(learn.try_upgrade_14bit_at(cc(39, 1), &mut table, at));
            let binding = table
                .bindings()
                .iter()
                .find(|binding| binding.target() == id.into())
                .unwrap();
            assert_eq!(binding.resolution, BindingResolution::FourteenBit);
            assert_eq!(binding.unity, Some(BindingUnity::Centre));

            let saved_json = serde_json::to_string(&table.to_profile("learned")).unwrap();
            assert!(saved_json.contains("\"unity\":\"centre\""));
            let reloaded =
                MappingTable::from_profile(&serde_json::from_str(&saved_json).unwrap()).unwrap();
            let binding = reloaded
                .bindings()
                .iter()
                .find(|binding| binding.target() == id.into())
                .unwrap();
            assert_eq!(binding.unity, Some(BindingUnity::Centre));
            assert_eq!(binding.resolution, BindingResolution::FourteenBit);
            let params = ParamStore::new();
            reloaded.dispatch_14bit(1, 7, 8_192, &params, None, false);
            assert_eq!(params.get(id), 0.0);
            reloaded.dispatch_14bit(1, 7, 16_383, &params, None, false);
            assert_eq!(params.get(id), 12.0);
            reloaded.dispatch_14bit(1, 7, 0, &params, None, false);
            assert_eq!(params.get(id), -60.0);

            // bind_explicit learns the same knob curve.
            let mut table = MappingTable::builtin();
            table
                .bind_explicit(
                    id.into(),
                    BindingSource {
                        channel: Some(4),
                        kind: BindingKind::Cc,
                        number: 5,
                        resolution: BindingResolution::SevenBit,
                        encoding: None,
                    },
                )
                .unwrap();
            let binding = table
                .bindings()
                .iter()
                .find(|binding| binding.target() == id.into())
                .unwrap();
            assert_eq!(binding.unity, Some(BindingUnity::Centre));
            let params = ParamStore::new();
            table.dispatch(cc_on(4, 5, 64), &params);
            assert_eq!(params.get(id), 0.0);
        }
    }
}
