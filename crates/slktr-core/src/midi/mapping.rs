//! Versioned MIDI mapping profiles, the built-in Akai profile and the single dispatch path.

use crate::midi::MidiEvent;
use crate::params::{ParamId, ParamKind, ParamStore, gain_db_from_fader, gain_db_to_fader};
use serde::{Deserialize, Serialize};

pub const MAPPING_SCHEMA_VERSION: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingKind {
    Cc,
    Note,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MidiAction {
    PlayPause,
    DeckPlayPause(usize),
    DeckCue(usize),
    DeckARewind,
    DeckBRewind,
    ToggleRecord,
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

#[derive(Clone, Debug)]
pub struct Binding {
    pub channel: Option<u8>,
    pub kind: BindingKind,
    pub number: u8,
    pub mode: BindingMode,
    target: Target,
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
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MappingProfile {
    pub schema_version: u32,
    pub name: String,
    #[serde(default)]
    pub bindings: Vec<BindingSpec>,
}

#[derive(Clone, Debug)]
pub struct MappingTable {
    bindings: Vec<Binding>,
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

#[derive(Clone, Debug, Default)]
pub struct LearnSession {
    active: bool,
    armed: Option<LearnTarget>,
    mapped: Option<(LearnTarget, MidiEvent, bool)>,
}

impl LearnSession {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active(&self) -> bool {
        self.active
    }

    pub fn armed(&self) -> Option<LearnTarget> {
        self.armed
    }

    pub fn selected(&self) -> Option<LearnTarget> {
        self.armed.or_else(|| self.mapped.map(|m| m.0))
    }

    /// The armed parameter, if any. Retained for callers that only need a parameter target.
    pub fn armed_param(&self) -> Option<ParamId> {
        match self.armed {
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
        if let Some(target) = self.armed.take() {
            self.mapped = Some((target, event, saved));
        }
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
        if !self.active || !id.is_midi_learnable() {
            return false;
        }
        self.mapped = None;
        self.armed = Some(LearnTarget::Param(id));
        true
    }

    /// Arms a performance action while learn is active.
    pub fn arm_action(&mut self, action: MidiAction) -> bool {
        if !self.active {
            return false;
        }
        self.mapped = None;
        self.armed = Some(LearnTarget::Action(action));
        true
    }

    pub fn clear_armed(&mut self) {
        self.mapped = None;
        self.armed = None;
    }
}

impl MappingTable {
    pub fn builtin() -> Self {
        Self::from_profile(&akai_profile()).unwrap_or_else(|_| Self {
            bindings: Vec::new(),
        })
    }

    pub fn from_profile(profile: &MappingProfile) -> Result<Self, String> {
        if profile.schema_version == 0 || profile.schema_version > MAPPING_SCHEMA_VERSION {
            return Err(format!(
                "unsupported mapping schema version {}",
                profile.schema_version
            ));
        }

        let mut bindings = Vec::new();
        for spec in &profile.bindings {
            if let Some(channel) = spec.channel
                && !(1..=16).contains(&channel)
            {
                return Err(format!("invalid MIDI channel {channel}"));
            }
            if !mode_is_valid(spec.kind, spec.mode) {
                continue;
            }
            let target = if let Some(key) = &spec.param {
                let Some(id) = ParamId::from_key(key) else {
                    continue;
                };
                Target::Param {
                    id,
                    law: spec.law.unwrap_or_default(),
                }
            } else if let Some(action) = spec.action {
                Target::Action(action)
            } else {
                continue;
            };
            // One message maps to one target. A later profile entry replaces an earlier one.
            bindings.retain(|binding: &Binding| {
                binding.kind != spec.kind
                    || binding.number != spec.number
                    || binding.channel != spec.channel
            });
            bindings.push(Binding {
                channel: spec.channel,
                kind: spec.kind,
                number: spec.number,
                mode: spec.mode,
                target,
            });
        }
        Ok(Self { bindings })
    }

    pub fn to_profile(&self, name: &str) -> MappingProfile {
        MappingProfile {
            schema_version: MAPPING_SCHEMA_VERSION,
            name: name.to_owned(),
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
                    }
                })
                .collect(),
        }
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// Arms one controller message for a parameter and replaces its previous binding.
    pub fn learn_binding(&mut self, id: ParamId, event: MidiEvent) {
        self.clear_param(id);
        let (kind, number, mode, law) = match event {
            MidiEvent::Control { controller, .. } => (
                BindingKind::Cc,
                controller,
                BindingMode::Absolute,
                default_law(id),
            ),
            MidiEvent::Note { note, .. } => (
                BindingKind::Note,
                note,
                if momentary_param(id) {
                    BindingMode::Momentary
                } else {
                    BindingMode::Toggle
                },
                ParamLaw::Curve,
            ),
        };
        self.learn_source(Binding {
            channel: Some(event.channel()),
            kind,
            number,
            mode,
            target: Target::Param { id, law },
        });
    }

    pub fn clear_param(&mut self, id: ParamId) {
        self.bindings.retain(
            |binding| !matches!(binding.target, Target::Param { id: target, .. } if target == id),
        );
    }

    /// Binds one controller message to a performance action and replaces its previous binding.
    pub fn learn_action_binding(&mut self, action: MidiAction, event: MidiEvent) {
        self.clear_action(action);
        let (kind, number, mode) = match event {
            MidiEvent::Control { controller, .. } => {
                (BindingKind::Cc, controller, BindingMode::Absolute)
            }
            MidiEvent::Note { note, .. } => (
                BindingKind::Note,
                note,
                if action.is_momentary() {
                    BindingMode::Momentary
                } else {
                    BindingMode::Toggle
                },
            ),
        };
        self.learn_source(Binding {
            channel: Some(event.channel()),
            kind,
            number,
            mode,
            target: Target::Action(action),
        });
    }

    pub fn clear_action(&mut self, action: MidiAction) {
        self.bindings.retain(
            |binding| !matches!(binding.target, Target::Action(target) if target == action),
        );
    }

    fn learn_source(&mut self, learned: Binding) {
        // Replace a conflicting omni default, but keep the opposite deck's explicit binding.
        self.bindings.retain(|b| {
            b.kind != learned.kind
                || b.number != learned.number
                || (b.channel.is_some() && b.channel != learned.channel)
        });
        self.bindings.push(learned);
    }

    fn binding_for(&self, event: MidiEvent) -> Option<&Binding> {
        let (kind, number) = match event {
            MidiEvent::Control { controller, .. } => (BindingKind::Cc, controller),
            MidiEvent::Note { note, .. } => (BindingKind::Note, note),
        };
        self.bindings
            .iter()
            .filter(|b| {
                b.kind == kind
                    && b.number == number
                    && b.channel.is_none_or(|c| c == event.channel())
            })
            .max_by_key(|b| b.channel.is_some())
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

    pub fn dispatch(&self, event: MidiEvent, params: &ParamStore) -> Dispatch {
        let Some(binding) = self.binding_for(event) else {
            return Dispatch::Unhandled;
        };

        match binding.target {
            Target::Param { id, law } => {
                apply_param(id, law, binding.mode, event, params);
                Dispatch::Handled
            }
            Target::Action(action) if action.is_momentary() => match event {
                MidiEvent::Note { velocity, .. } => Dispatch::ActionHold(action, velocity > 0),
                MidiEvent::Control { value, .. } => Dispatch::ActionHold(action, value >= 64),
            },
            Target::Action(action) => match event {
                MidiEvent::Note { velocity, .. } if velocity > 0 => Dispatch::Action(action),
                MidiEvent::Control { value, .. } if binding.mode == BindingMode::Relative => {
                    let delta = relative_delta(value);
                    if delta > 0.0 {
                        Dispatch::Action(directional_action(action, 1))
                    } else if delta < 0.0 {
                        Dispatch::Action(directional_action(action, -1))
                    } else {
                        Dispatch::Handled
                    }
                }
                MidiEvent::Control { value, .. } if value >= 64 => Dispatch::Action(action),
                _ => Dispatch::Handled,
            },
        }
    }
}

fn mode_is_valid(kind: BindingKind, mode: BindingMode) -> bool {
    match kind {
        BindingKind::Cc => matches!(
            mode,
            BindingMode::Absolute | BindingMode::Relative | BindingMode::Switch
        ),
        BindingKind::Note => matches!(mode, BindingMode::Momentary | BindingMode::Toggle),
    }
}

fn default_law(id: ParamId) -> ParamLaw {
    if ParamId::BAND_GAIN.contains(&id)
        || ParamId::BAND_GAIN_B.contains(&id)
        || ParamId::DECK_GAINS.contains(&id)
        || id == ParamId::MASTER_GAIN
    {
        ParamLaw::Fader
    } else {
        ParamLaw::Curve
    }
}

fn momentary_param(id: ParamId) -> bool {
    ParamId::BAND_KILL_MOMENTARY.contains(&id)
        || ParamId::BAND_KILL_MOMENTARY_B.contains(&id)
        || ParamId::DECK_NUDGES.contains(&id)
        || id == ParamId::SIREN_TRIGGER
        || id == ParamId::ECHO_PUNCH
        || id == ParamId::REVERB_PUNCH
}

fn apply_param(
    id: ParamId,
    law: ParamLaw,
    mode: BindingMode,
    event: MidiEvent,
    params: &ParamStore,
) {
    let spec = id.spec();
    match event {
        MidiEvent::Control { value, .. } => match mode {
            BindingMode::Switch => set_switch(id, value, params),
            BindingMode::Relative => {
                let delta = relative_delta(value) / 64.0;
                if spec.kind == ParamKind::Boolean {
                    if delta != 0.0 {
                        params.set_bool(id, delta > 0.0);
                    }
                } else {
                    let current = match law {
                        ParamLaw::Fader => gain_db_to_fader(params.get(id)),
                        ParamLaw::Curve => spec.normalize(params.get(id)),
                    };
                    let next = (current + delta).clamp(0.0, 1.0);
                    set_normalized(id, law, next, params);
                }
            }
            BindingMode::Absolute => {
                // Bipolar controls (crossfader, pitch, colour sweep) use CC 64 as physical
                // centre detent: map 0..=64 -> 0.0..=0.5 and 64..=127 -> 0.5..=1.0 so centre
                // detent lands on exact 0.0 while 0 and 127 still reach exact min/max.
                let amount = if law == ParamLaw::Curve && spec.min < 0.0 && spec.max > 0.0 {
                    if value <= 64 {
                        f32::from(value) / 128.0
                    } else {
                        0.5 + f32::from(value - 64) / 126.0
                    }
                } else {
                    f32::from(value) / 127.0
                };
                match spec.kind {
                    ParamKind::Boolean => params.set_bool(id, value >= 64),
                    ParamKind::Choice | ParamKind::Continuous => {
                        set_normalized(id, law, amount, params);
                    }
                }
            }
            BindingMode::Momentary | BindingMode::Toggle => {}
        },
        MidiEvent::Note { velocity, .. } => match mode {
            BindingMode::Momentary => set_momentary(id, velocity > 0, params),
            BindingMode::Toggle => {
                if velocity > 0 {
                    toggle_param(id, spec.kind, spec.variants.len(), params);
                }
            }
            BindingMode::Absolute | BindingMode::Relative | BindingMode::Switch => {}
        },
    }
}

fn set_normalized(id: ParamId, law: ParamLaw, amount: f32, params: &ParamStore) {
    let value = match law {
        ParamLaw::Fader => gain_db_from_fader(amount),
        ParamLaw::Curve => id.spec().denormalize(amount),
    };
    params.set(id, value);
}

fn set_switch(id: ParamId, value: u8, params: &ParamStore) {
    let spec = id.spec();
    match spec.kind {
        ParamKind::Boolean => params.set_bool(id, value >= 64),
        ParamKind::Choice => params.set(id, if value >= 64 { 1.0 } else { 0.0 }),
        ParamKind::Continuous => params.set(id, if value >= 64 { spec.max } else { spec.min }),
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
        ParamKind::Boolean => params.set_bool(id, !params.get_bool(id)),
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

fn relative_delta(value: u8) -> f32 {
    if value == 0 || value == 64 {
        0.0
    } else if value < 64 {
        f32::from(value)
    } else {
        f32::from(value) - 128.0
    }
}

fn cc_spec(number: u8, mode: BindingMode, param: ParamId, law: ParamLaw) -> BindingSpec {
    BindingSpec {
        channel: None,
        kind: BindingKind::Cc,
        number,
        mode,
        param: Some(param.key()),
        law: Some(law),
        action: None,
    }
}

fn note_spec(number: u8, mode: BindingMode, param: ParamId) -> BindingSpec {
    BindingSpec {
        channel: None,
        kind: BindingKind::Note,
        number,
        mode,
        param: Some(param.key()),
        law: None,
        action: None,
    }
}

fn action_spec(number: u8, action: MidiAction) -> BindingSpec {
    BindingSpec {
        channel: None,
        kind: BindingKind::Note,
        number,
        mode: BindingMode::Toggle,
        param: None,
        law: None,
        action: Some(action),
    }
}

fn akai_profile() -> MappingProfile {
    use BindingMode::{Absolute, Momentary, Switch, Toggle};
    use ParamLaw::{Curve, Fader};

    let mut bindings = vec![
        cc_spec(1, Absolute, ParamId::CROSSFADER, Curve),
        cc_spec(2, Absolute, ParamId::DECK_B_GAIN, Fader),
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
        bindings,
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
    fn builtin_map_covers_faders_master_law_and_momentaries() {
        let table = MappingTable::builtin();
        let params = ParamStore::new();
        assert_eq!(table.dispatch(cc(19, 127), &params), Dispatch::Handled);
        assert!((params.get(ParamId::BAND_GAIN[0]) - 12.0).abs() < 1.0e-5);
        table.dispatch(cc(19, 0), &params);
        assert_eq!(params.get(ParamId::BAND_GAIN[0]), -60.0);

        let faders = [
            (19, ParamId::BAND_GAIN[0]),
            (23, ParamId::BAND_GAIN[1]),
            (27, ParamId::BAND_GAIN[2]),
            (31, ParamId::BAND_GAIN[3]),
            (35, ParamId::BAND_GAIN_B[0]),
            (39, ParamId::BAND_GAIN_B[1]),
            (43, ParamId::BAND_GAIN_B[2]),
            (47, ParamId::BAND_GAIN_B[3]),
            (51, ParamId::MASTER_GAIN),
        ];
        for (controller, id) in faders {
            table.dispatch(cc(controller, 127), &params);
            assert!(
                (params.get(id) - 12.0).abs() < 1.0e-5,
                "CC {controller} did not reach {}",
                id.name()
            );
            table.dispatch(cc(controller, 0), &params);
            assert!(
                (params.get(id) + 60.0).abs() < 1.0e-5,
                "CC {controller} did not reach -60 dB"
            );
        }
        assert_eq!(params.get(ParamId::DECK_A_GAIN), 0.0);
        assert_eq!(params.get(ParamId::DECK_B_GAIN), 0.0);

        table.dispatch(note(13, 127), &params);
        assert!(params.get_bool(ParamId::BAND_KILL_MOMENTARY[0]));
        table.dispatch(note(13, 0), &params);
        assert!(!params.get_bool(ParamId::BAND_KILL_MOMENTARY[0]));

        table.dispatch(note(11, 127), &params);
        assert!(params.get_bool(ParamId::SIREN_TRIGGER));
        table.dispatch(note(11, 0), &params);
        assert!(!params.get_bool(ParamId::SIREN_TRIGGER));

        table.dispatch(note(29, 127), &params);
        assert!(params.get_bool(ParamId::ECHO_PUNCH));
        table.dispatch(note(29, 0), &params);
        assert!(!params.get_bool(ParamId::ECHO_PUNCH));

        table.dispatch(note(30, 127), &params);
        assert!(params.get_bool(ParamId::REVERB_PUNCH));
        table.dispatch(note(30, 0), &params);
        assert!(!params.get_bool(ParamId::REVERB_PUNCH));
    }

    #[test]
    fn note_bindings_toggle_booleans_choices_and_return_actions() {
        let table = MappingTable::builtin();
        let params = ParamStore::new();
        table.dispatch(note(1, 127), &params);
        assert!(params.get_bool(ParamId::BAND_KILL[0]));
        table.dispatch(note(1, 127), &params);
        assert!(!params.get_bool(ParamId::BAND_KILL[0]));
        assert_eq!(
            table.dispatch(note(3, 127), &params),
            Dispatch::Action(MidiAction::TriggerPad(0))
        );
        assert_eq!(
            table.dispatch(note(25, 127), &params),
            Dispatch::Action(MidiAction::PlayPause)
        );

        let mut table = MappingTable::builtin();
        let params = ParamStore::new();
        for (offset, id) in PHASE5_PARAMS.into_iter().enumerate() {
            table.learn_binding(id, note(80 + offset as u8, 127));
        }

        for (offset, id) in PHASE5_PARAMS.into_iter().enumerate() {
            let number = 80 + offset as u8;
            if id.spec().kind != ParamKind::Boolean {
                continue;
            }
            params.set_bool(id, false);
            table.dispatch(note(number, 127), &params);
            assert!(params.get_bool(id), "{} did not toggle ON", id.name());
            // Note-off is ignored by a Toggle binding; the next Note-On flips again.
            table.dispatch(note(number, 0), &params);
            table.dispatch(note(number, 127), &params);
            assert!(!params.get_bool(id), "{} did not toggle OFF", id.name());
        }

        let shape_note = 80
            + PHASE5_PARAMS
                .iter()
                .position(|id| *id == ParamId::SIREN_LFO_SHAPE)
                .unwrap() as u8;
        params.set(ParamId::SIREN_LFO_SHAPE, 0.0);
        table.dispatch(note(shape_note, 127), &params);
        assert_eq!(params.get_choice(ParamId::SIREN_LFO_SHAPE), 1);
        table.dispatch(note(shape_note, 127), &params);
        assert_eq!(params.get_choice(ParamId::SIREN_LFO_SHAPE), 2);
    }

    #[test]
    fn relative_encoders_move_parameters_and_toggles() {
        let profile = MappingProfile {
            schema_version: MAPPING_SCHEMA_VERSION,
            name: "test".to_owned(),
            bindings: vec![cc_spec(
                99,
                BindingMode::Relative,
                ParamId::MASTER_GAIN,
                ParamLaw::Fader,
            )],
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
            .map(|(offset, id)| BindingSpec {
                channel: None,
                kind: BindingKind::Cc,
                number: 90 + offset as u8,
                mode: BindingMode::Relative,
                param: Some(id.key()),
                law: Some(ParamLaw::Curve),
                action: None,
            })
            .collect();
        let profile = MappingProfile {
            schema_version: MAPPING_SCHEMA_VERSION,
            name: "phase5-encoders".to_owned(),
            bindings,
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
    }

    #[test]
    fn learn_bindings_dispatch_clear_and_replace_duplicate_messages() {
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

    #[test]
    fn phase5_parameters_learn_absolute_cc() {
        let mut table = MappingTable::builtin();
        let params = ParamStore::new();
        for (offset, id) in PHASE5_PARAMS.into_iter().enumerate() {
            table.learn_binding(id, cc(70 + offset as u8, 0));
        }

        for (offset, id) in PHASE5_PARAMS.into_iter().enumerate() {
            let number = 70 + offset as u8;
            let spec = id.spec();
            if spec.kind == ParamKind::Boolean {
                table.dispatch(cc(number, 0), &params);
                assert!(!params.get_bool(id), "{} CC 0 was not OFF", id.name());
                table.dispatch(cc(number, 127), &params);
                assert!(params.get_bool(id), "{} CC 127 was not ON", id.name());
            } else {
                table.dispatch(cc(number, 127), &params);
                assert!(
                    (params.get(id) - spec.max).abs() < 1.0e-4,
                    "{} did not reach max: {}",
                    id.name(),
                    params.get(id)
                );
                table.dispatch(cc(number, 0), &params);
                assert!(
                    (params.get(id) - spec.min).abs() < 1.0e-4,
                    "{} did not reach min: {}",
                    id.name(),
                    params.get(id)
                );
            }
        }
    }

    #[test]
    fn mapping_profiles_round_trip_and_ignore_unknown_keys() {
        let mut table = MappingTable::builtin();
        for (offset, id) in PHASE5_PARAMS.into_iter().enumerate() {
            table.learn_binding(id, cc(100 + offset as u8, 0));
        }
        let profile = table.to_profile("phase5");
        assert_eq!(profile.schema_version, MAPPING_SCHEMA_VERSION);
        for id in PHASE5_PARAMS {
            assert!(
                profile
                    .bindings
                    .iter()
                    .any(|binding| binding.param.as_deref() == Some(id.key().as_str())),
                "{} missing from the mapping profile",
                id.name()
            );
        }

        let json = serde_json::to_string(&profile).unwrap();
        let parsed: MappingProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.schema_version, MAPPING_SCHEMA_VERSION);
        let restored = MappingTable::from_profile(&parsed).unwrap();
        let params = ParamStore::new();
        for (offset, id) in PHASE5_PARAMS.into_iter().enumerate() {
            restored.dispatch(cc(100 + offset as u8, 127), &params);
            let spec = id.spec();
            if spec.kind == ParamKind::Boolean {
                assert!(params.get_bool(id), "{} did not restore ON", id.name());
            } else {
                assert!(
                    (params.get(id) - spec.max).abs() < 1.0e-4,
                    "{} did not restore max",
                    id.name()
                );
            }
        }

        let table = MappingTable::builtin();
        let profile = table.to_profile("test");
        let json = serde_json::to_string(&profile).unwrap();
        let parsed: MappingProfile = serde_json::from_str(&json).unwrap();
        let restored = MappingTable::from_profile(&parsed).unwrap();
        let params = ParamStore::new();
        assert_eq!(
            restored.dispatch(note(3, 127), &params),
            Dispatch::Action(MidiAction::TriggerPad(0))
        );

        let mut with_unknown = profile.clone();
        with_unknown.bindings.push(BindingSpec {
            channel: None,
            kind: BindingKind::Cc,
            number: 100,
            mode: BindingMode::Absolute,
            param: Some("future_parameter".into()),
            law: None,
            action: None,
        });
        let restored = MappingTable::from_profile(&with_unknown).unwrap();
        assert_eq!(
            restored.dispatch(cc(100, 127), &params),
            Dispatch::Unhandled,
            "unknown parameter keys should be ignored"
        );
    }

    #[test]
    fn learned_actions_dispatch_hold_round_trip_and_clear() {
        let mut table = MappingTable::builtin();
        let params = ParamStore::new();
        table.learn_action_binding(MidiAction::DeckFxHold(0), note(71, 127));
        assert_eq!(
            table.dispatch(note(71, 127), &params),
            Dispatch::ActionHold(MidiAction::DeckFxHold(0), true)
        );
        assert_eq!(
            table.dispatch(note(71, 0), &params),
            Dispatch::ActionHold(MidiAction::DeckFxHold(0), false)
        );

        table.learn_action_binding(MidiAction::DeckFxHold(1), cc(101, 127));
        assert_eq!(
            table.dispatch(cc(101, 127), &params),
            Dispatch::ActionHold(MidiAction::DeckFxHold(1), true)
        );
        assert_eq!(
            table.dispatch(cc(101, 0), &params),
            Dispatch::ActionHold(MidiAction::DeckFxHold(1), false)
        );

        let profile = table.to_profile("hold-paddles");
        let json = serde_json::to_string(&profile).unwrap();
        let parsed: MappingProfile = serde_json::from_str(&json).unwrap();
        let restored = MappingTable::from_profile(&parsed).unwrap();
        assert_eq!(
            restored.dispatch(note(71, 127), &params),
            Dispatch::ActionHold(MidiAction::DeckFxHold(0), true)
        );
        assert_eq!(
            restored.dispatch(note(71, 0), &params),
            Dispatch::ActionHold(MidiAction::DeckFxHold(0), false)
        );

        let mut learn = LearnSession::new();
        learn.toggle();
        assert!(learn.arm_action(MidiAction::DeckFxHold(1)));
        assert_eq!(
            learn.armed(),
            Some(LearnTarget::Action(MidiAction::DeckFxHold(1)))
        );

        let mut table = MappingTable::builtin();
        let params = ParamStore::new();
        let action = MidiAction::HotCue { deck: 1, slot: 3 };
        assert!(!action.is_momentary());
        table.learn_action_binding(action, note(72, 127));
        assert_eq!(
            table.dispatch(note(72, 127), &params),
            Dispatch::Action(action)
        );
        assert_eq!(table.dispatch(note(72, 0), &params), Dispatch::Handled);

        let second = MidiAction::HotCue { deck: 0, slot: 2 };
        table.learn_action_binding(second, cc(103, 127));
        assert_eq!(
            table.dispatch(cc(103, 127), &params),
            Dispatch::Action(second)
        );
        assert_eq!(table.dispatch(cc(103, 0), &params), Dispatch::Handled);

        let profile = table.to_profile("hot-cues");
        let json = serde_json::to_string(&profile).unwrap();
        let parsed: MappingProfile = serde_json::from_str(&json).unwrap();
        let restored = MappingTable::from_profile(&parsed).unwrap();
        assert_eq!(
            restored.dispatch(note(72, 127), &params),
            Dispatch::Action(action)
        );
        assert_eq!(
            restored.dispatch(cc(103, 127), &params),
            Dispatch::Action(second)
        );

        let mut learn = LearnSession::new();
        learn.toggle();
        assert!(learn.arm_action(action));
        assert_eq!(learn.armed(), Some(LearnTarget::Action(action)));
        assert_eq!(ParamId::COUNT, 234, "hot cues use MidiAction, not ParamId");

        let table = MappingTable::builtin();
        let params = ParamStore::new();
        assert_eq!(
            table.dispatch(note(14, 127), &params),
            Dispatch::Action(MidiAction::GlobalStop)
        );
        assert_eq!(table.dispatch(note(14, 0), &params), Dispatch::Handled);
        assert!(!MidiAction::GlobalStop.is_momentary());

        let mut learned = MappingTable::builtin();
        learned.clear_action(MidiAction::GlobalStop);
        learned.learn_action_binding(MidiAction::GlobalStop, cc(104, 127));
        assert_eq!(
            learned.dispatch(cc(104, 127), &params),
            Dispatch::Action(MidiAction::GlobalStop)
        );
        let profile = learned.to_profile("global-stop");
        let json = serde_json::to_string(&profile).unwrap();
        assert!(
            json.contains("\"global_stop\""),
            "serialized action: {json}"
        );
        let parsed: MappingProfile = serde_json::from_str(&json).unwrap();
        let restored = MappingTable::from_profile(&parsed).unwrap();
        assert_eq!(
            restored.dispatch(cc(104, 127), &params),
            Dispatch::Action(MidiAction::GlobalStop)
        );

        let mut learn = LearnSession::new();
        learn.toggle();
        assert!(learn.arm_action(MidiAction::GlobalStop));
        assert_eq!(
            learn.armed(),
            Some(LearnTarget::Action(MidiAction::GlobalStop))
        );

        let table = MappingTable::builtin();
        let params = ParamStore::new();
        assert_eq!(
            table.dispatch(note(41, 127), &params),
            Dispatch::Action(MidiAction::DeckARewind)
        );
        assert_eq!(
            table.dispatch(note(42, 127), &params),
            Dispatch::Action(MidiAction::DeckBRewind)
        );

        let mut learned = MappingTable::builtin();
        learned.clear_action(MidiAction::DeckARewind);
        assert_eq!(
            learned.dispatch(note(41, 127), &params),
            Dispatch::Unhandled
        );
        learned.learn_action_binding(MidiAction::DeckARewind, note(70, 127));
        assert_eq!(
            learned.dispatch(note(70, 127), &params),
            Dispatch::Action(MidiAction::DeckARewind)
        );
        learned.clear_action(MidiAction::DeckARewind);
        assert_eq!(
            learned.dispatch(note(70, 127), &params),
            Dispatch::Unhandled
        );

        let mut learn = LearnSession::new();
        learn.toggle();
        assert!(learn.arm_action(MidiAction::DeckBRewind));
        assert_eq!(
            learn.armed(),
            Some(LearnTarget::Action(MidiAction::DeckBRewind))
        );
    }

    #[test]
    fn mapping_profile_load_validates_schema_and_keeps_legacy_inserts_inert() {
        let profile = MappingProfile {
            schema_version: MAPPING_SCHEMA_VERSION,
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

    #[test]
    fn crossfader_deck_b_nudge_and_cue_are_mappable() {
        let table = MappingTable::builtin();
        let params = ParamStore::new();

        table.dispatch(cc(1, 0), &params);
        assert!((params.get(ParamId::CROSSFADER) + 1.0).abs() < 1.0e-6);
        table.dispatch(cc(1, 127), &params);
        assert!((params.get(ParamId::CROSSFADER) - 1.0).abs() < 1.0e-6);

        table.dispatch(cc(2, 127), &params);
        assert!((params.get(ParamId::DECK_B_GAIN) - 12.0).abs() < 1.0e-5);
        assert_eq!(params.get(ParamId::DECK_A_GAIN), 0.0);

        table.dispatch(note(35, 127), &params);
        assert!((params.get(ParamId::DECK_A_NUDGE) - 3.5).abs() < 1.0e-6);
        table.dispatch(note(35, 0), &params);
        assert_eq!(params.get(ParamId::DECK_A_NUDGE), 0.0);
        table.dispatch(note(36, 127), &params);
        assert!((params.get(ParamId::DECK_B_NUDGE) - 3.5).abs() < 1.0e-6);
        table.dispatch(note(36, 0), &params);
        assert_eq!(params.get(ParamId::DECK_B_NUDGE), 0.0);

        table.dispatch(note(37, 127), &params);
        assert!(params.get_bool(ParamId::DECK_A_CUE));
        table.dispatch(note(37, 127), &params);
        assert!(!params.get_bool(ParamId::DECK_A_CUE));
        table.dispatch(note(38, 127), &params);
        assert!(params.get_bool(ParamId::DECK_B_CUE));

        assert_eq!(
            table.dispatch(note(39, 127), &params),
            Dispatch::Action(MidiAction::DeckPlayPause(1))
        );
        assert_eq!(
            table.dispatch(note(40, 127), &params),
            Dispatch::Action(MidiAction::DeckCue(1))
        );
    }

    #[test]
    fn crate_actions_dispatch_from_buttons_and_relative_encoders() {
        let table = MappingTable::builtin();
        let params = ParamStore::new();
        assert_eq!(
            table.dispatch(note(31, 127), &params),
            Dispatch::Action(MidiAction::CratePrev)
        );
        assert_eq!(
            table.dispatch(note(32, 127), &params),
            Dispatch::Action(MidiAction::CrateNext)
        );
        assert_eq!(
            table.dispatch(note(33, 127), &params),
            Dispatch::Action(MidiAction::CrateLoadSelected)
        );
        assert_eq!(
            table.dispatch(note(34, 127), &params),
            Dispatch::Action(MidiAction::CrateToggle)
        );

        let profile = MappingProfile {
            schema_version: MAPPING_SCHEMA_VERSION,
            name: "encoder".to_owned(),
            bindings: vec![BindingSpec {
                channel: None,
                kind: BindingKind::Cc,
                number: 99,
                mode: BindingMode::Relative,
                param: None,
                law: None,
                action: Some(MidiAction::CrateNext),
            }],
        };
        let encoder = MappingTable::from_profile(&profile).unwrap();
        assert_eq!(
            encoder.dispatch(cc(99, 1), &params),
            Dispatch::Action(MidiAction::CrateNext)
        );
        assert_eq!(
            encoder.dispatch(cc(99, 127), &params),
            Dispatch::Action(MidiAction::CratePrev)
        );
        assert_eq!(encoder.dispatch(cc(99, 64), &params), Dispatch::Handled);
    }

    #[test]
    fn second_pad_row_parameters_and_notes_are_mapped() {
        let start = ParamId::SAMPLE_START[15].key();
        assert_eq!(start, "pad_16_start");
        assert_eq!(ParamId::from_key(&start), Some(ParamId::SAMPLE_START[15]));
        assert_eq!(
            ParamId::from_key("pad_16_play_mode"),
            Some(ParamId::SAMPLE_PLAY_MODE[15])
        );

        let table = MappingTable::builtin();
        let params = ParamStore::new();
        assert_eq!(
            table.dispatch(note(50, 127), &params),
            Dispatch::Action(MidiAction::TriggerPad(15))
        );
        for (note_number, pad) in (43..=50).zip(8..=15) {
            assert_eq!(
                table.dispatch(note(note_number, 127), &params),
                Dispatch::Action(MidiAction::TriggerPad(pad)),
                "note {note_number}"
            );
        }
    }

    #[test]
    fn learning_two_decks_survives_save_and_replaces_legacy_omni() {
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
        let restored = MappingTable::from_profile(&serde_json::from_str(&json).unwrap()).unwrap();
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

    #[test]
    fn midi_learn_binds_mic_and_fx_rack_targets_including_momentary_ptt() {
        let mut table = MappingTable::builtin();
        let params = ParamStore::new();
        let mut learn = LearnSession::new();
        learn.toggle();

        // Momentary Mic PTT action learns and dispatches press/release via ActionHold.
        assert!(learn.arm_action(MidiAction::MicPtt));
        table.learn_action_binding(MidiAction::MicPtt, note(72, 127));
        assert_eq!(
            table.dispatch(note(72, 127), &params),
            Dispatch::ActionHold(MidiAction::MicPtt, true)
        );
        assert_eq!(
            table.dispatch(note(72, 0), &params),
            Dispatch::ActionHold(MidiAction::MicPtt, false)
        );

        // Key Mic and Sound System FX Rack parameters are all MIDI-learnable and dispatch cleanly.
        let targets = [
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
        for (offset, id) in targets.into_iter().enumerate() {
            assert!(id.is_midi_learnable(), "{} must be learnable", id.name());
            assert!(learn.arm(id));
            let cc_num = 80 + offset as u8;
            table.learn_binding(id, cc(cc_num, 127));
            assert_eq!(table.dispatch(cc(cc_num, 127), &params), Dispatch::Handled);
        }
        assert!(params.get_bool(ParamId::MIC_ENABLED));
        assert!(params.get_bool(ParamId::MIC_MUTE));
        assert!(params.get_bool(ParamId::MIC_TALKOVER_ENABLED));
        assert!(params.get_bool(ParamId::ECHO_PING_PONG));
        assert!(params.get_bool(ParamId::FX_RETURN_KILL));
        assert_eq!(params.get(ParamId::ECHO_SATURATION), 1.0);
        assert_eq!(params.get(ParamId::ECHO_TO_REVERB_SEND), 1.0);
    }
}
