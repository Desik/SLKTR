//! The central registry of console actions, their default keys and the user's key overrides.
//!
//! This module does not know about any UI toolkit: the app translates its own key events to
//! [`KeyChord`] at the boundary (Cmd counts as Ctrl there).

use crate::audio::dvs::DvsMode;
use crate::midi::mapping::MidiAction;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::hash::{Hash, Hasher};

/// Groups actions in settings lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionCategory {
    Transport,
    CuesAndLoops,
    MixerAndEq,
    FxAndSampler,
    LibraryAndNav,
    ViewAndSettings,
    System,
}

/// One thing the console can do. Decks are 0 (A) and 1 (B); slots, bands and pads count from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionId {
    // Transport. `PlayPause` acts on the active deck: the visible one in 1-deck mode, else A.
    PlayPause,
    DeckPlayPause(u8),
    DeckCueJump(u8),
    DeckCueSet(u8),
    DeckBackspin(u8),
    DeckNudgeBack(u8),
    DeckNudgeForward(u8),
    DeckSeekBack(u8),
    DeckSeekForward(u8),
    DeckBeatJumpBack(u8),
    DeckBeatJumpForward(u8),
    /// The number is the source deck.
    DeckInstantDouble(u8),
    DeckHandoff(u8),
    DeckSync(u8),
    DeckKeyLock(u8),
    ToggleAutoDj,
    TriggerMix,
    DeckDvsMode {
        deck: u8,
        mode: DvsMode,
    },
    // Loops and hot cues
    DeckLoopToggle(u8),
    DeckLoopAb(u8),
    DeckAutoLoop(u8),
    DeckHotCue {
        deck: u8,
        slot: u8,
    },
    // Mixer and EQ
    BandKillToggle {
        deck: u8,
        band: u8,
    },
    BandKillHold {
        deck: u8,
        band: u8,
    },
    CycleFilterMode,
    MicPtt,
    DeckCueMonitor(u8),
    ToggleSplitCue,
    // FX and sampler
    DeckFxHold(u8),
    SirenHold,
    EchoPunchHold,
    ReverbPunchHold,
    TapTempo,
    /// 0..=15
    SamplerPad(u8),
    SamplerStopPads,
    ToggleEcho,
    ToggleReverb,
    ToggleDubFilter,
    ToggleAuxPunch,
    ToggleDubSiren,
    ToggleMic,
    FxReturnKill,
    SirenLatch,
    MicMute,
    MicTalkover,
    EchoSync,
    EchoPingPong,
    EchoTimeMode,
    CycleReverbType,
    FilterRouting,
    FilterLfoSync,
    CycleFilterLfoWave,
    CycleSirenOscWave,
    CycleSirenLfoWave,
    // Library and AutoDJ
    LibrarySearchFocus,
    LibraryPrev,
    LibraryNext,
    LibraryLoadSelected,
    LibraryAddFolder,
    LibraryImportCrate,
    LibraryToggleAnalysis,
    LibraryToggleQueue,
    AutoDjNext,
    // Views and settings
    ToggleSettings,
    ToggleLibrary,
    ToggleFxConsole,
    ToggleSampler,
    ToggleMicPanel,
    ToggleLayoutMode,
    CycleSkin,
    ToggleMidiLearn,
    TogglePresetMenu,
    ToggleFullscreen,
    // System
    ToggleRecord,
    AddMarker,
    GlobalStop,
}

// `DvsMode` is not `Hash`; the stable id is unique per action, so it stands in for the value.
impl Hash for ActionId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.meta().stable_id.hash(state);
    }
}

macro_rules! key_codes {
    ($($code:ident => $name:literal,)*) => {
        /// A named key, independent of keyboard modifiers.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum KeyCode {
            $($code,)*
        }

        impl KeyCode {
            pub const ALL: &'static [KeyCode] = &[$(KeyCode::$code,)*];

            /// The name shown to the user.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$code => $name,)*
                }
            }
        }
    };
}

key_codes! {
    A => "A", B => "B", C => "C", D => "D", E => "E", F => "F", G => "G", H => "H", I => "I",
    J => "J", K => "K", L => "L", M => "M", N => "N", O => "O", P => "P", Q => "Q", R => "R",
    S => "S", T => "T", U => "U", V => "V", W => "W", X => "X", Y => "Y", Z => "Z",
    Digit0 => "0", Digit1 => "1", Digit2 => "2", Digit3 => "3", Digit4 => "4",
    Digit5 => "5", Digit6 => "6", Digit7 => "7", Digit8 => "8", Digit9 => "9",
    F1 => "F1", F2 => "F2", F3 => "F3", F4 => "F4", F5 => "F5", F6 => "F6",
    F7 => "F7", F8 => "F8", F9 => "F9", F10 => "F10", F11 => "F11", F12 => "F12",
    Space => "Space", Enter => "Enter", Escape => "Esc", Backspace => "Backspace",
    Delete => "Delete", Tab => "Tab", Up => "Up", Down => "Down", Left => "Left",
    Right => "Right", Home => "Home", End => "End", PageUp => "Page Up",
    PageDown => "Page Down", BracketLeft => "[", BracketRight => "]", Slash => "/",
    Backslash => "\\", Minus => "-", Equal => "=", Comma => ",", Period => ".",
    Semicolon => ";", Quote => "'", Backquote => "`",
}

/// A key with its modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyChord {
    pub code: KeyCode,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

impl KeyChord {
    /// The key on its own.
    pub const fn new(code: KeyCode) -> Self {
        Self {
            code,
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    pub const fn with_ctrl(mut self) -> Self {
        self.ctrl = true;
        self
    }

    pub const fn with_shift(mut self) -> Self {
        self.shift = true;
        self
    }

    pub const fn with_alt(mut self) -> Self {
        self.alt = true;
        self
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (held, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            if held {
                f.write_str(name)?;
            }
        }
        f.write_str(self.code.name())
    }
}

/// The fixed facts about one action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionMeta {
    pub id: ActionId,
    /// Saved in settings. For MIDI actions it is the canonical MIDI key without `action:`.
    pub stable_id: &'static str,
    /// English name for settings, the CLI and MIDI Learn.
    pub label: &'static str,
    pub category: ActionCategory,
    pub default_chord: Option<KeyChord>,
    /// Press and release both matter.
    pub momentary: bool,
    /// A held key may run the action again.
    pub allow_repeat: bool,
}

impl ActionMeta {
    const fn new(
        id: ActionId,
        stable_id: &'static str,
        label: &'static str,
        category: ActionCategory,
    ) -> Self {
        Self {
            id,
            stable_id,
            label,
            category,
            default_chord: None,
            momentary: false,
            allow_repeat: false,
        }
    }

    const fn key(mut self, chord: KeyChord) -> Self {
        self.default_chord = Some(chord);
        self
    }

    const fn held(mut self) -> Self {
        self.momentary = true;
        self
    }

    const fn repeats(mut self) -> Self {
        self.allow_repeat = true;
        self
    }
}

const fn plain(code: KeyCode) -> KeyChord {
    KeyChord::new(code)
}

const fn ctrl(code: KeyCode) -> KeyChord {
    KeyChord::new(code).with_ctrl()
}

const fn shift(code: KeyCode) -> KeyChord {
    KeyChord::new(code).with_shift()
}

const fn alt(code: KeyCode) -> KeyChord {
    KeyChord::new(code).with_alt()
}

/// Every action, in the order settings lists show them.
const REGISTRY: &[ActionMeta] = {
    use ActionCategory::{
        CuesAndLoops as Cues, FxAndSampler as Fx, LibraryAndNav as Library, MixerAndEq as Mixer,
        System, Transport, ViewAndSettings as View,
    };
    use ActionId as Id;
    use KeyCode as K;

    const fn row(
        id: ActionId,
        stable_id: &'static str,
        label: &'static str,
        category: ActionCategory,
    ) -> ActionMeta {
        ActionMeta::new(id, stable_id, label, category)
    }

    macro_rules! dvs {
        ($deck:literal, $mode:ident, $stable:literal, $label:literal) => {
            row(
                Id::DeckDvsMode {
                    deck: $deck,
                    mode: DvsMode::$mode,
                },
                $stable,
                $label,
                Transport,
            )
        };
    }
    macro_rules! hot_cue {
        ($deck:literal, $slot:literal, $stable:literal, $label:literal) => {
            row(
                Id::DeckHotCue {
                    deck: $deck,
                    slot: $slot,
                },
                $stable,
                $label,
                Cues,
            )
        };
    }
    macro_rules! kill {
        ($deck:literal, $band:literal, $stable:literal, $label:literal) => {
            row(
                Id::BandKillToggle {
                    deck: $deck,
                    band: $band,
                },
                $stable,
                $label,
                Mixer,
            )
        };
    }
    macro_rules! kill_hold {
        ($deck:literal, $band:literal, $stable:literal, $label:literal) => {
            row(
                Id::BandKillHold {
                    deck: $deck,
                    band: $band,
                },
                $stable,
                $label,
                Mixer,
            )
            .held()
        };
    }
    macro_rules! pad {
        ($pad:literal, $stable:literal, $label:literal) => {
            row(Id::SamplerPad($pad), $stable, $label, Fx)
        };
    }

    &[
        // Transport
        row(Id::PlayPause, "play_pause", "Play and pause", Transport).key(plain(K::Space)),
        row(
            Id::DeckPlayPause(0),
            "deck_play_pause:a",
            "Deck A play and pause",
            Transport,
        ),
        row(
            Id::DeckPlayPause(1),
            "deck_play_pause:b",
            "Deck B play and pause",
            Transport,
        )
        .key(plain(K::K)),
        row(Id::DeckCueJump(0), "deck_cue:a", "Deck A cue", Transport).key(plain(K::G)),
        row(Id::DeckCueJump(1), "deck_cue:b", "Deck B cue", Transport).key(plain(K::J)),
        row(
            Id::DeckCueSet(0),
            "deck_cue_set:a",
            "Deck A set cue",
            Transport,
        )
        .key(plain(K::A)),
        row(
            Id::DeckCueSet(1),
            "deck_cue_set:b",
            "Deck B set cue",
            Transport,
        )
        .key(plain(K::H)),
        row(
            Id::DeckBackspin(0),
            "deck_a_rewind",
            "Deck A rewind",
            Transport,
        )
        .key(plain(K::P)),
        row(
            Id::DeckBackspin(1),
            "deck_b_rewind",
            "Deck B rewind",
            Transport,
        )
        .key(shift(K::P)),
        row(
            Id::DeckNudgeBack(0),
            "deck_nudge_back:a",
            "Deck A nudge back",
            Transport,
        )
        .key(plain(K::BracketLeft))
        .held(),
        row(
            Id::DeckNudgeBack(1),
            "deck_nudge_back:b",
            "Deck B nudge back",
            Transport,
        )
        .key(plain(K::Minus))
        .held(),
        row(
            Id::DeckNudgeForward(0),
            "deck_nudge_forward:a",
            "Deck A nudge forward",
            Transport,
        )
        .key(plain(K::BracketRight))
        .held(),
        row(
            Id::DeckNudgeForward(1),
            "deck_nudge_forward:b",
            "Deck B nudge forward",
            Transport,
        )
        .key(plain(K::Equal))
        .held(),
        row(
            Id::DeckSeekBack(0),
            "deck_seek_back:a",
            "Deck A seek back",
            Transport,
        )
        .key(plain(K::Left))
        .repeats(),
        row(
            Id::DeckSeekBack(1),
            "deck_seek_back:b",
            "Deck B seek back",
            Transport,
        )
        .key(shift(K::Left))
        .repeats(),
        row(
            Id::DeckSeekForward(0),
            "deck_seek_forward:a",
            "Deck A seek forward",
            Transport,
        )
        .key(plain(K::Right))
        .repeats(),
        row(
            Id::DeckSeekForward(1),
            "deck_seek_forward:b",
            "Deck B seek forward",
            Transport,
        )
        .key(shift(K::Right))
        .repeats(),
        row(
            Id::DeckBeatJumpBack(0),
            "deck_beat_jump_back:a",
            "Deck A beat jump back",
            Transport,
        )
        .key(ctrl(K::Left))
        .repeats(),
        row(
            Id::DeckBeatJumpBack(1),
            "deck_beat_jump_back:b",
            "Deck B beat jump back",
            Transport,
        )
        .key(ctrl(K::Left).with_shift())
        .repeats(),
        row(
            Id::DeckBeatJumpForward(0),
            "deck_beat_jump_forward:a",
            "Deck A beat jump forward",
            Transport,
        )
        .key(ctrl(K::Right))
        .repeats(),
        row(
            Id::DeckBeatJumpForward(1),
            "deck_beat_jump_forward:b",
            "Deck B beat jump forward",
            Transport,
        )
        .key(ctrl(K::Right).with_shift())
        .repeats(),
        row(
            Id::DeckInstantDouble(0),
            "deck_instant_double:a",
            "Deck A instant double",
            Transport,
        )
        .key(alt(K::Right)),
        row(
            Id::DeckInstantDouble(1),
            "deck_instant_double:b",
            "Deck B instant double",
            Transport,
        )
        .key(alt(K::Left)),
        row(
            Id::DeckHandoff(0),
            "deck_handoff:a",
            "Deck A next track",
            Transport,
        )
        .key(plain(K::F3)),
        row(
            Id::DeckHandoff(1),
            "deck_handoff:b",
            "Deck B next track",
            Transport,
        )
        .key(plain(K::F4)),
        row(Id::DeckSync(0), "deck_sync:a", "Deck A sync", Transport),
        row(Id::DeckSync(1), "deck_sync:b", "Deck B sync", Transport),
        row(
            Id::DeckKeyLock(0),
            "deck_key_lock:a",
            "Deck A key lock",
            Transport,
        ),
        row(
            Id::DeckKeyLock(1),
            "deck_key_lock:b",
            "Deck B key lock",
            Transport,
        ),
        row(
            Id::ToggleAutoDj,
            "toggle_autodj",
            "AutoDJ on or off",
            Transport,
        ),
        row(Id::TriggerMix, "trigger_mix", "Mix", Transport),
        dvs!(0, Int, "dvs_mode:a:int", "Deck A INT"),
        dvs!(0, Abs, "dvs_mode:a:abs", "Deck A ABS"),
        dvs!(0, Rel, "dvs_mode:a:rel", "Deck A REL"),
        dvs!(0, Thru, "dvs_mode:a:thru", "Deck A THRU"),
        dvs!(1, Int, "dvs_mode:b:int", "Deck B INT"),
        dvs!(1, Abs, "dvs_mode:b:abs", "Deck B ABS"),
        dvs!(1, Rel, "dvs_mode:b:rel", "Deck B REL"),
        dvs!(1, Thru, "dvs_mode:b:thru", "Deck B THRU"),
        // Loops and hot cues
        row(Id::DeckLoopToggle(0), "deck_loop:a", "Deck A loop", Cues).key(plain(K::L)),
        row(Id::DeckLoopToggle(1), "deck_loop:b", "Deck B loop", Cues).key(plain(K::O)),
        row(Id::DeckLoopAb(0), "deck_loop_ab:a", "Deck A A/B loop", Cues).key(shift(K::L)),
        row(Id::DeckLoopAb(1), "deck_loop_ab:b", "Deck B A/B loop", Cues).key(shift(K::O)),
        row(
            Id::DeckAutoLoop(0),
            "deck_auto_loop:a",
            "Deck A auto loop",
            Cues,
        )
        .key(plain(K::N)),
        row(
            Id::DeckAutoLoop(1),
            "deck_auto_loop:b",
            "Deck B auto loop",
            Cues,
        )
        .key(shift(K::N)),
        hot_cue!(0, 0, "hot_cue:a:1", "Deck A hot cue 1"),
        hot_cue!(0, 1, "hot_cue:a:2", "Deck A hot cue 2"),
        hot_cue!(0, 2, "hot_cue:a:3", "Deck A hot cue 3"),
        hot_cue!(0, 3, "hot_cue:a:4", "Deck A hot cue 4"),
        hot_cue!(1, 0, "hot_cue:b:1", "Deck B hot cue 1"),
        hot_cue!(1, 1, "hot_cue:b:2", "Deck B hot cue 2"),
        hot_cue!(1, 2, "hot_cue:b:3", "Deck B hot cue 3"),
        hot_cue!(1, 3, "hot_cue:b:4", "Deck B hot cue 4"),
        // Mixer and EQ
        kill!(0, 0, "band_kill:a:1", "Deck A sub kill").key(plain(K::Digit1)),
        kill!(0, 1, "band_kill:a:2", "Deck A bass kill").key(plain(K::Digit2)),
        kill!(0, 2, "band_kill:a:3", "Deck A mids kill").key(plain(K::Digit3)),
        kill!(0, 3, "band_kill:a:4", "Deck A tops kill").key(plain(K::Digit4)),
        kill!(1, 0, "band_kill:b:1", "Deck B sub kill").key(plain(K::Digit5)),
        kill!(1, 1, "band_kill:b:2", "Deck B bass kill").key(plain(K::Digit6)),
        kill!(1, 2, "band_kill:b:3", "Deck B mids kill").key(plain(K::Digit7)),
        kill!(1, 3, "band_kill:b:4", "Deck B tops kill").key(plain(K::Digit8)),
        kill_hold!(0, 0, "band_kill_hold:a:1", "Deck A sub kill (hold)").key(plain(K::Z)),
        kill_hold!(0, 1, "band_kill_hold:a:2", "Deck A bass kill (hold)").key(plain(K::X)),
        kill_hold!(0, 2, "band_kill_hold:a:3", "Deck A mids kill (hold)").key(plain(K::C)),
        kill_hold!(0, 3, "band_kill_hold:a:4", "Deck A tops kill (hold)").key(plain(K::V)),
        kill_hold!(1, 0, "band_kill_hold:b:1", "Deck B sub kill (hold)").key(shift(K::Z)),
        kill_hold!(1, 1, "band_kill_hold:b:2", "Deck B bass kill (hold)").key(shift(K::X)),
        kill_hold!(1, 2, "band_kill_hold:b:3", "Deck B mids kill (hold)").key(shift(K::C)),
        kill_hold!(1, 3, "band_kill_hold:b:4", "Deck B tops kill (hold)").key(shift(K::V)),
        row(
            Id::CycleFilterMode,
            "cycle_filter_mode",
            "Filter mode",
            Mixer,
        ),
        row(Id::MicPtt, "mic_ptt", "Mic push to talk", Mixer).held(),
        row(
            Id::DeckCueMonitor(0),
            "deck_cue_monitor:a",
            "Deck A headphone cue",
            Mixer,
        ),
        row(
            Id::DeckCueMonitor(1),
            "deck_cue_monitor:b",
            "Deck B headphone cue",
            Mixer,
        ),
        row(Id::ToggleSplitCue, "toggle_split_cue", "Split cue", Mixer),
        // FX and sampler
        row(Id::DeckFxHold(0), "deck_fx_hold:a", "Deck A FX hold", Fx).held(),
        row(Id::DeckFxHold(1), "deck_fx_hold:b", "Deck B FX hold", Fx).held(),
        row(Id::SirenHold, "siren_hold", "Dub siren", Fx)
            .key(plain(K::S))
            .held(),
        row(Id::EchoPunchHold, "echo_punch_hold", "Echo punch", Fx)
            .key(plain(K::D))
            .held(),
        row(Id::ReverbPunchHold, "reverb_punch_hold", "Reverb punch", Fx)
            .key(plain(K::F))
            .held(),
        row(Id::TapTempo, "tap_tempo", "Tap tempo", Fx).key(plain(K::B)),
        pad!(0, "trigger_pad:1", "Pad 1 trigger").key(plain(K::Q)),
        pad!(1, "trigger_pad:2", "Pad 2 trigger").key(plain(K::W)),
        pad!(2, "trigger_pad:3", "Pad 3 trigger").key(plain(K::E)),
        pad!(3, "trigger_pad:4", "Pad 4 trigger").key(plain(K::R)),
        pad!(4, "trigger_pad:5", "Pad 5 trigger").key(plain(K::T)),
        pad!(5, "trigger_pad:6", "Pad 6 trigger").key(plain(K::Y)),
        pad!(6, "trigger_pad:7", "Pad 7 trigger").key(plain(K::U)),
        pad!(7, "trigger_pad:8", "Pad 8 trigger").key(plain(K::I)),
        pad!(8, "trigger_pad:9", "Pad 9 trigger").key(shift(K::Q)),
        pad!(9, "trigger_pad:10", "Pad 10 trigger").key(shift(K::W)),
        pad!(10, "trigger_pad:11", "Pad 11 trigger").key(shift(K::E)),
        pad!(11, "trigger_pad:12", "Pad 12 trigger").key(shift(K::R)),
        pad!(12, "trigger_pad:13", "Pad 13 trigger").key(shift(K::T)),
        pad!(13, "trigger_pad:14", "Pad 14 trigger").key(shift(K::Y)),
        pad!(14, "trigger_pad:15", "Pad 15 trigger").key(shift(K::U)),
        pad!(15, "trigger_pad:16", "Pad 16 trigger").key(shift(K::I)),
        row(
            Id::SamplerStopPads,
            "sampler_stop_pads",
            "Stop all pads",
            Fx,
        ),
        row(Id::ToggleEcho, "toggle_echo", "Tape echo on or off", Fx),
        row(Id::ToggleReverb, "toggle_reverb", "Reverb on or off", Fx),
        row(
            Id::ToggleDubFilter,
            "toggle_dub_filter",
            "Dub filter on or off",
            Fx,
        ),
        row(
            Id::ToggleAuxPunch,
            "toggle_aux_punch",
            "Aux punch on or off",
            Fx,
        ),
        row(
            Id::ToggleDubSiren,
            "toggle_dub_siren",
            "Dub siren on or off",
            Fx,
        ),
        row(Id::ToggleMic, "toggle_mic", "Mic on or off", Fx),
        row(Id::FxReturnKill, "fx_return_kill", "Effects kill", Fx),
        row(Id::SirenLatch, "siren_latch", "Siren latch", Fx),
        row(Id::MicMute, "mic_mute", "Mic mute", Fx),
        row(Id::MicTalkover, "mic_talkover", "Mic talkover", Fx),
        row(Id::EchoSync, "echo_sync", "Echo sync", Fx),
        row(Id::EchoPingPong, "echo_ping_pong", "Ping-pong echo", Fx),
        row(Id::EchoTimeMode, "echo_time_mode", "Echo TAPE or CLEAN", Fx),
        row(Id::CycleReverbType, "cycle_reverb_type", "Reverb type", Fx),
        row(Id::FilterRouting, "filter_routing", "Filter routing", Fx),
        row(Id::FilterLfoSync, "filter_lfo_sync", "Filter LFO sync", Fx),
        row(
            Id::CycleFilterLfoWave,
            "cycle_filter_lfo_wave",
            "Filter LFO wave",
            Fx,
        ),
        row(
            Id::CycleSirenOscWave,
            "cycle_siren_osc_wave",
            "Siren wave",
            Fx,
        ),
        row(
            Id::CycleSirenLfoWave,
            "cycle_siren_lfo_wave",
            "Siren LFO shape",
            Fx,
        ),
        // Library and AutoDJ
        row(
            Id::LibrarySearchFocus,
            "library_search",
            "Search the library",
            Library,
        )
        .key(ctrl(K::F)),
        row(Id::LibraryPrev, "crate_prev", "Previous crate", Library)
            .key(plain(K::Up))
            .repeats(),
        row(Id::LibraryNext, "crate_next", "Next crate", Library)
            .key(plain(K::Down))
            .repeats(),
        row(
            Id::LibraryLoadSelected,
            "crate_load_selected",
            "Load the selected track",
            Library,
        )
        .key(plain(K::Enter)),
        row(
            Id::LibraryAddFolder,
            "library_add_folder",
            "Add a music folder",
            Library,
        )
        .key(plain(K::F8)),
        row(
            Id::LibraryImportCrate,
            "library_import_crate",
            "Import and export",
            Library,
        )
        .key(plain(K::F9)),
        row(
            Id::LibraryToggleAnalysis,
            "library_analysis",
            "Start or stop analysis",
            Library,
        )
        .key(plain(K::F10)),
        row(
            Id::LibraryToggleQueue,
            "library_queue",
            "Show or hide the queue",
            Library,
        )
        .key(plain(K::F12)),
        row(Id::AutoDjNext, "autodj_next", "AutoDJ next track", Library).key(plain(K::F5)),
        // Views and settings
        row(
            Id::ToggleSettings,
            "toggle_settings",
            "Show or hide settings",
            View,
        )
        .key(ctrl(K::Comma)),
        // The MIDI name of this action is older than the label.
        row(
            Id::ToggleLibrary,
            "crate_toggle",
            "Show or hide crates",
            View,
        )
        .key(plain(K::Tab)),
        row(
            Id::ToggleFxConsole,
            "toggle_fx_console",
            "Show or hide FX",
            View,
        )
        .key(plain(K::F1)),
        row(
            Id::ToggleSampler,
            "toggle_sampler",
            "Show or hide the sampler",
            View,
        )
        .key(plain(K::F2)),
        row(
            Id::ToggleMicPanel,
            "toggle_mic_panel",
            "Show or hide the mic",
            View,
        ),
        row(
            Id::ToggleLayoutMode,
            "toggle_layout",
            "Switch 1-deck and 2-deck",
            View,
        )
        .key(plain(K::Backslash)),
        row(Id::CycleSkin, "cycle_skin", "Next skin", View).key(plain(K::Slash)),
        row(Id::ToggleMidiLearn, "toggle_midi_learn", "MIDI Learn", View).key(plain(K::F6)),
        row(
            Id::TogglePresetMenu,
            "toggle_preset_menu",
            "Sound preset menu",
            View,
        )
        .key(plain(K::F7)),
        row(
            Id::ToggleFullscreen,
            "toggle_fullscreen",
            "Full screen",
            View,
        )
        .key(plain(K::F11)),
        // System
        row(Id::ToggleRecord, "toggle_record", "Recording", System).key(plain(K::M)),
        row(
            Id::AddMarker,
            "add_marker",
            "Add a recording marker",
            System,
        )
        .key(shift(K::M)),
        row(Id::GlobalStop, "global_stop", "Stop everything", System).key(shift(K::Backspace)),
    ]
};

/// Every action, in registry order.
pub fn all_actions() -> impl Iterator<Item = ActionId> {
    REGISTRY.iter().map(|meta| meta.id)
}

fn midi_deck(deck: usize) -> Option<u8> {
    (deck < 2).then_some(deck as u8)
}

impl ActionId {
    /// Brings out-of-range numbers to the last valid one, as the console does with deck numbers.
    fn clamped(self) -> Self {
        let d = |deck: u8| deck.min(1);
        match self {
            Self::DeckPlayPause(deck) => Self::DeckPlayPause(d(deck)),
            Self::DeckCueJump(deck) => Self::DeckCueJump(d(deck)),
            Self::DeckCueSet(deck) => Self::DeckCueSet(d(deck)),
            Self::DeckBackspin(deck) => Self::DeckBackspin(d(deck)),
            Self::DeckNudgeBack(deck) => Self::DeckNudgeBack(d(deck)),
            Self::DeckNudgeForward(deck) => Self::DeckNudgeForward(d(deck)),
            Self::DeckSeekBack(deck) => Self::DeckSeekBack(d(deck)),
            Self::DeckSeekForward(deck) => Self::DeckSeekForward(d(deck)),
            Self::DeckBeatJumpBack(deck) => Self::DeckBeatJumpBack(d(deck)),
            Self::DeckBeatJumpForward(deck) => Self::DeckBeatJumpForward(d(deck)),
            Self::DeckInstantDouble(deck) => Self::DeckInstantDouble(d(deck)),
            Self::DeckHandoff(deck) => Self::DeckHandoff(d(deck)),
            Self::DeckSync(deck) => Self::DeckSync(d(deck)),
            Self::DeckKeyLock(deck) => Self::DeckKeyLock(d(deck)),
            Self::DeckCueMonitor(deck) => Self::DeckCueMonitor(d(deck)),
            Self::DeckDvsMode { deck, mode } => Self::DeckDvsMode {
                deck: d(deck),
                mode,
            },
            Self::DeckLoopToggle(deck) => Self::DeckLoopToggle(d(deck)),
            Self::DeckLoopAb(deck) => Self::DeckLoopAb(d(deck)),
            Self::DeckAutoLoop(deck) => Self::DeckAutoLoop(d(deck)),
            Self::DeckHotCue { deck, slot } => Self::DeckHotCue {
                deck: d(deck),
                slot: slot.min(3),
            },
            Self::BandKillToggle { deck, band } => Self::BandKillToggle {
                deck: d(deck),
                band: band.min(3),
            },
            Self::BandKillHold { deck, band } => Self::BandKillHold {
                deck: d(deck),
                band: band.min(3),
            },
            Self::DeckFxHold(deck) => Self::DeckFxHold(d(deck)),
            Self::SamplerPad(pad) => Self::SamplerPad(pad.min(15)),
            other => other,
        }
    }

    /// The registry entry. An out-of-range number gives the entry of the last valid one.
    pub fn meta(&self) -> ActionMeta {
        let id = self.clamped();
        // The registry holds every clamped value; a test walks all of them.
        REGISTRY
            .iter()
            .copied()
            .find(|meta| meta.id == id)
            .expect("every action is registered")
    }

    pub fn from_stable_id(stable_id: &str) -> Option<ActionId> {
        REGISTRY
            .iter()
            .find(|meta| meta.stable_id == stable_id)
            .map(|meta| meta.id)
    }

    /// The MIDI action that does the same, if MIDI has one.
    pub fn to_midi_action(&self) -> Option<MidiAction> {
        if *self != self.clamped() {
            return None;
        }
        Some(match *self {
            Self::PlayPause => MidiAction::PlayPause,
            Self::DeckPlayPause(deck) => MidiAction::DeckPlayPause(deck.into()),
            Self::DeckCueJump(deck) => MidiAction::DeckCue(deck.into()),
            Self::DeckBackspin(0) => MidiAction::DeckARewind,
            Self::DeckBackspin(_) => MidiAction::DeckBRewind,
            Self::ToggleRecord => MidiAction::ToggleRecord,
            Self::AddMarker => MidiAction::AddMarker,
            Self::TapTempo => MidiAction::TapTempo,
            Self::SamplerPad(pad) => MidiAction::TriggerPad(pad.into()),
            Self::CycleFilterMode => MidiAction::CycleFilterMode,
            Self::LibraryPrev => MidiAction::CratePrev,
            Self::LibraryNext => MidiAction::CrateNext,
            Self::LibraryLoadSelected => MidiAction::CrateLoadSelected,
            Self::ToggleLibrary => MidiAction::CrateToggle,
            Self::GlobalStop => MidiAction::GlobalStop,
            Self::DeckFxHold(deck) => MidiAction::DeckFxHold(deck.into()),
            Self::MicPtt => MidiAction::MicPtt,
            Self::DeckHotCue { deck, slot } => MidiAction::HotCue {
                deck: deck.into(),
                slot: slot.into(),
            },
            Self::DeckDvsMode { deck, mode } => MidiAction::DeckDvsMode {
                deck: deck.into(),
                mode,
            },
            _ => return None,
        })
    }

    /// `None` only for a deck, slot or pad number that does not exist.
    pub fn from_midi_action(action: MidiAction) -> Option<ActionId> {
        Some(match action {
            MidiAction::PlayPause => Self::PlayPause,
            MidiAction::DeckPlayPause(deck) => Self::DeckPlayPause(midi_deck(deck)?),
            MidiAction::DeckCue(deck) => Self::DeckCueJump(midi_deck(deck)?),
            MidiAction::DeckARewind => Self::DeckBackspin(0),
            MidiAction::DeckBRewind => Self::DeckBackspin(1),
            MidiAction::ToggleRecord => Self::ToggleRecord,
            MidiAction::AddMarker => Self::AddMarker,
            MidiAction::TapTempo => Self::TapTempo,
            MidiAction::TriggerPad(pad) if pad < crate::audio::sampler::PAD_COUNT => {
                Self::SamplerPad(pad as u8)
            }
            MidiAction::TriggerPad(_) => return None,
            MidiAction::CycleFilterMode => Self::CycleFilterMode,
            MidiAction::CratePrev => Self::LibraryPrev,
            MidiAction::CrateNext => Self::LibraryNext,
            MidiAction::CrateLoadSelected => Self::LibraryLoadSelected,
            MidiAction::CrateToggle => Self::ToggleLibrary,
            MidiAction::GlobalStop => Self::GlobalStop,
            MidiAction::DeckFxHold(deck) => Self::DeckFxHold(midi_deck(deck)?),
            MidiAction::MicPtt => Self::MicPtt,
            MidiAction::HotCue { deck, slot } if slot < 4 => Self::DeckHotCue {
                deck: midi_deck(deck)?,
                slot: slot as u8,
            },
            MidiAction::HotCue { .. } => return None,
            MidiAction::DeckDvsMode { deck, mode } => Self::DeckDvsMode {
                deck: midi_deck(deck)?,
                mode,
            },
        })
    }
}

/// The user's changes to the default keys. Only the changes are saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KeybindMap {
    /// Stable id to chord. `None` means the user removed the key.
    #[serde(default, deserialize_with = "saved_overrides")]
    pub overrides: BTreeMap<String, Option<KeyChord>>,
}

/// Drops entries that cannot be read, such as a key from a newer version, so that one bad entry
/// does not refuse the whole settings file.
fn saved_overrides<'de, D>(deserializer: D) -> Result<BTreeMap<String, Option<KeyChord>>, D::Error>
where
    D: Deserializer<'de>,
{
    let saved = BTreeMap::<String, serde_json::Value>::deserialize(deserializer)?;
    Ok(saved
        .into_iter()
        .filter_map(|(id, value)| Some((id, serde_json::from_value(value).ok()?)))
        .collect())
}

impl KeybindMap {
    /// The key that runs `id` now.
    pub fn chord_for(&self, id: ActionId) -> Option<KeyChord> {
        let meta = id.meta();
        match self.overrides.get(meta.stable_id) {
            Some(&chord) => chord,
            None => meta.default_chord,
        }
    }

    /// The action `chord` runs. If a hand-edited file gives two actions one key, a user override
    /// wins over a default.
    pub fn action_for(&self, chord: KeyChord) -> Option<ActionId> {
        self.holders(chord).next()
    }

    /// Every action on `chord`: overrides first, then defaults, each in registry order.
    fn holders(&self, chord: KeyChord) -> impl Iterator<Item = ActionId> + '_ {
        [true, false].into_iter().flat_map(move |overridden| {
            REGISTRY
                .iter()
                .filter(move |meta| {
                    self.overrides.contains_key(meta.stable_id) == overridden
                        && self.chord_for(meta.id) == Some(chord)
                })
                .map(|meta| meta.id)
        })
    }

    /// The other action that already uses `chord`.
    pub fn conflict_for(&self, target: ActionId, chord: KeyChord) -> Option<ActionId> {
        let target = target.meta().id;
        self.holders(chord).find(|&id| id != target)
    }

    /// Gives `target` the key `chord`, or no key for `None`, and returns the action that had it.
    /// With `swap_conflict` that action takes `target`'s old key; without it, it loses its key.
    pub fn rebind(
        &mut self,
        target: ActionId,
        chord: Option<KeyChord>,
        swap_conflict: bool,
    ) -> Option<ActionId> {
        let previous = self.chord_for(target);
        let conflict = chord.and_then(|chord| self.conflict_for(target, chord));
        if let Some(chord) = chord {
            self.unbind_others(target, chord);
        }
        self.assign(target, chord);
        if swap_conflict
            && previous != chord
            && let Some(other) = conflict
        {
            self.assign(other, previous);
        }
        conflict
    }

    /// Restores the default key of `target`. Any other action on that key loses it.
    pub fn reset_action(&mut self, target: ActionId) {
        let meta = target.meta();
        self.overrides.remove(meta.stable_id);
        if let Some(chord) = meta.default_chord {
            self.unbind_others(meta.id, chord);
        }
    }

    pub fn reset_all(&mut self) {
        self.overrides.clear();
    }

    /// The key of `id` as text, for tooltips and settings.
    pub fn format_label(&self, id: ActionId) -> Option<String> {
        self.chord_for(id).map(|chord| chord.to_string())
    }

    fn unbind_others(&mut self, target: ActionId, chord: KeyChord) {
        while let Some(other) = self.conflict_for(target, chord) {
            self.assign(other, None);
        }
    }

    fn assign(&mut self, id: ActionId, chord: Option<KeyChord>) {
        let meta = id.meta();
        if chord == meta.default_chord {
            self.overrides.remove(meta.stable_id);
        } else {
            self.overrides.insert(meta.stable_id.to_owned(), chord);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::mapping::LearnTarget;
    use std::collections::HashSet;

    fn midi_actions() -> Vec<MidiAction> {
        let mut actions = vec![
            MidiAction::PlayPause,
            MidiAction::DeckARewind,
            MidiAction::DeckBRewind,
            MidiAction::ToggleRecord,
            MidiAction::AddMarker,
            MidiAction::TapTempo,
            MidiAction::CycleFilterMode,
            MidiAction::CratePrev,
            MidiAction::CrateNext,
            MidiAction::CrateLoadSelected,
            MidiAction::CrateToggle,
            MidiAction::GlobalStop,
            MidiAction::MicPtt,
        ];
        actions.extend((0..crate::audio::sampler::PAD_COUNT).map(MidiAction::TriggerPad));
        for deck in 0..2 {
            actions.extend([
                MidiAction::DeckPlayPause(deck),
                MidiAction::DeckCue(deck),
                MidiAction::DeckFxHold(deck),
            ]);
            actions.extend((0..4).map(|slot| MidiAction::HotCue { deck, slot }));
            actions.extend(
                [DvsMode::Int, DvsMode::Abs, DvsMode::Rel, DvsMode::Thru]
                    .map(|mode| MidiAction::DeckDvsMode { deck, mode }),
            );
        }
        actions
    }

    #[test]
    fn action_ids_default_keys_and_midi_actions_are_stable() {
        {
            // Ids and default keys are unique.
            let mut ids = HashSet::new();
            let mut stable_ids = HashSet::new();
            let mut chords = HashSet::new();
            for id in all_actions() {
                let meta = id.meta();
                assert_eq!(meta.id, id);
                assert!(ids.insert(id), "{id:?} is listed twice");
                assert!(stable_ids.insert(meta.stable_id), "{}", meta.stable_id);
                assert_eq!(ActionId::from_stable_id(meta.stable_id), Some(id));
                let json = serde_json::to_string(&id).unwrap();
                assert_eq!(serde_json::from_str::<ActionId>(&json).unwrap(), id);
                if let Some(chord) = meta.default_chord {
                    assert!(chords.insert(chord), "{chord} is used twice");
                }
            }
        }
        {
            // Every midi action round trips with its saved name.
            for action in midi_actions() {
                let id = ActionId::from_midi_action(action).expect("action is registered");
                assert_eq!(id.to_midi_action(), Some(action));
                assert_eq!(
                    LearnTarget::Action(action).canonical_key(),
                    format!("action:{}", id.meta().stable_id)
                );
                assert_eq!(id.meta().momentary, action.is_momentary(), "{action:?}");
            }
            let with_midi = all_actions()
                .filter(|id| id.to_midi_action().is_some())
                .count();
            assert_eq!(with_midi, midi_actions().len());
            assert_eq!(
                ActionId::from_midi_action(MidiAction::DeckCue(2)),
                None::<ActionId>
            );
            assert_eq!(ActionId::DeckPlayPause(2).to_midi_action(), None);
        }
    }

    #[test]
    fn keybind_overrides_rebind_and_round_trip() {
        {
            // Overrides replace and remove default keys.
            let mut map = KeybindMap::default();
            let space = KeyChord::new(KeyCode::Space);
            let free = ctrl(KeyCode::Y);
            assert_eq!(map.chord_for(ActionId::PlayPause), Some(space));
            assert_eq!(map.action_for(space), Some(ActionId::PlayPause));

            assert_eq!(map.rebind(ActionId::PlayPause, Some(free), false), None);
            assert_eq!(map.action_for(free), Some(ActionId::PlayPause));
            assert_eq!(map.action_for(space), None);

            map.rebind(ActionId::PlayPause, None, false);
            assert_eq!(map.chord_for(ActionId::PlayPause), None);
            assert_eq!(map.format_label(ActionId::PlayPause), None);
            assert_eq!(map.action_for(free), None);

            map.reset_action(ActionId::PlayPause);
            assert_eq!(map, KeybindMap::default());
        }
        {
            // Rebinding a used key swaps or takes it.
            let record = plain(KeyCode::M);
            let stop = shift(KeyCode::Backspace);
            let mut map = KeybindMap::default();
            assert_eq!(
                map.conflict_for(ActionId::ToggleRecord, stop),
                Some(ActionId::GlobalStop)
            );
            assert_eq!(map.conflict_for(ActionId::GlobalStop, stop), None);

            assert_eq!(
                map.rebind(ActionId::ToggleRecord, Some(stop), true),
                Some(ActionId::GlobalStop)
            );
            assert_eq!(map.chord_for(ActionId::ToggleRecord), Some(stop));
            assert_eq!(map.chord_for(ActionId::GlobalStop), Some(record));

            map.reset_all();
            assert_eq!(
                map.rebind(ActionId::ToggleRecord, Some(stop), false),
                Some(ActionId::GlobalStop)
            );
            assert_eq!(map.chord_for(ActionId::GlobalStop), None);
            assert_eq!(map.action_for(record), None);

            // Restoring a default takes the key back, so one key never runs two actions.
            map.reset_action(ActionId::GlobalStop);
            assert_eq!(map.action_for(stop), Some(ActionId::GlobalStop));
            assert_eq!(map.chord_for(ActionId::ToggleRecord), None);
            map.reset_all();
            assert_eq!(map, KeybindMap::default());
        }
        {
            // Saved keys round trip and skip unreadable entries.
            let mut map = KeybindMap::default();
            map.rebind(ActionId::PlayPause, Some(ctrl(KeyCode::Y)), false);
            map.rebind(ActionId::GlobalStop, None, false);
            let json = serde_json::to_string(&map).unwrap();
            assert_eq!(serde_json::from_str::<KeybindMap>(&json).unwrap(), map);

            let saved: KeybindMap = serde_json::from_str(
                r#"{"overrides":{"play_pause":{"code":"future_key"},"global_stop":null,
                "tap_tempo":{"code":"digit9"}}}"#,
            )
            .unwrap();
            assert_eq!(
                saved.chord_for(ActionId::PlayPause),
                Some(plain(KeyCode::Space))
            );
            assert_eq!(saved.chord_for(ActionId::GlobalStop), None);
            assert_eq!(
                saved.chord_for(ActionId::TapTempo),
                Some(plain(KeyCode::Digit9))
            );
            assert_eq!(
                serde_json::from_str::<KeybindMap>("{}").unwrap(),
                KeybindMap::default()
            );
        }
    }
}
