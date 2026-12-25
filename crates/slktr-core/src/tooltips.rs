//! Tooltip text for every interactive control, with an English fallback for other locales.
//!
//! Faceplate labels stay in universal English. Only the tooltip text is localized.

use serde::{Deserialize, Serialize};

/// How much tooltip text the app shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TooltipMode {
    #[default]
    Detailed,
    Simple,
    Off,
}

impl TooltipMode {
    pub const ALL: [Self; 3] = [Self::Detailed, Self::Simple, Self::Off];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Detailed => "DETAILED",
            Self::Simple => "SIMPLE",
            Self::Off => "OFF",
        }
    }
}

/// Language of the tooltip text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Locale {
    #[default]
    En,
    Es,
}

impl Locale {
    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Es => "es",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooltipSpec {
    pub title: &'static str,
    pub detail: &'static str,
    pub shortcut: Option<&'static str>,
}

/// Declares [`TooltipId`] and [`TooltipId::ALL`] from one list, so they cannot drift apart.
macro_rules! tooltip_ids {
    ($($id:ident),+ $(,)?) => {
        /// One interactive control.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum TooltipId {
            $($id),+
        }

        impl TooltipId {
            pub const ALL: &'static [TooltipId] = &[$(Self::$id),+];
        }
    };
}

tooltip_ids! {
    // Header and layout
    HamburgerMenu, LayoutSingleDeck, LayoutDualDeck, ConsoleSelector, ConsoleSelectorSplit,
    ConsoleMaster, ThemeToggle, MidiLearn, AutoDjToggle, AutoDjSettings, MixToggle, MixSettings,
    FullscreenToggle, WindowMinimize, WindowMaximize, WindowClose, AudioMatrix, DvsScopeOpen,
    DvsEnableToggle, TooltipModeSelector, CheckUpdatesToggle, ResetLibrary, PresetMenu,
    SamplerToggle, KeyNotationToggle,
    // Decks
    DeckPlay, DeckCue, DeckSync, DeckKeyLock, DeckPitchFader, DeckPitchReset, DeckPitchRange,
    DeckNudgeBack, DeckNudgeForward, DeckWaveformZoomIn, DeckWaveformZoomOut, DeckBeatJumpBack,
    DeckBeatJumpForward, DeckBeatJumpSize, DeckAutoLoop, DeckLoopHalve, DeckLoopDouble,
    DeckLoopSize, DeckHotCue, DeckInstantDoubles, DeckSourceFile, DeckSourceLive, DeckDvsInt,
    DeckDvsAbs, DeckDvsRel, DeckDvsThru, DeckDvsCalibrate, DeckSwap, DeckHandoff, DeckLoadTrack,
    DeckEject, DeckVinylMode, DeckSlipMode, DeckQuantize, DeckReverse, DeckTrimGain,
    // Mixer
    MixerIsoHigh, MixerIsoMid, MixerIsoMidLow, MixerIsoLow, MixerIsoKill, MixerChannelGain,
    MixerChannelFader, MixerChannelCue, MixerChannelFxPunch, MixerChannelFxSend, MixerMasterGain,
    MixerBoothGain, MixerMicMute, MixerMicPtt, MixerMicGain, MixerMicTone, MixerMicFxSend,
    MixerPhonesGain, MixerCueMix, MixerSplitCue, MixerCrossfader, MixerCrossfaderCurve,
    MixerCrossfaderAssign,
    // Library, crates, queue and sampler
    LibrarySearch, LibrarySearchClear, LibraryAddFolder, LibraryQueueToggle, LibraryNewCrate,
    LibraryNewSmartCrate, LibraryCrateItem, LibraryAnalyze, LibrarySortColumn, QueueAutoDjNext,
    QueueClear, QueueRemoveItem, SamplerPad, SamplerPadClear, SamplerGain, SamplerBank,
    // Sound system FX rack
    FxTapeEchoToggle, FxTapeEchoTime, FxTapeEchoFeedback, FxTapeEchoMix, FxTapeEchoFilter,
    FxReverbToggle, FxReverbDecay, FxReverbDamp, FxReverbMix, FxDubFilterToggle, FxDubFilterFreq,
    FxDubFilterRes, FxDubFilterMode, FxAuxPunch, FxDubSirenTrigger, FxDubSirenFreq,
    FxDubSirenRate, FxDubSirenDepth, FxDubSirenMode, FxDeckAssign,
    // Footer and updates
    FooterRecordToggle, FooterRecordSave, FooterRecordDiscard, FooterStopAll, FooterUpdateBadge,
    // Modals
    AudioSettingsDevice, AudioSettingsSampleRate, AudioSettingsBufferSize,
    AudioSettingsChannelPair, AudioSettingsApply, AudioSettingsCancel, AudioSettingsRefresh,
    DvsScopeDeckSelect, DvsScopeFormatSelect, DvsScopeRiaaToggle, DvsScopeGainTrim,
    DvsScopeNoiseThreshold, DvsScopeCalibrate, DvsScopeClose, MidiLearnPresetPicker,
    MidiLearnPickupToggle, MidiLearnLedToggle, MidiLearnClearBinding, MidiLearnExit,
    SmartCrateAddRule, SmartCrateRemoveRule, SmartCrateSave, SmartCrateCancel, ExitModalCancel,
    ExitModalConfirm,
}

/// The tooltip for a control. Missing or blank localized entries fall back to English.
pub fn tooltip_for(id: TooltipId, locale: Locale) -> TooltipSpec {
    let localized = match locale {
        Locale::En => None,
        Locale::Es => es_spec(id),
    };
    localized
        .filter(|spec| !spec.title.is_empty() && !spec.detail.is_empty())
        .unwrap_or_else(|| en_spec(id))
}

const fn tip(title: &'static str, detail: &'static str) -> TooltipSpec {
    TooltipSpec {
        title,
        detail,
        shortcut: None,
    }
}

const fn key(title: &'static str, detail: &'static str, shortcut: &'static str) -> TooltipSpec {
    TooltipSpec {
        title,
        detail,
        shortcut: Some(shortcut),
    }
}

/// English text. The match has no wildcard arm, so a new control cannot be left without text.
fn en_spec(id: TooltipId) -> TooltipSpec {
    use TooltipId as Id;
    match id {
        Id::HamburgerMenu => tip("Main menu", "Open audio routing and general app options."),
        Id::LayoutSingleDeck => key("Single deck layout", "Show one large deck at a time.", "\\"),
        Id::LayoutDualDeck => key(
            "Dual deck layout",
            "Show Deck A and Deck B side by side.",
            "\\",
        ),
        Id::ConsoleSelector => tip(
            "Selector console",
            "Show the controls laid out for playing one record after another.",
        ),
        Id::ConsoleSelectorSplit => tip(
            "Split selector console",
            "Show the selector controls split between the two decks.",
        ),
        Id::ConsoleMaster => tip(
            "DJ console",
            "Show the mixer controls laid out for blending two decks.",
        ),
        Id::ThemeToggle => key("Change theme", "Open the color theme picker.", "/"),
        Id::MidiLearn => key(
            "MIDI learn",
            "Assign a button or knob on your controller to an app control.",
            "F6",
        ),
        Id::AutoDjToggle => tip(
            "AutoDJ on or off",
            "Let SLKTR load and mix the next track for you.",
        ),
        Id::AutoDjSettings => tip(
            "AutoDJ settings",
            "Choose how AutoDJ picks and mixes tracks.",
        ),
        Id::MixToggle => tip(
            "Automatic mix",
            "Turn automatic transitions between the decks on or off.",
        ),
        Id::MixSettings => tip(
            "Mix settings",
            "Choose the style and length of automatic transitions.",
        ),
        Id::FullscreenToggle => key(
            "Full screen",
            "Fill the whole screen, or return to a window.",
            "F11",
        ),
        Id::WindowMinimize => tip(
            "Minimize window",
            "Hide the window while the audio keeps playing.",
        ),
        Id::WindowMaximize => tip(
            "Maximize window",
            "Make the window fill the desktop, or restore its size.",
        ),
        Id::WindowClose => key("Close SLKTR", "Close the app and stop all audio.", "Alt+F4"),
        Id::AudioMatrix => tip(
            "Audio routing",
            "Choose which sound devices and channels SLKTR uses.",
        ),
        Id::DvsScopeOpen => tip(
            "Timecode scope",
            "Check the signal from your timecode records or players.",
        ),
        Id::DvsEnableToggle => tip(
            "Enable timecode vinyl",
            "Show the controls for playing tracks with timecode records.",
        ),
        Id::TooltipModeSelector => tip(
            "Tooltip detail",
            "Choose detailed tooltips, short tooltips, or none.",
        ),
        Id::CheckUpdatesToggle => tip(
            "Check for updates",
            "Look for a newer version of SLKTR when it starts.",
        ),
        Id::ResetLibrary => tip(
            "Reset library",
            "Remove all tracks and crates from the library, but keep your music files.",
        ),
        Id::PresetMenu => key(
            "Sound presets",
            "Save or recall a set of sound settings.",
            "F7",
        ),
        Id::SamplerToggle => key("Show sampler", "Open or close the sample pads.", "F2"),
        Id::KeyNotationToggle => tip(
            "Key notation",
            "Change how the musical key of each track is written.",
        ),

        Id::DeckPlay => key(
            "Play or pause",
            "Start or pause the track on this deck.",
            "Space (A), K (B)",
        ),
        Id::DeckCue => key(
            "Cue point",
            "Jump to the saved cue point, or hold Shift to save a new one.",
            "G (A), J (B); set: A, H",
        ),
        Id::DeckSync => tip("Sync tempo", "Match this deck's tempo to the other deck."),
        Id::DeckKeyLock => tip(
            "Key lock",
            "Keep the musical key the same when you change the tempo.",
        ),
        Id::DeckPitchFader => tip("Pitch fader", "Speed up or slow down this deck."),
        Id::DeckPitchReset => tip("Reset pitch", "Return this deck to its normal speed."),
        Id::DeckPitchRange => tip(
            "Pitch range",
            "Choose how far the pitch fader can change the speed.",
        ),
        Id::DeckNudgeBack => key(
            "Nudge back",
            "Hold to slow the deck briefly and line up the beats.",
            "[ (A), - (B)",
        ),
        Id::DeckNudgeForward => key(
            "Nudge forward",
            "Hold to speed the deck briefly and line up the beats.",
            "] (A), = (B)",
        ),
        Id::DeckWaveformZoomIn => tip(
            "Zoom in waveform",
            "See a shorter part of the track in more detail.",
        ),
        Id::DeckWaveformZoomOut => tip("Zoom out waveform", "See a longer part of the track."),
        Id::DeckBeatJumpBack => key(
            "Jump back",
            "Move back by the chosen number of beats.",
            "Ctrl+Left (A), Ctrl+Shift+Left (B)",
        ),
        Id::DeckBeatJumpForward => key(
            "Jump forward",
            "Move forward by the chosen number of beats.",
            "Ctrl+Right (A), Ctrl+Shift+Right (B)",
        ),
        Id::DeckBeatJumpSize => tip("Jump size", "Choose how many beats each jump moves."),
        Id::DeckAutoLoop => key(
            "Auto loop",
            "Repeat the chosen number of beats until you turn it off.",
            "L (A), O (B)",
        ),
        Id::DeckLoopHalve => tip(
            "Halve loop",
            "Make the loop half as long, or hold Shift to set its start.",
        ),
        Id::DeckLoopDouble => tip(
            "Double loop",
            "Make the loop twice as long, or hold Shift to set its end.",
        ),
        Id::DeckLoopSize => tip("Loop size", "Choose how many beats the loop lasts."),
        Id::DeckHotCue => tip("Hot cue", "Jump straight to a saved point in the track."),
        Id::DeckInstantDoubles => key(
            "Instant double",
            "Copy this track and its position to the other deck.",
            "Alt+Right (A), Alt+Left (B)",
        ),
        Id::DeckSourceFile => tip(
            "File source",
            "Play music files from your library on this deck.",
        ),
        Id::DeckSourceLive => tip(
            "Live source",
            "Send a connected turntable or player through this deck.",
        ),
        Id::DeckDvsInt => tip(
            "Internal control",
            "Control this deck in the app, without timecode.",
        ),
        Id::DeckDvsAbs => tip(
            "Absolute timecode",
            "Follow both the speed and the needle position on the timecode record.",
        ),
        Id::DeckDvsRel => tip(
            "Relative timecode",
            "Follow the record's speed, but ignore where you drop the needle.",
        ),
        Id::DeckDvsThru => tip(
            "Through mode",
            "Play the record or player connected to this deck as normal audio.",
        ),
        Id::DeckDvsCalibrate => tip(
            "Calibrate timecode",
            "Tune SLKTR to the signal from this deck's timecode.",
        ),
        Id::DeckSwap => tip(
            "Swap standby track",
            "Choose a different track to wait as the next one.",
        ),
        Id::DeckHandoff => key(
            "Hand off",
            "Mix from this deck to the next track now.",
            "F3 (A), F4 (B)",
        ),
        Id::DeckLoadTrack => key(
            "Load track",
            "Put the selected library track on this deck.",
            "Enter",
        ),
        Id::DeckEject => tip("Eject track", "Remove the track from this deck."),
        Id::DeckVinylMode => tip(
            "Vinyl mode",
            "Make the platter stop and scratch the sound like a record.",
        ),
        Id::DeckSlipMode => tip(
            "Slip mode",
            "Keep the track's time running while you loop or scratch.",
        ),
        Id::DeckQuantize => tip("Quantize", "Move cues and loops onto the nearest beat."),
        Id::DeckReverse => tip("Reverse", "Play this deck backwards."),
        Id::DeckTrimGain => tip(
            "Deck trim",
            "Adjust how loud this track is before the mixer.",
        ),

        Id::MixerIsoHigh => key(
            "High isolator",
            "Turn the high sounds up or down.",
            "V (A), Shift+V (B); hold to cut",
        ),
        Id::MixerIsoMid => key(
            "Mid isolator",
            "Turn the middle sounds up or down.",
            "C (A), Shift+C (B); hold to cut",
        ),
        Id::MixerIsoMidLow => key(
            "Low isolator",
            "Turn the bass up or down.",
            "X (A), Shift+X (B); hold to cut",
        ),
        Id::MixerIsoLow => key(
            "Sub isolator",
            "Turn the deepest bass up or down.",
            "Z (A), Shift+Z (B); hold to cut",
        ),
        Id::MixerIsoKill => key(
            "Cut band",
            "Silence this part of the sound, or bring it back.",
            "1-4 (A), 5-8 (B)",
        ),
        Id::MixerChannelGain => tip(
            "Channel gain",
            "Set how loud this channel is before its fader.",
        ),
        Id::MixerChannelFader => tip(
            "Channel fader",
            "Set how much of this channel goes to the speakers.",
        ),
        Id::MixerChannelCue => tip(
            "Headphone cue",
            "Hear this deck in your headphones before the crowd does.",
        ),
        Id::MixerChannelFxPunch => tip(
            "FX hold",
            "Hold to switch this deck's effects the other way for a moment.",
        ),
        Id::MixerChannelFxSend => tip(
            "FX on or off",
            "Choose whether this deck goes through the effects.",
        ),
        Id::MixerMasterGain => tip("Master volume", "Set how loud the main speakers are."),
        Id::MixerBoothGain => tip("Booth volume", "Set how loud the booth speakers are."),
        Id::MixerMicMute => tip("Mute microphone", "Switch the microphone off or on."),
        Id::MixerMicPtt => tip(
            "Push to talk",
            "Hold to open the microphone while you speak.",
        ),
        Id::MixerMicGain => tip("Microphone gain", "Set how loud your voice is."),
        Id::MixerMicTone => tip(
            "Microphone tone",
            "Make your voice sound darker or brighter.",
        ),
        Id::MixerMicFxSend => tip(
            "Microphone effects",
            "Set how much of your voice goes to the effects.",
        ),
        Id::MixerPhonesGain => tip("Headphone volume", "Set how loud your headphones are."),
        Id::MixerCueMix => tip(
            "Cue mix",
            "Balance the cued deck and the main mix in your headphones.",
        ),
        Id::MixerSplitCue => tip(
            "Split cue",
            "Hear the cue in one ear and the main mix in the other.",
        ),
        Id::MixerCrossfader => tip("Crossfader", "Move between the sound of Deck A and Deck B."),
        Id::MixerCrossfaderCurve => tip(
            "Crossfader curve",
            "Choose how sharply the crossfader changes from one deck to the other.",
        ),
        Id::MixerCrossfaderAssign => tip(
            "Crossfader side",
            "Choose which side of the crossfader controls this channel.",
        ),

        Id::LibrarySearch => key(
            "Search library",
            "Type to find tracks by name, artist or other details.",
            "Ctrl+F",
        ),
        Id::LibrarySearchClear => tip(
            "Clear search",
            "Empty the search box and show all tracks again.",
        ),
        Id::LibraryAddFolder => key(
            "Add music folder",
            "Choose a folder of music to add to the library.",
            "F8",
        ),
        Id::LibraryQueueToggle => key(
            "Show queue",
            "Open or close the list of tracks waiting to play.",
            "F12",
        ),
        Id::LibraryNewCrate => tip(
            "New crate",
            "Make an empty list where you can collect tracks.",
        ),
        Id::LibraryNewSmartCrate => tip(
            "New smart crate",
            "Make a crate that fills itself using rules you choose.",
        ),
        Id::LibraryCrateItem => key("Open crate", "Show the tracks in this crate.", "Up, Down"),
        Id::LibraryAnalyze => key(
            "Analyze tracks",
            "Find the tempo, key and loudness of your tracks.",
            "F10",
        ),
        Id::LibrarySortColumn => tip(
            "Sort tracks",
            "Click to sort by this column, then click again to reverse.",
        ),
        Id::QueueAutoDjNext => key(
            "Play next now",
            "Make AutoDJ start the transition to the next track now.",
            "F5",
        ),
        Id::QueueClear => tip("Clear queue", "Remove every track waiting in the queue."),
        Id::QueueRemoveItem => tip("Remove from queue", "Take this track out of the queue."),
        Id::SamplerPad => key(
            "Sample pad",
            "Play the sound on this pad.",
            "Q W E R T Y U I",
        ),
        Id::SamplerPadClear => tip("Clear pad", "Remove the sound from this pad."),
        Id::SamplerGain => tip("Sampler volume", "Set how loud the sample pads are."),
        Id::SamplerBank => tip("Sample bank", "Switch to another set of sample pads."),

        Id::FxTapeEchoToggle => tip("Tape echo", "Turn the repeating echo on or off."),
        Id::FxTapeEchoTime => tip("Echo time", "Set the gap between echo repeats."),
        Id::FxTapeEchoFeedback => tip("Echo feedback", "Set how many times the echo repeats."),
        Id::FxTapeEchoMix => tip("Echo level", "Set how loud the echo is."),
        Id::FxTapeEchoFilter => tip("Echo filter", "Choose which sounds are sent into the echo."),
        Id::FxReverbToggle => tip("Reverb", "Turn the room-like reverb on or off."),
        Id::FxReverbDecay => tip("Reverb length", "Set how long the reverb tail lasts."),
        Id::FxReverbDamp => tip("Reverb damping", "Soften the high sounds in the reverb."),
        Id::FxReverbMix => tip("Reverb level", "Set how loud the reverb is."),
        Id::FxDubFilterToggle => tip("Dub filter", "Turn the sweeping filter on or off."),
        Id::FxDubFilterFreq => tip(
            "Filter frequency",
            "Sweep the filter from low sounds to high sounds.",
        ),
        Id::FxDubFilterRes => tip("Filter resonance", "Make the filter sweep sound sharper."),
        Id::FxDubFilterMode => tip(
            "Filter type",
            "Choose which sounds the filter lets through.",
        ),
        Id::FxAuxPunch => key(
            "Effect punch",
            "Hold to send a short burst of sound into echo or reverb.",
            "D (echo), F (reverb)",
        ),
        Id::FxDubSirenTrigger => key("Dub siren", "Hold to play the siren.", "S"),
        Id::FxDubSirenFreq => tip("Siren pitch", "Set how high or low the siren sounds."),
        Id::FxDubSirenRate => tip("Siren speed", "Set how fast the siren wobbles."),
        Id::FxDubSirenDepth => tip("Siren depth", "Set how far the siren's pitch wobbles."),
        Id::FxDubSirenMode => tip("Siren sound", "Choose the shape of the siren sound."),
        Id::FxDeckAssign => tip(
            "Effects deck",
            "Choose which deck goes through the effects.",
        ),

        Id::FooterRecordToggle => key("Record mix", "Start or stop recording what you play.", "M"),
        Id::FooterRecordSave => tip("Save recording", "Keep the recording as a file."),
        Id::FooterRecordDiscard => tip("Discard recording", "Delete the recording you just made."),
        Id::FooterStopAll => key(
            "Stop all audio",
            "Stop every sound at once.",
            "Shift+Backspace",
        ),
        Id::FooterUpdateBadge => tip(
            "Update available",
            "Open the download page for the newer version.",
        ),

        Id::AudioSettingsDevice => tip("Sound device", "Choose the sound card or speakers to use."),
        Id::AudioSettingsSampleRate => tip(
            "Sample rate",
            "Choose how many audio samples the device handles each second.",
        ),
        Id::AudioSettingsBufferSize => tip(
            "Buffer size",
            "Use a smaller size for less delay, or a larger one to stop crackles.",
        ),
        Id::AudioSettingsChannelPair => tip(
            "Output channels",
            "Choose which pair of sockets on the device gets this sound.",
        ),
        Id::AudioSettingsApply => tip("Apply audio settings", "Use these audio choices now."),
        Id::AudioSettingsCancel => key(
            "Cancel audio changes",
            "Close without changing the audio settings.",
            "Esc",
        ),
        Id::AudioSettingsRefresh => {
            tip("Refresh devices", "Look again for connected sound devices.")
        }
        Id::DvsScopeDeckSelect => tip("Scope deck", "Choose which deck's timecode signal to view."),
        Id::DvsScopeFormatSelect => tip(
            "Timecode type",
            "Choose the kind of timecode record or CD you use.",
        ),
        Id::DvsScopeRiaaToggle => tip(
            "Phono correction",
            "Turn this on if the turntable is not connected through a phono input.",
        ),
        Id::DvsScopeGainTrim => tip(
            "Input trim",
            "Raise or lower the level of the timecode signal.",
        ),
        Id::DvsScopeNoiseThreshold => {
            tip("Noise threshold", "Ignore signals quieter than this level.")
        }
        Id::DvsScopeCalibrate => tip(
            "Calibrate signal",
            "Measure the timecode signal and set it up for you.",
        ),
        Id::DvsScopeClose => key("Close scope", "Close the timecode scope.", "Esc"),
        Id::MidiLearnPresetPicker => tip(
            "Controller preset",
            "Load or save a set of controller assignments.",
        ),
        Id::MidiLearnPickupToggle => tip(
            "Soft takeover",
            "Ignore a knob until it reaches the current value, to avoid jumps.",
        ),
        Id::MidiLearnLedToggle => tip(
            "Controller lights",
            "Let SLKTR switch the lights on your controller.",
        ),
        Id::MidiLearnClearBinding => key(
            "Clear assignment",
            "Remove the controller assignment from this control.",
            "Backspace",
        ),
        Id::MidiLearnExit => key(
            "Leave MIDI learn",
            "Finish assigning controls and return to normal use.",
            "Esc",
        ),
        Id::SmartCrateAddRule => tip(
            "Add rule",
            "Add another condition that tracks are checked against.",
        ),
        Id::SmartCrateRemoveRule => {
            tip("Remove rule", "Delete this condition from the smart crate.")
        }
        Id::SmartCrateSave => tip(
            "Save smart crate",
            "Keep these rules and show the matching tracks.",
        ),
        Id::SmartCrateCancel => key(
            "Cancel smart crate",
            "Close without saving your changes.",
            "Esc",
        ),
        Id::ExitModalCancel => key(
            "Keep SLKTR open",
            "Go back to the app without stopping the audio.",
            "Esc",
        ),
        Id::ExitModalConfirm => tip("Confirm exit", "Close SLKTR and stop all audio."),
    }
}

/// Spanish text. This is a starting sample; every other control falls back to English.
fn es_spec(id: TooltipId) -> Option<TooltipSpec> {
    use TooltipId as Id;
    match id {
        Id::DeckPlay => Some(key(
            "Reproducir o pausar",
            "Inicia o pausa la pista de este plato.",
            "Space (A), K (B)",
        )),
        Id::FooterStopAll => Some(key(
            "Detener todo el audio",
            "Detiene todos los sonidos a la vez.",
            "Shift+Backspace",
        )),
        Id::FullscreenToggle => Some(key(
            "Pantalla completa",
            "Ocupa toda la pantalla o vuelve a una ventana.",
            "F11",
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_control_has_text_in_every_locale() {
        assert_eq!(TooltipMode::default(), TooltipMode::Detailed);
        assert_eq!(Locale::default(), Locale::En);

        let unique: HashSet<_> = TooltipId::ALL.iter().collect();
        assert_eq!(unique.len(), TooltipId::ALL.len());

        for &id in TooltipId::ALL {
            for locale in [Locale::En, Locale::Es] {
                let spec = tooltip_for(id, locale);
                assert!(!spec.title.is_empty(), "{id:?} {locale:?}");
                assert!(!spec.detail.is_empty(), "{id:?} {locale:?}");
            }
            // A translation must not change or lose the keyboard shortcut.
            assert_eq!(
                tooltip_for(id, Locale::Es).shortcut,
                tooltip_for(id, Locale::En).shortcut,
                "{id:?}"
            );
        }
        assert_eq!(
            tooltip_for(TooltipId::DeckCue, Locale::Es),
            en_spec(TooltipId::DeckCue)
        );
    }
}
