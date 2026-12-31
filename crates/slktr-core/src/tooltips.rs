//! Tooltip text for every interactive control, with an English fallback for other locales.
//!
//! Faceplate labels stay in universal English. Only the tooltip text is localized.

use serde::{Deserialize, Serialize};

#[path = "tooltips_es.rs"]
mod tooltips_es;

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
    HamburgerMenu, LayoutSingleDeck, LayoutDualDeck, ConsoleSelector,
    ConsoleMaster, ThemeToggle, MidiLearn, KeybindModeToggle, AutoDjToggle, AutoDjSettings, MixToggle, MixNow, MixSettings,
    WindowMinimize, WindowMaximize, WindowClose, AudioMatrix, DvsScopeOpen,
    DvsEnableToggle, TooltipModeSelector, LanguageSelector, CheckUpdatesToggle, ResetLibrary,
    CareScan, CareAudit, CareMerge, CareRelink, CareFormat, CareBackup, CareRestore,
    PresetMenu, SamplerToggle, HelpManual, WaveformMode, WaveformStyle, WaveformColorPreset,
    IsolatorMode, KeyNotation,
    // Decks
    DeckPlay, DeckCue, DeckSync, DeckKeyLock, DeckPitchFader, DeckPitchReset, DeckPitchRange,
    DeckNudgeBack, DeckNudgeForward, DeckBeatJumpBack, DeckBeatJumpForward, DeckBeatJumpSize,
    DeckAutoLoop, DeckLoopHalve, DeckLoopDouble, DeckHotCue, DeckInstantDoubles, DeckSourceFile,
    DeckSourceLive, DeckDvsMode, DeckDvsInt, DeckDvsAbs, DeckDvsRel, DeckDvsThru, DeckDvsCalibrate,
    DeckDvsSignal, DeckDvsRelock, DeckSwap, DeckHandoff, DeckLoadTrack, DeckQuantize,
    DeckTrimGain, DeckKnobGain, DeckKnobVol, DeckHiddenFader, DeckLiveRiaa,
    // Mixer
    MixerIsoHigh, MixerIsoMid, MixerIsoMidLow, MixerIsoLow, MixerIsoBand, MixerIsoKill,
    MixerChannelGain, MixerChannelFader, MixerChannelCue, MixerChannelFxPunch, MixerChannelFxSend, MixerMasterGain,
    MixerMicPower, MixerMicMute, MixerMicPtt, MixerMicGain, MixerMicTone, MixerMicFxSend, MixerMicPitch, MixerMicVoice, MixerLimiterGr, MixerPhonesGain,
    MixerCueMix, MixerSplitCue, MixerCrossfader, MixerCrossfaderCurve,
    // Library, crates, queue and sampler
    LibrarySearch, LibrarySearchClear, LibraryAddFolder, LibraryEnterTarget, LibraryRelink,
    LibraryBpmMultiplier, LibraryQueueToggle, LibraryNewCrate, LibraryNewSmartCrate,
    LibraryCrateItem, LibraryAnalyze, LibrarySortColumn, QueueAutoDjNext, QueueClear,
    QueueClearPlayed, QueueRemoveItem, SamplerPad, SamplerPadClear, SamplerGain, SamplerBank,
    // Sound system FX rack
    FxTapeEchoToggle, FxTapeEchoTime, FxTapeEchoFeedback, FxTapeEchoMix, FxTapeEchoFilter,
    FxTapeEchoModeTape, FxTapeEchoModeClean,
    FxReverbToggle, FxReverbDecay, FxReverbDamp, FxReverbMix, FxDubFilterToggle, FxDubFilterFreq,
    FxDubFilterRes, FxDubFilterMode, FxDubFilterDrive, FxDubFilterLfoRate, FxDubFilterLfoDepth,
    FxDubFilterMix, FxDubFilterLfoSync, FxDubFilterLfoWave, FxAuxPunch, FxDubSirenTrigger, FxDubSirenFreq,
    FxDubSirenRate, FxDubSirenDepth, FxDubSirenMode, FxPresetStepPill,
    // Footer and updates
    FooterRecordToggle, FooterRecordSave, FooterRecordDiscard, FooterRecordMark, FooterExportProgress,
    FooterStopAll, FooterUpdateBadge,
    // Modals
    AudioSettingsDevice, AudioSettingsSampleRate, AudioSettingsBufferSize,
    AudioSettingsChannelPair, AudioSettingsApply, AudioSettingsCancel, AudioSettingsRefresh,
    AudioAsioRescan, AudioAsioFlexAsio, AudioAsioAsio4All, AudioAsioGuide,
    AudioBackendWasapi, AudioBackendAsio, AudioBackendAsioLocked, AudioBackendAsioSdk,
    DvsScopeDeckSelect, DvsScopeFormatSelect, DvsScopeRiaaToggle, DvsScopeGainTrim,
    DvsScopeNoiseThreshold, DvsScopeCalibrate, DvsStickerLockSet, DvsStickerLockReset,
    SettingsClose, MidiLearnPresetPicker,
    MidiLearnPickupToggle, MidiLearnLedToggle, MidiLearnClearBinding, MidiLearnExit,
    SmartCrateAddRule, SmartCrateRemoveRule, SmartCrateSave, SmartCrateCancel, ExitModalCancel,
    ExitModalConfirm, PresetReplace,
    ExportClose, ExportStems, ExportMain, ExportMp3, ExportTrim, ExportLevel, ExportLists,
    ExportStart, ExportHide, ExportCancel, ExportKeep, ExportMore, ExportDeleteOriginal,
    ExportListEdit, ExportListRemove,
    TransferOpen, TransferClose, TransferSearch, TransferFile, TransferFolder, TransferReview,
    TransferReimport, TransferMerge, TransferMirror, TransferNetwork, TransferImport,
    TransferCancel, TransferHide, TransferWhat, TransferFormat, TransferPaths, TransferCues,
    TransferExport,
    RecordMultitrack, RecordQuickSave, RecordTrackSeconds,
}

/// Localized tooltip entry without English fallback, when a translation exists for `locale`.
pub fn localized_spec(id: TooltipId, locale: Locale) -> Option<TooltipSpec> {
    match locale {
        Locale::En => Some(en_spec(id)),
        Locale::Es => tooltips_es::es_spec(id),
    }
}

/// The tooltip for a control. Missing or blank localized entries fall back to English.
pub fn tooltip_for(id: TooltipId, locale: Locale) -> TooltipSpec {
    localized_spec(id, locale)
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
        Id::HamburgerMenu => tip("Settings", "Open or close Settings."),
        Id::KeybindModeToggle => tip(
            "Key mode",
            "Click a highlighted control, then press the key you want for it.",
        ),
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
        Id::ConsoleMaster => tip(
            "DJ console",
            "Show the mixer controls laid out for blending two decks.",
        ),
        Id::ThemeToggle => key("Change theme", "Choose a color skin from the list.", "/"),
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
        Id::MixNow => tip("Mix now", "Mix to the next track now."),
        Id::MixSettings => tip(
            "Mix settings",
            "Choose the style and length of automatic transitions.",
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
        Id::LanguageSelector => tip(
            "Tooltip language",
            "Choose English or Spanish for the on-screen tooltips.",
        ),
        Id::CheckUpdatesToggle => tip(
            "Check for updates",
            "Look for a newer version of SLKTR once a day.",
        ),
        Id::HelpManual => tip("Help / Manual", "Open the SLKTR manual in your browser."),
        Id::CareScan => tip(
            "Scan library",
            "Check files, library links and cached artwork.",
        ),
        Id::CareAudit => tip(
            "Deep audio audit",
            "Check audio bandwidth without changing your files.",
        ),
        Id::CareMerge => tip(
            "Merge duplicates",
            "Review duplicate entries before combining their data.",
        ),
        Id::CareRelink => tip(
            "Smart relink",
            "Search a folder for missing tracks and review matches.",
        ),
        Id::CareFormat => tip(
            "Backup format",
            "Save new backups as one ZIP archive or as a folder.",
        ),
        Id::CareBackup => tip(
            "Create backup",
            "Save the library and settings without copying music files.",
        ),
        Id::CareRestore => tip(
            "Restore backup",
            "Review a backup before replacing the library and settings.",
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

        Id::DeckPlay => key(
            "Play or pause",
            "Start or pause the track on this deck.",
            "Space (A), K (B)",
        ),
        Id::DeckCue => key(
            "Cue point",
            "Jump to the saved cue point. Shift+Click, or press the set key, to save a new one.",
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
            "Repeat the chosen number of beats until you turn it off. Shift+Click repeats the whole track.",
            "N (A), Shift+N (B); whole track: L, O",
        ),
        Id::DeckLoopHalve => tip(
            "Halve loop",
            "Make the loop half as long, or hold Shift to set its start.",
        ),
        Id::DeckLoopDouble => tip(
            "Double loop",
            "Make the loop twice as long, or hold Shift to set its end.",
        ),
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
        Id::DeckDvsMode => tip(
            "DVS mode",
            "Shows this deck's current mode. Click to choose INT, ABS, REL or THRU.",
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
            "Open the timecode scope and calibration, or press CAL in the waveform alert when the signal is lost. You can also click the signal meter in the second deck row.",
        ),
        Id::DeckDvsSignal => tip(
            "Timecode signal",
            "Shows the live signal quality bar while the timecode is locked, or an unlit bar when idle, stopped or the signal is lost. Click to open the DVS scope and calibration.",
        ),
        Id::DeckDvsRelock => tip(
            "Re-lock timecode",
            "Press RE-LOCK in the waveform alert to leave FALLBACK INT and follow the timecode record again.",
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
        Id::DeckQuantize => tip("Quantize", "Move cues and loops onto the nearest beat."),
        Id::DeckTrimGain => tip(
            "Deck trim",
            "Adjust how loud this track is before the isolator and headphones.",
        ),
        Id::DeckKnobGain => tip(
            "Knob shows trim",
            "Use this knob for the level before the isolator and headphones.",
        ),
        Id::DeckKnobVol => tip(
            "Knob shows volume",
            "Use this knob as the deck's volume, the same as A VOL or B VOL.",
        ),
        Id::DeckHiddenFader => tip(
            "Hidden channel fader is down",
            "This deck's volume is turned down and its fader is not on screen. You still hear the deck at full level in your headphones.",
        ),
        Id::DeckLiveRiaa => tip(
            "Phono correction",
            "Turn it on only if the turntable goes straight into a line input. Leave it off with a phono input or preamp, or the bass is far too loud.",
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
        Id::MixerIsoBand => tip("Isolator band", "Turn this part of the sound up or down."),
        Id::MixerIsoKill => key(
            "Cut band",
            "Silence this part of the sound, or bring it back.",
            "1-4 (A), 5-8 (B)",
        ),
        Id::MixerChannelGain => tip(
            "Channel gain",
            "Set how loud this channel is before the isolator and headphones.",
        ),
        Id::MixerChannelFader => tip(
            "Channel fader",
            "Set how much of this channel goes to the speakers. It works after the headphone cue, and 0 dB is at the top.",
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
        Id::MixerMicPower => tip(
            "Microphone on or off",
            "Turn the microphone channel on or off.",
        ),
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
        Id::MixerMicPitch => tip(
            "Microphone pitch",
            "Shift your voice down or up in semitones. 0 st leaves it unchanged.",
        ),
        Id::MixerMicVoice => tip(
            "Voice filter",
            "Blend in a megaphone sound on your voice. 0% leaves it unchanged.",
        ),
        Id::MixerLimiterGr => tip(
            "Limiter gain reduction",
            "Lights from the top when the master limiter turns peaks down. Dark means no limiting.",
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
        Id::LibraryEnterTarget => key(
            "Enter target",
            "Choose which deck loads the selected track when you press the load key. Click to switch decks.",
            "Enter",
        ),
        Id::LibraryRelink => tip(
            "Relink missing tracks",
            "Choose the folder where your music is now. SLKTR looks for every missing track by its file name.",
        ),
        Id::LibraryBpmMultiplier => tip(
            "BPM half or double",
            "Correct a tempo that SLKTR found at half or double speed. Sync and loops use it too.",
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
        Id::QueueClearPlayed => tip(
            "Clear played tracks",
            "Let AutoDJ pick tracks marked PLAYED again.",
        ),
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
        Id::FxTapeEchoModeTape => tip(
            "TAPE echo time",
            "Time changes bend the pitch of the repeats, like a tape machine.",
        ),
        Id::FxTapeEchoModeClean => tip(
            "CLEAN echo time",
            "Time changes crossfade the repeats without bending their pitch.",
        ),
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
        Id::FxDubFilterDrive => tip(
            "Filter drive",
            "Push the sound into the filter for a warm, rough tone.",
        ),
        Id::FxDubFilterLfoRate => tip(
            "Sweep speed",
            "Set how fast the filter moves by itself. With SYNC on, set the number of beats.",
        ),
        Id::FxDubFilterLfoDepth => tip(
            "Sweep depth",
            "Set how far the filter moves by itself. At zero it stays still.",
        ),
        Id::FxDubFilterMix => tip(
            "Filter mix",
            "Blend the clean sound with the filtered sound.",
        ),
        Id::FxDubFilterLfoSync => tip("Sweep sync", "Lock the filter sweep to the beat."),
        Id::FxDubFilterLfoWave => tip(
            "Sweep shape",
            "Choose how the filter moves: smooth, straight, rising or in jumps.",
        ),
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
        Id::FxPresetStepPill => tip(
            "FX preset",
            "Click to choose a preset. Right-click or use the scroll wheel to cycle presets; Shift+Right-click goes back.",
        ),

        Id::FooterRecordToggle => key("Record mix", "Start or stop recording what you play.", "M"),
        Id::FooterRecordSave => tip(
            "Save recording",
            "Choose which files to make from the recording. With Quick Save on, SLKTR makes them at once.",
        ),
        Id::FooterRecordDiscard => tip("Discard recording", "Delete the recording you just made."),
        Id::FooterRecordMark => key(
            "Mark this moment",
            "Add a marker to the tracklist. Use it for vinyl and live inputs.",
            "Shift+M",
        ),
        Id::FooterExportProgress => tip(
            "Export",
            "See how far the export is, or cancel it. You can keep mixing.",
        ),
        Id::TransferOpen => tip(
            "Import and export",
            "Bring in or hand over a library of another DJ program.",
        ),
        Id::TransferClose => tip("Close", "An import or export goes on."),
        Id::TransferSearch => tip(
            "Search again",
            "Looks where DJ programs keep their libraries. Never on the network.",
        ),
        Id::TransferFile => tip(
            "Choose a file",
            "XML, NML, M3U8, a Serato crate or a database.",
        ),
        Id::TransferFolder => tip(
            "Choose a folder",
            "A _Serato_, Engine or Traktor folder, or a USB drive.",
        ),
        Id::TransferReview => tip("Review", "See what changes before you import."),
        Id::TransferReimport => tip("Import again", "Adds and updates. Removes nothing."),
        Id::TransferMerge => tip("Merge", "Adds and updates. Removes nothing."),
        Id::TransferMirror => tip(
            "Mirror",
            "Also removes what this source brought in and no longer has.",
        ),
        Id::TransferNetwork => tip(
            "Network files",
            "SLKTR opens files on another computer only if you agree.",
        ),
        Id::TransferImport => tip(
            "Import",
            "Saves a backup first. Your music files stay as they are.",
        ),
        Id::TransferCancel => tip("Cancel", "Changes nothing more."),
        Id::TransferHide => tip("Hide", "The bottom line tells when it is ready."),
        Id::TransferWhat => tip(
            "What to export",
            "The whole library, or some crates with their tracks.",
        ),
        Id::TransferFormat => tip("Format", "The DJ program that reads the export."),
        Id::TransferPaths => tip("Paths", "How a playlist file points to the music."),
        Id::TransferCues => tip(
            "Cues in music files",
            "Serato reads cues from the music files. There is no undo.",
        ),
        Id::TransferExport => tip(
            "Export",
            "Writes files for another DJ program and checks them.",
        ),
        Id::ExportClose => tip("Close", "The recording stays. A running export goes on."),
        Id::ExportStems => tip(
            "Audio to export",
            "Music Only and Mic are recorded before the master effects and limiter.",
        ),
        Id::ExportMain => tip(
            "Full quality",
            "The file to keep or edit. FLAC is smaller than WAV and sounds the same.",
        ),
        Id::ExportMp3 => tip(
            "MP3",
            "A small file to share. V0 is smaller than 320 kbps and sounds about the same.",
        ),
        Id::ExportTrim => tip(
            "Trim silence",
            "Cut the silence before the first sound and after the last one.",
        ),
        Id::ExportLevel => tip(
            "Highest level",
            "KEEP changes the level only to prevent clipping. The others set the loudest moment to this level.",
        ),
        Id::ExportLists => tip(
            "Tracklist files",
            "CUE for players, TXT for Mixcloud and YouTube, JSON for other programs.",
        ),
        Id::ExportStart => tip(
            "Export",
            "Make the files and check them. The original stays until you delete it.",
        ),
        Id::ExportHide => tip("Hide", "Go back to the mix. The export goes on."),
        Id::ExportCancel => tip(
            "Cancel export",
            "Stop and remove the unfinished files. The recording stays.",
        ),
        Id::ExportKeep => tip(
            "Keep original",
            "Close, and leave the original recording waiting.",
        ),
        Id::ExportMore => tip("Export more", "Make other files from the same recording."),
        Id::ExportDeleteOriginal => tip(
            "Delete original",
            "Delete the original recording from your disk. The exported files stay. You cannot undo this.",
        ),
        Id::ExportListEdit => tip(
            "Change the name",
            "Write it as Artist - Title. The audio stays the same.",
        ),
        Id::ExportListRemove => tip(
            "Leave out or put back",
            "Take this line out of the tracklist, or put it back. The audio stays the same.",
        ),
        Id::RecordMultitrack => tip("Multitrack", "A change counts from the next recording."),
        Id::RecordQuickSave => tip(
            "Quick Save",
            "The original is deleted only after every file is checked.",
        ),
        Id::RecordTrackSeconds => tip(
            "Add to tracklist after",
            "How long the audience must hear a track before it goes on the tracklist.",
        ),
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
            "SLKTR runs at 44.1 or 48 kHz. Use the rate your interface is set to. Most music files are 44.1 kHz. Changing it restarts the audio for a moment.",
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
        Id::AudioSettingsCancel => tip(
            "Undo unapplied changes",
            "Go back to the audio settings in use now.",
        ),
        Id::AudioSettingsRefresh => {
            tip("Refresh devices", "Look again for connected sound devices.")
        }
        Id::AudioAsioRescan => tip(
            "Rescan ASIO drivers",
            "Look again in the Windows registry for installed ASIO drivers.",
        ),
        Id::AudioAsioFlexAsio => tip(
            "FlexASIO guide",
            "Open the official FlexASIO page in your browser. SLKTR never downloads or installs drivers.",
        ),
        Id::AudioAsioAsio4All => tip(
            "ASIO4ALL guide",
            "Open the official ASIO4ALL page in your browser. SLKTR never downloads or installs drivers.",
        ),
        Id::AudioAsioGuide => tip(
            "ASIO setup guide",
            "Open the SLKTR audio setup guide in your browser.",
        ),
        Id::AudioBackendWasapi => tip(
            "WASAPI audio backend",
            "Use Windows Audio (WASAPI) for output devices.",
        ),
        Id::AudioBackendAsio => tip(
            "ASIO audio backend",
            "Switch output devices to ASIO for low latency. SLKTR loads only the driver you choose.",
        ),
        Id::AudioBackendAsioLocked => tip(
            "ASIO unavailable in this build",
            "This binary is WASAPI-only and requires an ASIO-enabled build to switch to ASIO.",
        ),
        Id::AudioBackendAsioSdk => tip(
            "ASIO (Steinberg SDK)",
            "Use ASIO through the classic Steinberg SDK backend. Try it if a driver does not work with ASIO.",
        ),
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
        Id::DvsStickerLockSet => tip(
            "Set Sticker Lock",
            "Use the current locked record position as the zero point for ABS timecode.",
        ),
        Id::DvsStickerLockReset => tip(
            "Reset Sticker Lock",
            "Return the ABS timecode zero point to the start of the record.",
        ),
        Id::SettingsClose => key(
            "Close settings",
            "Close Settings and go back to the app.",
            "Esc",
        ),
        Id::MidiLearnPresetPicker => {
            tip("Controller preset", "Load a set of controller assignments.")
        }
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
        Id::PresetReplace => tip(
            "Replace user preset",
            "Saving replaces the sound preset you saved before. Cancel keeps it.",
        ),
        Id::WaveformMode => tip(
            "Waveform color mode",
            "Switch between single-color mono waveforms and 3-band low/mid/high color.",
        ),
        Id::WaveformStyle => tip(
            "Waveform drawing style",
            "Switch between a smooth continuous silhouette and classic vertical bars.",
        ),
        Id::WaveformColorPreset => tip(
            "Waveform color preset",
            "Choose the 3-band and stem color palette used on deck waveforms.",
        ),
        Id::IsolatorMode => tip(
            "Isolator mode",
            "Choose the sound bands of both decks. System has four bands and the most boost, Club has four bands, and Standard has three bands and a filter.",
        ),
        Id::KeyNotation => tip(
            "Key notation",
            "Choose how SLKTR shows musical keys: STANDARD, CAMELOT or OPEN KEY.",
        ),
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
            let en = en_spec(id);
            assert!(!en.title.trim().is_empty(), "{id:?} En title");
            assert!(!en.detail.trim().is_empty(), "{id:?} En detail");

            let es = localized_spec(id, Locale::Es)
                .unwrap_or_else(|| panic!("{id:?} is missing a Locale::Es entry"));
            assert!(!es.title.trim().is_empty(), "{id:?} Es title");
            assert!(!es.detail.trim().is_empty(), "{id:?} Es detail");
            assert_ne!(
                (es.title, es.detail),
                (en.title, en.detail),
                "{id:?} Es entry must not silently copy English"
            );
            // A translation must not change or lose the keyboard shortcut.
            assert_eq!(es.shortcut, en.shortcut, "{id:?}");
            assert_eq!(tooltip_for(id, Locale::Es), es, "{id:?}");
        }
    }
}
