//! What a deck plays from: its loaded file, or a live input.

use super::*;

/// The parameter store's `DECK_SOURCES` says whether a deck is FILE or LIVE, because presets,
/// MIDI and the audio thread share it. What only exists in LIVE lives inside that variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DeckInput {
    #[default]
    File,
    Live {
        /// The ON / OFF switch. OFF is standby: silent, with the stream kept warm.
        power: bool,
        /// MUTE, remembered while the input is OFF.
        muted: bool,
    },
}

impl DeckInput {
    /// LIVE always starts audible.
    pub(crate) const LIVE: Self = Self::Live {
        power: true,
        muted: false,
    };

    /// The one rule for whether the engine silences the input.
    pub(crate) fn is_silenced(self) -> bool {
        matches!(self, Self::Live { power, muted } if !power || muted)
    }

    pub(crate) fn with_mute(self) -> Self {
        match self {
            Self::File => Self::File,
            Self::Live { power, .. } => Self::Live { power, muted: true },
        }
    }
}

impl State {
    /// The deck's source. The parameter decides FILE or LIVE, so a preset or MIDI write counts
    /// at once; a deck it has just put in LIVE starts audible.
    pub(crate) fn deck_input(&self, deck: usize) -> DeckInput {
        let deck = deck.min(1);
        match (self.deck_source_live(deck), self.deck_inputs[deck]) {
            (false, _) => DeckInput::File,
            (true, DeckInput::File) => DeckInput::LIVE,
            (true, live) => live,
        }
    }

    /// Stores the deck's source and silences the engine to match.
    pub(crate) fn set_deck_input(&mut self, deck: usize, input: DeckInput) {
        self.deck_inputs[deck] = input;
        self.engine.set_deck_live_muted(deck, input.is_silenced());
    }

    /// Catches up with a source parameter written elsewhere. True when the deck changed.
    pub(crate) fn follow_deck_source(&mut self, deck: usize) -> bool {
        let input = self.deck_input(deck);
        let changed = input != self.deck_inputs[deck];
        if changed {
            self.set_deck_input(deck, input);
        }
        changed
    }

    pub fn deck_source_live(&self, deck: usize) -> bool {
        self.params.get_bool(ParamId::DECK_SOURCES[deck.min(1)])
    }

    /// Returns true when the deck is in LIVE mode and its LIVE ON/OFF power switch is ON.
    pub fn deck_live_is_on(&self, deck: usize) -> bool {
        matches!(self.deck_input(deck), DeckInput::Live { power: true, .. })
    }

    /// Whether MUTE is on, also while the input is OFF.
    pub fn deck_live_is_muted(&self, deck: usize) -> bool {
        matches!(self.deck_input(deck), DeckInput::Live { muted: true, .. })
    }
}
