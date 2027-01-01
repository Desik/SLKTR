//! Momentary controls and what is holding them down.
//!
//! Every press and release from the keyboard, pointer and MIDI goes through one table. A release
//! is matched by its source alone, so nothing that opens or changes while a control is held (a
//! modal, MIDI Learn, a modifier, text focus, a new mapping) can leave it stuck on.

use super::*;
use rune::PhysicalKeyCode;
use slktr_core::i18n::Text;

/// A control that is on only while something holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeldControl {
    EchoPunch,
    ReverbPunch,
    /// Holding plays it. With LATCH on, each press toggles it instead.
    Siren,
    /// Direction is -1 or 1.
    Nudge {
        deck: usize,
        direction: i8,
    },
    BandKill {
        deck: usize,
        band: usize,
    },
    FxHold(usize),
    /// Momentary Mic Push-to-Talk. Overrides `MIC_MUTE` while held (when `MIC_ENABLED` is true).
    MicPtt,
}

impl HeldControl {
    /// What MIDI Learn binds for this control.
    fn learn_target(self) -> LearnTarget {
        LearnTarget::Param(match self {
            Self::EchoPunch => ParamId::ECHO_PUNCH,
            Self::ReverbPunch => ParamId::REVERB_PUNCH,
            Self::Siren => ParamId::SIREN_TRIGGER,
            Self::Nudge { deck, .. } => ParamId::DECK_NUDGES[deck],
            Self::BandKill { deck, band } => ParamId::BAND_KILL_MOMENTARIES[deck][band],
            Self::FxHold(deck) => return LearnTarget::Action(MidiAction::DeckFxHold(deck)),
            Self::MicPtt => return LearnTarget::Action(MidiAction::MicPtt),
        })
    }

    pub(crate) fn from_param(id: ParamId) -> Option<Self> {
        if id == ParamId::ECHO_PUNCH {
            return Some(Self::EchoPunch);
        }
        if id == ParamId::REVERB_PUNCH {
            return Some(Self::ReverbPunch);
        }
        if id == ParamId::SIREN_TRIGGER {
            return Some(Self::Siren);
        }
        (0..2).find_map(|deck| {
            if id == ParamId::DECK_NUDGES[deck] {
                return Some(Self::Nudge { deck, direction: 1 });
            }
            ParamId::BAND_KILL_MOMENTARIES[deck]
                .iter()
                .position(|&kill| kill == id)
                .map(|band| Self::BandKill { deck, band })
        })
    }
}

/// A key by where it sits, which no modifier changes, and by what it typed for events that carry
/// no physical key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeldKey {
    physical: Option<PhysicalKeyCode>,
    typed: Option<char>,
}

impl HeldKey {
    fn new(event: &KeyEvent, tx: &Tx) -> Self {
        let typed = match &event.key {
            Key::Command(character) => Some(*character),
            Key::Text(text) if text.chars().count() == 1 => text.chars().next(),
            _ => None,
        };
        Self {
            physical: tx.physical_key(),
            typed: typed.map(|character| character.to_ascii_lowercase()),
        }
    }

    fn same_key(self, other: Self) -> bool {
        match (self.physical, other.physical) {
            (Some(one), Some(two)) => one == two,
            _ => self.typed.is_some() && self.typed == other.typed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HoldSource {
    Key(HeldKey),
    Pointer,
    MidiNote { channel: u8, note: u8 },
    MidiControl { channel: u8, controller: u8 },
}

impl HoldSource {
    fn is_midi(self) -> bool {
        matches!(self, Self::MidiNote { .. } | Self::MidiControl { .. })
    }
}

/// The message's source and whether it is that source's release. Pitch bend is continuous and
/// never holds or releases a momentary control.
fn midi_source(event: MidiEvent) -> Option<(HoldSource, bool)> {
    match event {
        MidiEvent::Note {
            channel,
            note,
            velocity,
        } => Some((HoldSource::MidiNote { channel, note }, velocity == 0)),
        MidiEvent::Control {
            channel,
            controller,
            value,
        } => Some((
            HoldSource::MidiControl {
                channel,
                controller,
            },
            value < 64,
        )),
        MidiEvent::PitchBend { .. } => None,
    }
}

/// Current holds, oldest first. A control stays on until its last source lets go.
#[derive(Default)]
pub(crate) struct HeldControls(Vec<(HeldControl, HoldSource)>);

impl HeldControls {
    /// False when this source already holds the control, as with a repeating controller.
    fn press(&mut self, control: HeldControl, source: HoldSource) -> bool {
        let new = !self.0.contains(&(control, source));
        if new {
            self.0.push((control, source));
        }
        new
    }

    /// Drops matching holds and returns their controls.
    fn release(&mut self, matches: impl Fn(HeldControl, HoldSource) -> bool) -> Vec<HeldControl> {
        self.0
            .extract_if(.., |(control, source)| matches(*control, *source))
            .map(|(control, _)| control)
            .collect()
    }

    fn is_held(&self, control: HeldControl) -> bool {
        self.0.iter().any(|(held, _)| *held == control)
    }

    /// The direction pressed last wins.
    fn nudge(&self, wanted: usize) -> f32 {
        self.0
            .iter()
            .rev()
            .find_map(|(control, _)| match control {
                HeldControl::Nudge { deck, direction } if *deck == wanted => {
                    Some(f32::from(*direction) * NUDGE_PERCENT)
                }
                _ => None,
            })
            .unwrap_or(0.0)
    }
}

impl State {
    /// A key going down. Auto-repeat is ignored, so a latched siren toggles once per press.
    pub(crate) fn press_held_key(&mut self, control: HeldControl, event: &KeyEvent, tx: &Tx) {
        if tx.key_repeat() {
            return;
        }
        // A fresh press of a key still in the table means its release never arrived.
        self.release_held_key(event, tx);
        self.press_control(control, HoldSource::Key(HeldKey::new(event, tx)));
    }

    /// Returns true when the key was holding something.
    pub(crate) fn release_held_key(&mut self, event: &KeyEvent, tx: &Tx) -> bool {
        let key = HeldKey::new(event, tx);
        self.release_holds(
            |_, source| matches!(source, HoldSource::Key(held) if held.same_key(key)),
        )
    }

    /// Both halves of an on-screen button.
    pub(crate) fn hold_with_pointer(&mut self, control: HeldControl, down: bool) {
        if down {
            self.press_control(control, HoldSource::Pointer);
        } else {
            self.release_holds(|held, source| held == control && source == HoldSource::Pointer);
        }
    }

    pub(crate) fn release_pointer_nudge(&mut self, wanted: usize) {
        self.release_holds(|control, source| {
            source == HoldSource::Pointer
                && matches!(control, HeldControl::Nudge { deck, .. } if deck == wanted)
        });
    }

    /// First look at a MIDI message, before MIDI Learn. True when it released something.
    pub(crate) fn release_held_midi(&mut self, event: MidiEvent) -> bool {
        let Some((from, released)) = midi_source(event) else {
            return false;
        };
        released && self.release_holds(|_, source| source == from)
    }

    /// Applies a message mapped to a momentary control. False when it is not one.
    pub(crate) fn hold_with_midi(&mut self, event: MidiEvent) -> bool {
        let Some(control) = self
            .mapping
            .momentary_param(event)
            .and_then(HeldControl::from_param)
        else {
            return false;
        };
        let Some((source, released)) = midi_source(event) else {
            return false;
        };
        if released {
            self.settle_control(control);
        } else {
            self.begin_hold(control, source);
        }
        true
    }

    pub(crate) fn hold_fx_with_midi(&mut self, deck: usize, event: MidiEvent) {
        if let Some((source, released)) = midi_source(event)
            && !released
        {
            self.begin_hold(HeldControl::FxHold(deck.min(1)), source);
        }
    }

    pub(crate) fn hold_mic_ptt_with_midi(&mut self, event: MidiEvent) {
        if let Some((source, released)) = midi_source(event)
            && !released
        {
            self.begin_hold(HeldControl::MicPtt, source);
        }
    }

    /// Releases every active Push-to-Talk hold (used on preset recall so an OFF mic stays silent).
    pub(crate) fn release_mic_ptt_holds(&mut self) {
        self.release_holds(|control, _| control == HeldControl::MicPtt);
        self.set_mic_ptt_hold(false);
    }

    /// The window lost focus: no more key-ups will come.
    pub(crate) fn release_window_holds(&mut self) {
        self.release_holds(|_, source| !source.is_midi());
    }

    /// The controller is gone: no more releases will come.
    pub(crate) fn release_midi_holds(&mut self) {
        self.release_holds(|_, source| source.is_midi());
    }

    pub(crate) fn release_all_holds(&mut self) {
        self.release_holds(|_, _| true);
    }

    fn release_holds(&mut self, matches: impl Fn(HeldControl, HoldSource) -> bool) -> bool {
        let released = self.held.release(matches);
        for &control in &released {
            self.settle_control(control);
        }
        !released.is_empty()
    }

    /// A press from the keyboard or pointer. While MIDI Learn is on it arms the control instead
    /// and holds nothing.
    fn press_control(&mut self, control: HeldControl, source: HoldSource) {
        match control.learn_target() {
            LearnTarget::Param(id) => {
                if self.arm_learn(id) {
                    return;
                }
                if Self::manual_control(id) {
                    self.disengage_manual_override();
                }
            }
            LearnTarget::Action(action) => {
                if self.learn.arm_action(action) {
                    self.status = Text::from(format!(
                        "MIDI learn: {} armed. Send a Note On or CC.",
                        action_label(action)
                    ));
                    return;
                }
            }
        }
        self.begin_hold(control, source);
    }

    fn begin_hold(&mut self, control: HeldControl, source: HoldSource) {
        if !self.held.press(control, source) {
            return;
        }
        if control == HeldControl::Siren {
            let on = !(self.params.get_bool(ParamId::SIREN_LATCH)
                && self.params.get_bool(ParamId::SIREN_TRIGGER));
            self.params.set_bool(ParamId::SIREN_TRIGGER, on);
        } else {
            self.settle_control(control);
        }
    }

    /// Makes a control match the table.
    fn settle_control(&mut self, control: HeldControl) {
        let held = self.held.is_held(control);
        match control {
            HeldControl::EchoPunch => self.params.set_bool(ParamId::ECHO_PUNCH, held),
            HeldControl::ReverbPunch => self.params.set_bool(ParamId::REVERB_PUNCH, held),
            HeldControl::Siren => {
                if !held && !self.params.get_bool(ParamId::SIREN_LATCH) {
                    self.params.set_bool(ParamId::SIREN_TRIGGER, false);
                }
            }
            HeldControl::Nudge { deck, .. } => {
                let nudge = self.held.nudge(deck);
                self.params.set(ParamId::DECK_NUDGES[deck], nudge);
            }
            HeldControl::BandKill { deck, band } => self
                .params
                .set_bool(ParamId::BAND_KILL_MOMENTARIES[deck][band], held),
            HeldControl::FxHold(deck) => self.set_fx_hold(deck, held),
            HeldControl::MicPtt => self.set_mic_ptt_hold(held),
        }
    }
}
