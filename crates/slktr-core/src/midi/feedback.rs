//! Controller LED feedback: rules that turn app state into MIDI messages.
//!
//! [`FeedbackEngine::diff`] sends only what changed since the last call. The caller must
//! [`invalidate`](FeedbackEngine::invalidate) it whenever the controller may have missed messages:
//! after the output port changes, or when the output queue refuses part of a batch.

use crate::audio::dvs::DvsMode;
use crate::midi::output::MidiOutMessage;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedMessageKind {
    Note,
    Cc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedFxKind {
    Echo,
    Reverb,
}

/// The app state an LED follows. Decks and hot cue slots count from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedStateSource {
    DeckPlay(usize),
    DeckCue(usize),
    DeckLoop(usize),
    DeckFxSend { deck: usize, fx: LedFxKind },
    DeckDvsMode { deck: usize, mode: DvsMode },
    DeckHotCue { deck: usize, slot: usize },
    DeckKeyLock(usize),
    DeckSync(usize),
    DeckHeadphoneCue(usize),
    FilterEnabled,
    Recording,
    MicEnabled,
}

fn default_led_on() -> u8 {
    127
}

/// Lights one LED from one piece of state. When several rules share an LED, the first rule in the
/// list whose state is on decides its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedRule {
    /// MIDI channel, 1..=16.
    pub channel: u8,
    pub kind: LedMessageKind,
    pub number: u8,
    pub source: LedStateSource,
    #[serde(default = "default_led_on")]
    pub on_value: u8,
    #[serde(default)]
    pub off_value: u8,
    #[serde(default)]
    pub invert: bool,
}

impl LedRule {
    /// Notes always go out as note-on: controllers read the velocity as brightness or colour.
    fn message(&self, value: u8) -> MidiOutMessage {
        match self.kind {
            LedMessageKind::Note => MidiOutMessage::note_on(self.channel, self.number, value),
            LedMessageKind::Cc => MidiOutMessage::cc(self.channel, self.number, value),
        }
    }

    fn is_on(&self, snapshot: &FeedbackSnapshot) -> bool {
        snapshot.is_on(self.source) != self.invert
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FeedbackSnapshot {
    pub deck_playing: [bool; 2],
    pub deck_cue: [bool; 2],
    pub deck_loop: [bool; 2],
    pub deck_echo_send: [bool; 2],
    pub deck_reverb_send: [bool; 2],
    pub deck_dvs_mode: [DvsMode; 2],
    pub deck_hot_cues: [[bool; 4]; 2],
    pub deck_key_lock: [bool; 2],
    pub deck_sync: [bool; 2],
    pub deck_headphone_cue: [bool; 2],
    pub filter_enabled: bool,
    pub recording: bool,
    pub mic_enabled: bool,
}

impl FeedbackSnapshot {
    /// A deck or slot that does not exist (rules can come from a file) reads as off.
    fn is_on(&self, source: LedStateSource) -> bool {
        let deck_flag = |flags: &[bool; 2], deck: usize| flags.get(deck).copied().unwrap_or(false);
        match source {
            LedStateSource::DeckPlay(deck) => deck_flag(&self.deck_playing, deck),
            LedStateSource::DeckCue(deck) => deck_flag(&self.deck_cue, deck),
            LedStateSource::DeckLoop(deck) => deck_flag(&self.deck_loop, deck),
            LedStateSource::DeckFxSend { deck, fx } => match fx {
                LedFxKind::Echo => deck_flag(&self.deck_echo_send, deck),
                LedFxKind::Reverb => deck_flag(&self.deck_reverb_send, deck),
            },
            LedStateSource::DeckDvsMode { deck, mode } => {
                self.deck_dvs_mode.get(deck) == Some(&mode)
            }
            LedStateSource::DeckHotCue { deck, slot } => self
                .deck_hot_cues
                .get(deck)
                .and_then(|slots| slots.get(slot))
                .copied()
                .unwrap_or(false),
            LedStateSource::DeckKeyLock(deck) => deck_flag(&self.deck_key_lock, deck),
            LedStateSource::DeckSync(deck) => deck_flag(&self.deck_sync, deck),
            LedStateSource::DeckHeadphoneCue(deck) => deck_flag(&self.deck_headphone_cue, deck),
            LedStateSource::FilterEnabled => self.filter_enabled,
            LedStateSource::Recording => self.recording,
            LedStateSource::MicEnabled => self.mic_enabled,
        }
    }
}

/// One physical LED and the rules that drive it, by index. `rules` is never empty.
struct Led {
    /// Status and number bytes of its messages.
    address: [u8; 2],
    rules: Vec<usize>,
    last_sent: Option<u8>,
}

pub struct FeedbackEngine {
    rules: Vec<LedRule>,
    leds: Vec<Led>,
}

impl FeedbackEngine {
    pub fn new(rules: Vec<LedRule>) -> Self {
        let mut engine = Self {
            rules: Vec::new(),
            leds: Vec::new(),
        };
        engine.set_rules(rules);
        engine
    }

    pub fn rules(&self) -> &[LedRule] {
        &self.rules
    }

    /// Replaces the rules and forgets what was sent. To clear LEDs that only the old rules drive,
    /// call [`all_off`](Self::all_off) first.
    pub fn set_rules(&mut self, rules: Vec<LedRule>) {
        self.leds.clear();
        for (index, rule) in rules.iter().enumerate() {
            let [status, number, _] = rule.message(0).bytes;
            let address = [status, number];
            match self.leds.iter_mut().find(|led| led.address == address) {
                Some(led) => led.rules.push(index),
                None => self.leds.push(Led {
                    address,
                    rules: vec![index],
                    last_sent: None,
                }),
            }
        }
        self.rules = rules;
    }

    /// Makes the next [`diff`](Self::diff) send every LED.
    pub fn invalidate(&mut self) {
        for led in &mut self.leds {
            led.last_sent = None;
        }
    }

    /// Appends a message for each LED whose value changed since it was last sent.
    pub fn diff(&mut self, snapshot: &FeedbackSnapshot, out: &mut Vec<MidiOutMessage>) {
        for led in &mut self.leds {
            let lit = led
                .rules
                .iter()
                .map(|&index| &self.rules[index])
                .find(|rule| rule.is_on(snapshot));
            let message = match lit {
                Some(rule) => rule.message(rule.on_value),
                None => {
                    let rule = &self.rules[led.rules[0]];
                    rule.message(rule.off_value)
                }
            };
            let value = message.bytes[2];
            if led.last_sent != Some(value) {
                led.last_sent = Some(value);
                out.push(message);
            }
        }
    }

    /// Appends the off value of every LED, whether or not it is lit.
    pub fn all_off(&mut self, out: &mut Vec<MidiOutMessage>) {
        for led in &mut self.leds {
            let rule = &self.rules[led.rules[0]];
            let message = rule.message(rule.off_value);
            led.last_sent = Some(message.bytes[2]);
            out.push(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(number: u8, source: LedStateSource) -> LedRule {
        LedRule {
            channel: 1,
            kind: LedMessageKind::Note,
            number,
            source,
            on_value: 127,
            off_value: 0,
            invert: false,
        }
    }

    fn diff(engine: &mut FeedbackEngine, snapshot: &FeedbackSnapshot) -> Vec<[u8; 3]> {
        let mut out = Vec::new();
        engine.diff(snapshot, &mut out);
        out.iter().map(|message| message.bytes).collect()
    }

    #[test]
    fn led_feedback_sends_only_changes_and_loads_rules() {
        {
            // Only changed leds are sent until invalidated or all off.
            let mut engine = FeedbackEngine::new(vec![
                rule(10, LedStateSource::DeckPlay(0)),
                LedRule {
                    kind: LedMessageKind::Cc,
                    invert: true,
                    off_value: 1,
                    ..rule(11, LedStateSource::Recording)
                },
            ]);
            let mut snapshot = FeedbackSnapshot::default();
            assert_eq!(
                diff(&mut engine, &snapshot),
                [[0x90, 10, 0], [0xB0, 11, 127]]
            );
            assert!(diff(&mut engine, &snapshot).is_empty());

            snapshot.deck_playing[0] = true;
            assert_eq!(diff(&mut engine, &snapshot), [[0x90, 10, 127]]);
            snapshot.recording = true;
            assert_eq!(diff(&mut engine, &snapshot), [[0xB0, 11, 1]]);

            engine.invalidate();
            assert_eq!(
                diff(&mut engine, &snapshot),
                [[0x90, 10, 127], [0xB0, 11, 1]]
            );

            // "All off" sends every LED's off value. The next diff relights only what is still on.
            let mut out = Vec::new();
            engine.all_off(&mut out);
            let bytes: Vec<_> = out.iter().map(|message| message.bytes).collect();
            assert_eq!(bytes, [[0x90, 10, 0], [0xB0, 11, 1]]);
            assert_eq!(diff(&mut engine, &snapshot), [[0x90, 10, 127]]);
        }
        {
            // Dvs mode leds switch cleanly.
            let mode = |number, mode, on_value| LedRule {
                on_value,
                ..rule(number, LedStateSource::DeckDvsMode { deck: 0, mode })
            };
            let mut snapshot = FeedbackSnapshot::default();

            // One LED per mode: the old one goes dark and the new one lights.
            let mut separate = FeedbackEngine::new(vec![
                mode(1, DvsMode::Int, 127),
                mode(2, DvsMode::Abs, 127),
                mode(3, DvsMode::Rel, 127),
            ]);
            diff(&mut separate, &snapshot);
            snapshot.deck_dvs_mode[0] = DvsMode::Abs;
            assert_eq!(
                diff(&mut separate, &snapshot),
                [[0x90, 1, 0], [0x90, 2, 127]]
            );

            // One coloured LED for every mode: each switch sends just the new colour, in both
            // directions through the rule list.
            let mut shared =
                FeedbackEngine::new(vec![mode(1, DvsMode::Abs, 20), mode(1, DvsMode::Rel, 40)]);
            assert_eq!(diff(&mut shared, &snapshot), [[0x90, 1, 20]]);
            snapshot.deck_dvs_mode[0] = DvsMode::Rel;
            assert_eq!(diff(&mut shared, &snapshot), [[0x90, 1, 40]]);
            snapshot.deck_dvs_mode[0] = DvsMode::Abs;
            assert_eq!(diff(&mut shared, &snapshot), [[0x90, 1, 20]]);
            snapshot.deck_dvs_mode[0] = DvsMode::Thru;
            assert_eq!(diff(&mut shared, &snapshot), [[0x90, 1, 0]]);
        }
        {
            // Rules from a file fill defaults and tolerate unknown decks.
            let rule: LedRule = serde_json::from_str(
            r#"{"channel":1,"kind":"note","number":5,"source":{"deck_hot_cue":{"deck":9,"slot":9}}}"#,
        )
        .unwrap();
            assert_eq!(
                (rule.on_value, rule.off_value, rule.invert),
                (127, 0, false)
            );
            let mut engine = FeedbackEngine::new(vec![rule]);
            assert_eq!(
                diff(&mut engine, &FeedbackSnapshot::default()),
                [[0x90, 5, 0]]
            );
        }
    }
}
