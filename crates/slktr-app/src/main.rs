#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(all(feature = "hot", not(debug_assertions)))]
compile_error!(
    "the `hot` feature is for development builds only; do not enable it in release builds"
);

pub(crate) use slktr_core::{
    analysis, art_cache, crate_list, db, drop_files, importers, library, midi, params, preset,
    sample_kit, smart_crate, track_meta,
};
mod audio;
mod autodj;
mod config_io;
#[cfg(test)]
mod cross_feature_tests;
#[cfg(test)]
mod deck_load_tests;
mod deck_source;
#[cfg(test)]
mod deck_source_tests;
mod diagnostics;
mod dvs;
mod held;
#[cfg(test)]
mod held_tests;
mod ipc_host;
#[cfg(test)]
mod ipc_tests;
mod library_care;
#[cfg(test)]
mod library_controls_tests;
mod library_io;
#[cfg(test)]
mod library_io_tests;
mod midi_host;
mod overlays;
mod recording;
mod sample_loads;
#[cfg(debug_assertions)]
mod staging;
mod transfer;
#[cfg(test)]
mod transfer_tests;
mod ui;
mod view;

#[cfg(test)]
mod verification_tests;

use crate::analysis::{AnalysisRequest, AnalysisWorker};
use crate::art_cache::ArtCache;
#[cfg(test)]
use crate::crate_list::CrateEntry;
use crate::crate_list::{
    CrateList, CrateReference, CrateRow, CrateScanResult, CrateSort, DEFAULT_BPM_WINDOW_PCT,
    VirtualTrackId, scan_folder,
};
use crate::db::{LibraryDb, LibrarySnapshot};
use crate::drop_files::{
    DropAction, DropBatch, DropHover, DropTarget, PendingDeckDrop, SUPPORTED_AUDIO_LABEL,
    TrackDragPayload, TrackDropTarget, accepts_audio_file, accepts_folder_or_audio, plan_drop,
    summarize_paths, target_label,
};
#[cfg(test)]
use crate::track_meta::BeatGrid;
use crate::track_meta::{
    ArtResolver, BpmMultiplier, FileFingerprint, GRID_NUDGE_SECONDS, HOT_CUE_SLOTS, HotCue,
    ImportedCrate, KeyNotation, TrackAnalysis, TrackAnalysisCache, path_cache_key,
};
use audio::capture::CaptureState;
use audio::clock::{ClockFrame, MASTER_NONE};
use audio::deck_load::{DeckLoad, DeckLoadSource};
use audio::input::{
    DEFAULT_LIVE_BUFFER_MS, DEFAULT_LIVE_WIDTH_PCT, INPUT_WAVEFORM_BINS, MAX_LIVE_BUFFER_MS,
    MAX_LIVE_HPF_HZ, MIN_LIVE_BUFFER_MS, MIN_LIVE_HPF_HZ,
};
use audio::meter::MeterFrame;
use audio::sampler::{PAD_COUNT, PadPlayMode};
use audio::tape_echo::division_seconds;
use audio::{Engine, InputDeviceInfo, OutputDevice};
use deck_source::DeckInput;
use held::{HeldControl, HeldControls};
use library_io::{
    LibraryIo, LibraryJob, LibraryResult, LibraryStore, ValidationBatch, library_target,
    open_library,
};
#[cfg(test)]
use midi::mapping::Dispatch;
use midi::mapping::{LearnSession, LearnTarget, MappingTable, MidiAction};
use midi::{MidiEvent, MidiHub};
use overlays::{Editor, Modal, Popover};
use params::{IsolatorMode, NUDGE_PERCENT, ParamId, ParamStore};
use preset::{
    AppSettings, ConsoleMode, DeckKnobMode, LayoutMode, ModuleKind, PhonesOutput, SoundPreset,
    Theme, factory_presets,
};
use rune::{
    AppSpec, CloseResponse, Key, KeyEvent, Live, LiveRev, LiveText, QuitResponse, TextEdit, Tx,
};
use sample_loads::SampleLoads;
use slktr_core::actions::{ActionCategory, ActionId, KeyChord, KeyCode};
use slktr_core::audio::dvs::DvsMode;
use slktr_core::audio::routing::HotplugState;
use slktr_core::i18n::reason;
use slktr_core::i18n::{Text, TextKey, control_name, say};
use slktr_core::recording::plays::PlayCounter;
use slktr_core::tooltips::{Locale, TooltipMode};
use slktr_core::update_check::{
    UpdateChecker, UpdateSnapshot, open_local_manual, open_release_url, resolve_manual_path,
    update_cache_path,
};
use smart_crate::{MatchMode, SmartCrate, SmartCrateRule, TextMatchOp};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Quiet time after the last finished analysis before smart-crate counts are recounted.
const SMART_CRATE_RECOUNT_SETTLE: Duration = Duration::from_millis(300);
/// Longest a long analysis run may leave smart-crate counts stale between recounts.
const SMART_CRATE_RECOUNT_MAX_DELAY: Duration = Duration::from_secs(2);

struct TapTempo {
    last: Option<Instant>,
    intervals: [f32; 4],
    count: usize,
}

impl TapTempo {
    fn new() -> Self {
        Self {
            last: None,
            intervals: [0.0; 4],
            count: 0,
        }
    }

    fn tap(&mut self) -> Option<f32> {
        let now = Instant::now();
        let mut bpm = None;
        if let Some(last) = self.last {
            let interval = now.duration_since(last).as_secs_f32();
            if (0.2..=2.0).contains(&interval) {
                self.intervals[self.count % self.intervals.len()] = interval;
                self.count = self.count.saturating_add(1);
                let count = self.count.min(self.intervals.len());
                let average = self.intervals[..count].iter().sum::<f32>() / count as f32;
                bpm = Some((60.0 / average).clamp(40.0, 240.0));
            } else {
                self.count = 0;
            }
        }
        self.last = Some(now);
        bpm
    }
}

/// Menu labels of the factory sound presets, in `factory_presets()` order.
pub(crate) fn sound_preset_labels() -> &'static [String] {
    static LABELS: LazyLock<Vec<String>> = LazyLock::new(|| {
        factory_presets()
            .into_iter()
            .map(|preset| preset.name)
            .collect()
    });
    &LABELS
}

/// How often MIDI, DVS and automation run. It does not follow the frame cap.
const CONTROL_STEP: Duration = Duration::from_millis(8);
/// How often the open Appearance tab looks for broken skin files.
const SKIN_CHECK_SECONDS: f64 = 2.0;
/// A full two-unit throw (Deck A to Deck B) takes this long at the UI poll rate.
const AUTO_CROSSFADE_SECONDS: f32 = 1.5;
/// Title shown in the custom in-app exit confirmation modal.
/// Clean status line when no audio or recording is active.
#[cfg(test)]
pub(crate) const EXIT_CONFIRM_CLEAN: &str = "Close SLKTR and stop the audio engine?";
/// Warning lead when closing would interrupt active audio or recording.
/// A manual crossfader write is treated as a cancel if it differs from our last ramp write.
const AUTO_CROSSFADE_WRITE_EPSILON: f32 = 1.0e-4;

/// UI-thread auto-crossfade ramp. `target` is `Some(-1.0)` for Deck A or `Some(1.0)` for
/// Deck B. The move is a distance-scaled smoothstep (1.5 s for a full throw) from wherever the
/// fader was when the ramp started, so it leaves and arrives with zero velocity and always
/// lands exactly on the edge.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AutoCrossfade {
    target: Option<f32>,
    origin: Option<f32>,
    elapsed: f32,
    last_written: Option<f32>,
}

impl AutoCrossfade {
    // MIDI may change unrelated controls every tick. Only a write to the
    // crossfader itself takes over from the ramp.
    fn after_midi(&mut self, params: &ParamStore, before: f32, elapsed: f32) -> bool {
        if self.target.is_none() {
            return false;
        }
        let current = params.get(ParamId::CROSSFADER);
        if (current - before).abs() > AUTO_CROSSFADE_WRITE_EPSILON {
            self.cancel();
            return false;
        }
        if let Some(next) = self.update(current, elapsed) {
            params.set(ParamId::CROSSFADER, next);
            return true;
        }
        false
    }

    pub(crate) fn target(&self) -> Option<f32> {
        self.target
    }

    pub(crate) fn start(&mut self, target: f32) {
        self.target = Some(if target < 0.0 { -1.0 } else { 1.0 });
        self.origin = None;
        self.elapsed = 0.0;
        self.last_written = None;
    }

    pub(crate) fn cancel(&mut self) {
        self.target = None;
        self.origin = None;
        self.elapsed = 0.0;
        self.last_written = None;
    }

    /// Advances one UI poll and returns the next crossfader position, or `None` when the ramp
    /// is idle, has finished, or was cancelled by a manual write.
    pub(crate) fn update(&mut self, current: f32, seconds: f32) -> Option<f32> {
        if seconds <= 0.0 {
            return None;
        }
        let target = self.target?;
        if self
            .last_written
            .is_some_and(|written| (current - written).abs() > AUTO_CROSSFADE_WRITE_EPSILON)
        {
            self.cancel();
            return None;
        }
        let origin = *self.origin.get_or_insert(current);
        let span = (target - origin).abs();
        if span <= f32::EPSILON {
            self.target = None;
            self.origin = None;
            self.elapsed = 0.0;
            return Some(target);
        }
        self.elapsed += seconds;
        // Full throw (two units) takes 1.5 s; shorter moves scale with the distance covered.
        let duration = (AUTO_CROSSFADE_SECONDS * span * 0.5).max(0.05);
        let progress = (self.elapsed / duration).clamp(0.0, 1.0);
        let eased = progress * progress * (3.0 - 2.0 * progress);
        let next = origin + (target - origin) * eased;
        // Rounding can land on the target a tick before the nominal time elapses; treat exact
        // equality as arrival so the ramp always clears its target on the final write.
        let done = progress >= 1.0 || next.to_bits() == target.to_bits();
        let next = if done { target } else { next };
        self.last_written = Some(next);
        if done {
            self.target = None;
            self.origin = None;
            self.elapsed = 0.0;
        }
        Some(next)
    }
}

pub use ui::audio_settings::AudioMatrixSlot;

/// One floating hardware menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropdownId {
    Output,
    PhonesOutput,
    Skin,
    SoundPreset,
    DeckInput(usize),
    MicInput,
    ModulePreset(ModuleKind),
    SampleKit,
    DvsMode(usize),
    MidiPreset,
    AudioMatrix(AudioMatrixSlot),
    AudioRate,
    AudioBuffer,
    /// The channel pair of one route in Settings.
    AudioPair(AudioMatrixSlot),
    /// A deck's timecode record.
    DvsFormat(usize),
}

impl DropdownId {
    pub const COUNT: usize = 32;
    pub const ALL: [DropdownId; Self::COUNT] = [
        DropdownId::Output,
        DropdownId::PhonesOutput,
        DropdownId::Skin,
        DropdownId::SoundPreset,
        DropdownId::DeckInput(0),
        DropdownId::DeckInput(1),
        DropdownId::MicInput,
        DropdownId::ModulePreset(ModuleKind::Siren),
        DropdownId::ModulePreset(ModuleKind::Echo),
        DropdownId::ModulePreset(ModuleKind::Reverb),
        DropdownId::ModulePreset(ModuleKind::Filter),
        DropdownId::SampleKit,
        DropdownId::DvsMode(0),
        DropdownId::DvsMode(1),
        DropdownId::MidiPreset,
        DropdownId::AudioMatrix(AudioMatrixSlot::Master),
        DropdownId::AudioMatrix(AudioMatrixSlot::Cue),
        DropdownId::AudioMatrix(AudioMatrixSlot::Booth),
        DropdownId::AudioMatrix(AudioMatrixSlot::DeckA),
        DropdownId::AudioMatrix(AudioMatrixSlot::DeckB),
        DropdownId::AudioMatrix(AudioMatrixSlot::Mic),
        DropdownId::AudioRate,
        DropdownId::AudioBuffer,
        DropdownId::AudioPair(AudioMatrixSlot::Master),
        DropdownId::AudioPair(AudioMatrixSlot::Cue),
        DropdownId::AudioPair(AudioMatrixSlot::Booth),
        DropdownId::AudioPair(AudioMatrixSlot::DeckA),
        DropdownId::AudioPair(AudioMatrixSlot::DeckB),
        DropdownId::AudioPair(AudioMatrixSlot::Mic),
        DropdownId::DvsFormat(0),
        DropdownId::DvsFormat(1),
        DropdownId::ModulePreset(ModuleKind::Mic),
    ];

    /// Whether the list belongs to a Settings control. Settings draws those itself.
    pub const fn is_settings(self) -> bool {
        matches!(
            self,
            Self::AudioMatrix(_)
                | Self::AudioRate
                | Self::AudioBuffer
                | Self::AudioPair(_)
                | Self::DvsFormat(_)
        )
    }

    pub fn index(self) -> usize {
        match self {
            DropdownId::Output => 0,
            DropdownId::PhonesOutput => 1,
            DropdownId::Skin => 2,
            DropdownId::SoundPreset => 3,
            DropdownId::DeckInput(0) => 4,
            DropdownId::DeckInput(_) => 5,
            DropdownId::MicInput => 6,
            DropdownId::ModulePreset(ModuleKind::Siren) => 7,
            DropdownId::ModulePreset(ModuleKind::Echo) => 8,
            DropdownId::ModulePreset(ModuleKind::Reverb) => 9,
            DropdownId::ModulePreset(ModuleKind::Filter) => 10,
            DropdownId::SampleKit => 11,
            DropdownId::DvsMode(0) => 12,
            DropdownId::DvsMode(_) => 13,
            DropdownId::MidiPreset => 14,
            DropdownId::AudioMatrix(slot) => 15 + slot.index(),
            DropdownId::AudioRate => 21,
            DropdownId::AudioBuffer => 22,
            DropdownId::AudioPair(slot) => 23 + slot.index(),
            DropdownId::DvsFormat(0) => 29,
            DropdownId::DvsFormat(_) => 30,
            DropdownId::ModulePreset(ModuleKind::Mic) => 31,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundPresetChoice {
    Factory(usize),
    /// The one preset SAVE keeps.
    User,
    /// A preset file from NEW, IMPORT or EXPORT. It never replaces the saved one.
    File,
}

/// One row in the PHONES OUT menu. Device indices address `State::phones_output_devices`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhonesMenuChoice {
    Off,
    MainCh34,
    Device(usize),
}

/// The action a dropdown item performs. Actions are copyable so menu rows can capture them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetCommand {
    New,
    Save,
    Load,
    Import,
    Export,
    Reset,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropdownAction {
    Preset(PresetCommand),
    SelectOutput(usize),
    SelectPhonesOutput(PhonesMenuChoice),
    SelectDeckInput {
        deck: usize,
        index: usize,
    },
    SelectMicInput(usize),
    SelectSkin(usize),
    SelectSoundPreset(SoundPresetChoice),
    SelectSampleKit(usize),
    SelectModulePreset {
        module: ModuleKind,
        index: usize,
    },
    SelectDvsMode {
        deck: usize,
        mode: DvsMode,
    },
    SelectMidiPreset(usize),
    SelectAudioMatrixDevice {
        slot: AudioMatrixSlot,
        index: usize,
    },
    SelectAudioRate(u32),
    SelectAudioBuffer(u32),
    SelectAudioPair {
        slot: AudioMatrixSlot,
        pair: slktr_core::audio::routing::ChannelPair,
    },
    SelectDvsFormat {
        deck: usize,
        format: slktr_core::audio::dvs::TimecodeId,
    },
}

/// Popup geometry. Anchors are window-point rects cached by each trigger's layout pass.
#[derive(Clone, Debug)]
pub struct DropdownState {
    anchors: [[f32; 4]; DropdownId::COUNT],
    window: std::cell::Cell<[f32; 2]>,
}

impl Default for DropdownState {
    fn default() -> Self {
        Self {
            anchors: [[0.0; 4]; DropdownId::COUNT],
            window: std::cell::Cell::new([1_600.0, 960.0]),
        }
    }
}

impl DropdownState {
    pub fn set_anchor(&mut self, id: DropdownId, rect: [f32; 4]) {
        self.anchors[id.index()] = rect;
    }

    pub fn anchor(&self, id: DropdownId) -> [f32; 4] {
        self.anchors[id.index()]
    }

    pub fn set_window(&self, rect: [f32; 4]) {
        self.window.set([rect[2].max(1.0), rect[3].max(1.0)]);
    }

    pub fn window(&self) -> [f32; 2] {
        self.window.get()
    }
}

pub use slktr_ui::meter::SegmentMeter;

/// Fields the user has edited manually for one cached path. A late analysis worker may still
/// fill missing BPM/key data, but these fields win over the worker result for this session.
#[derive(Clone, Copy, Debug, Default)]
struct ManualAnalysisEdits {
    grid: bool,
    downbeat: bool,
    hot_cues: bool,
}

/// What a RELINK search found below the chosen folder.
struct RelinkResult {
    /// Imported crates of decks A and B, by crate id.
    crates: [Vec<(String, ImportedCrate)>; 2],
    fingerprints: HashMap<PathBuf, FileFingerprint>,
    /// Tracks that came from a folder.
    local: importers::RelinkSearch,
}

/// RELINK runs in two steps: a search on its own thread, then one database write. Memory changes
/// only after that write, and no other save starts before it.
enum RelinkJob {
    Searching(Receiver<RelinkResult>),
    Saving(RelinkReport),
}

/// Counts for the message at the end.
#[derive(Default)]
struct RelinkReport {
    relinked: usize,
    not_found: usize,
    /// No file fits for certain, so none was chosen.
    ambiguous: usize,
    /// The file is in the library already, with cues, tags or a crate of its own.
    occupied: usize,
    /// The folder was too large to search completely.
    incomplete: bool,
}

impl RelinkReport {
    fn text(&self) -> Text {
        let mut text = say::StatusRelinkedTracks {
            count: self.relinked,
        }
        .say();
        let (missing, unsure, taken) = (self.not_found, self.ambiguous, self.occupied);
        if missing > 0 {
            text.push(say::StatusRelinkNotFound { count: missing }.say());
        }
        if unsure > 0 {
            text.push(say::StatusRelinkNoMatch { count: unsure }.say());
        }
        if taken > 0 {
            text.push(say::StatusRelinkOccupied { count: taken }.say());
        }
        if self.incomplete {
            text.push(TextKey::StatusRelinkLargeFolder);
        }
        text
    }
}

#[derive(Clone)]
enum AnalysisScope {
    View,
    Source(track_meta::LibrarySidebarSelection),
    Paths(Vec<PathBuf>),
}
enum LibraryAction {
    CreateCrate(String),
    RenameCrate(String, String),
    DeleteCrate(String),
    RescanFolder(PathBuf),
    RemoveFolder(PathBuf),
    AddTracksToCrate(String, Vec<PathBuf>),
    RemoveTracksFromCrate(String, Vec<PathBuf>),
    AnalyzeSelection(AnalysisScope),
    CancelAnalysis,
    AddToPrepare(Vec<PathBuf>),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LibraryMenu {
    Crate(String),
    Folder(PathBuf),
    Track(PathBuf),
    AddToCrate(PathBuf),
    SmartCrate(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmartCrateRuleField {
    Bpm,
    Key,
    Genre,
    RiddimTag,
}

impl SmartCrateRuleField {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Bpm => "BPM",
            Self::Key => "KEY",
            Self::Genre => "GENRE",
            Self::RiddimTag => "RIDDIM / TAG",
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Bpm => Self::Key,
            Self::Key => Self::Genre,
            Self::Genre => Self::RiddimTag,
            Self::RiddimTag => Self::Bpm,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SmartCrateRuleDraft {
    pub field: SmartCrateRuleField,
    pub bpm_min: TextEdit,
    pub bpm_max: TextEdit,
    pub half_double: bool,
    pub key: TextEdit,
    pub harmonic: bool,
    pub op: TextMatchOp,
    pub value: TextEdit,
}

impl Default for SmartCrateRuleDraft {
    fn default() -> Self {
        Self {
            field: SmartCrateRuleField::Bpm,
            bpm_min: TextEdit::default(),
            bpm_max: TextEdit::default(),
            half_double: false,
            key: TextEdit::default(),
            harmonic: false,
            op: TextMatchOp::Contains,
            value: TextEdit::default(),
        }
    }
}

impl SmartCrateRuleDraft {
    pub(crate) fn from_rule(rule: &SmartCrateRule) -> Self {
        let mut draft = Self::default();
        match rule {
            SmartCrateRule::Bpm {
                min,
                max,
                half_double,
            } => {
                let min_text = min.map(|value| value.to_string()).unwrap_or_default();
                let max_text = max.map(|value| value.to_string()).unwrap_or_default();
                draft.field = SmartCrateRuleField::Bpm;
                draft.bpm_min = TextEdit::new(&min_text);
                draft.bpm_max = TextEdit::new(&max_text);
                draft.half_double = *half_double;
            }
            SmartCrateRule::Key { key, harmonic } => {
                draft.field = SmartCrateRuleField::Key;
                draft.key = TextEdit::new(key);
                draft.harmonic = *harmonic;
            }
            SmartCrateRule::Genre { op, value } => {
                draft.field = SmartCrateRuleField::Genre;
                draft.op = *op;
                draft.value = TextEdit::new(value);
            }
            SmartCrateRule::RiddimTag { op, value } => {
                draft.field = SmartCrateRuleField::RiddimTag;
                draft.op = *op;
                draft.value = TextEdit::new(value);
            }
        }
        draft
    }

    pub(crate) fn to_rule(&self) -> SmartCrateRule {
        match self.field {
            SmartCrateRuleField::Bpm => SmartCrateRule::Bpm {
                min: parse_bpm_bound(&self.bpm_min.text),
                max: parse_bpm_bound(&self.bpm_max.text),
                half_double: self.half_double,
            },
            SmartCrateRuleField::Key => SmartCrateRule::Key {
                key: self.key.text.trim().to_owned(),
                harmonic: self.harmonic,
            },
            SmartCrateRuleField::Genre => SmartCrateRule::Genre {
                op: self.op,
                value: self.value.text.trim().to_owned(),
            },
            SmartCrateRuleField::RiddimTag => SmartCrateRule::RiddimTag {
                op: self.op,
                value: self.value.text.trim().to_owned(),
            },
        }
    }
}

fn parse_bpm_bound(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

#[derive(Clone, Debug)]
pub(crate) struct SmartCrateModal {
    pub id: Option<String>,
    pub name: TextEdit,
    pub match_mode: MatchMode,
    pub rules: Vec<SmartCrateRuleDraft>,
    pub error: Option<String>,
}

impl SmartCrateModal {
    pub(crate) fn to_smart_crate(&self) -> SmartCrate {
        SmartCrate {
            id: self.id.clone().unwrap_or_default(),
            name: self.name.text.trim().to_owned(),
            match_mode: self.match_mode,
            rules: self
                .rules
                .iter()
                .map(SmartCrateRuleDraft::to_rule)
                .collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TrackTagModal {
    pub path: PathBuf,
    pub title: String,
    pub genre: TextEdit,
    pub riddim: TextEdit,
    pub tags: TextEdit,
    pub error: Option<String>,
}
struct AnalysisProgress {
    done: usize,
    total: usize,
    active: bool,
}

pub(crate) struct BulkAnalysisJob {
    receiver: Option<Receiver<usize>>,
    total_hint: usize,
    total: usize,
    completed: usize,
    collector_done: bool,
}

/// Bounded queue for lazy embedded-art extraction. The worker owns the memory LRU and disk
/// cache (isolation handled by [`ArtCache::new`]) so neither extraction nor cache I/O ever runs
/// on the UI or real-time audio threads.
const ART_WORKER_QUEUE_CAPACITY: usize = 16;

struct ArtRequest {
    path: PathBuf,
    thumb_hash: Option<String>,
}

struct ArtOutcome {
    path: PathBuf,
    thumb_hash: Option<String>,
}

struct ArtWorker {
    requests: Option<mpsc::SyncSender<ArtRequest>>,
    outcomes: Receiver<ArtOutcome>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl ArtWorker {
    fn new() -> Self {
        let (request_sender, request_receiver) =
            mpsc::sync_channel::<ArtRequest>(ART_WORKER_QUEUE_CAPACITY);
        let (outcome_sender, outcome_receiver) =
            mpsc::sync_channel::<ArtOutcome>(ART_WORKER_QUEUE_CAPACITY);
        let handle = std::thread::Builder::new()
            .name("slktr-art".to_owned())
            .spawn(move || {
                let mut resolver = ArtResolver::new(ArtCache::new(rune::is_headless()));
                while let Ok(request) = request_receiver.recv() {
                    // A malformed file/tag panic must not poison the worker for later tracks.
                    let resolved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        resolver.resolve(&request.path, request.thumb_hash.as_deref())
                    }))
                    .unwrap_or(None);
                    if outcome_sender
                        .send(ArtOutcome {
                            path: request.path,
                            thumb_hash: resolved.map(|art| art.thumb_hash),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
        match handle {
            Ok(handle) => Self {
                requests: Some(request_sender),
                outcomes: outcome_receiver,
                handle: Some(handle),
            },
            Err(_) => Self {
                requests: None,
                outcomes: outcome_receiver,
                handle: None,
            },
        }
    }

    fn submit(&mut self, request: ArtRequest) -> Result<(), ArtRequest> {
        let Some(sender) = self.requests.as_ref() else {
            return Err(request);
        };
        match sender.try_send(request) {
            Ok(()) => Ok(()),
            Err(mpsc::TrySendError::Full(request) | mpsc::TrySendError::Disconnected(request)) => {
                Err(request)
            }
        }
    }

    fn try_recv(&mut self) -> Option<ArtOutcome> {
        self.outcomes.try_recv().ok()
    }
}

impl Drop for ArtWorker {
    fn drop(&mut self) {
        // Closing the request channel lets the current extraction finish and the thread exit.
        self.requests.take();
        self.handle.take();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordingUi {
    Idle,
    /// Seconds recorded so far.
    Capturing(usize),
    /// Stopped, but not all on disk yet.
    Finishing,
    Pending(u64),
    /// Files are being made from the take.
    Exporting(u64),
}

/// One quick-recall LIVE input preset: buffer target, high-pass cutoff and stereo width.
/// Labels stay immutable; slot colors follow the hot-cue palette by slot index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveInputPreset {
    pub label: &'static str,
    pub buf_ms: f32,
    pub hpf_hz: f32,
    pub width_pct: f32,
    pub riaa: bool,
}

/// Locked quick Live Input Preset defaults, identical for Deck A and Deck B.
pub const LIVE_INPUT_PRESETS: [[LiveInputPreset; 4]; 2] = [
    [
        LiveInputPreset {
            label: "STREAM / CABLE",
            buf_ms: 45.0,
            hpf_hz: 0.0,
            width_pct: 100.0,
            riaa: false,
        },
        LiveInputPreset {
            label: "VINYL / DECK",
            buf_ms: 20.0,
            hpf_hz: 35.0,
            width_pct: 100.0,
            riaa: false,
        },
        LiveInputPreset {
            label: "MIC / MC",
            buf_ms: 15.0,
            hpf_hz: 100.0,
            width_pct: 0.0,
            riaa: false,
        },
        LiveInputPreset {
            label: "RAW / LINE",
            buf_ms: 25.0,
            hpf_hz: 0.0,
            width_pct: 100.0,
            riaa: false,
        },
    ],
    [
        LiveInputPreset {
            label: "STREAM / CABLE",
            buf_ms: 45.0,
            hpf_hz: 0.0,
            width_pct: 100.0,
            riaa: false,
        },
        LiveInputPreset {
            label: "VINYL / DECK",
            buf_ms: 20.0,
            hpf_hz: 35.0,
            width_pct: 100.0,
            riaa: false,
        },
        LiveInputPreset {
            label: "MIC / MC",
            buf_ms: 15.0,
            hpf_hz: 100.0,
            width_pct: 0.0,
            riaa: false,
        },
        LiveInputPreset {
            label: "RAW / LINE",
            buf_ms: 25.0,
            hpf_hz: 0.0,
            width_pct: 100.0,
            riaa: false,
        },
    ],
];

/// Active knob bank in each left/right side column of the unified Center Master module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MasterSideMode {
    /// Per-deck FX sends (ECHO, VERB) plus shared Dub Filter (FILTER).
    Fx,
    /// Per-deck 4-band isolator knobs (HIGH, MID, LOW, SUB).
    Iso,
}

impl MasterSideMode {
    pub const fn for_console_mode(mode: ConsoleMode) -> Self {
        match mode {
            ConsoleMode::Selector => Self::Fx,
            ConsoleMode::Dj => Self::Iso,
        }
    }
}

/// Confirmation modal state when switching a playing or live deck between FILE and LIVE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingSourceSwitch {
    pub deck: usize,
    pub target_live: bool,
}

/// A question that must be answered first. See [`Modal`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingModal {
    Exit,
    Stop,
    DeckDrop(PendingDeckDrop),
    SourceSwitch(PendingSourceSwitch),
    /// SAVE would replace the User sound preset.
    ReplaceUserPreset,
    /// CLEAR PLAYED in Settings.
    ClearPlayed,
    ResetLibrary,
    RemoveFolder(PathBuf),
    /// × beside SAVE, with the take's ID.
    DiscardRecording(u64),
    /// A Mirror import that takes out much of the library.
    LargeRemoval,
    /// An export that writes cues into music files.
    ChangeMusicFiles,
    /// Replace lists on a USB drive that SLKTR did not write, or another program changed.
    ReplaceUsbLists,
    /// Replace copies on a USB drive that another program changed.
    ReplaceUsbTracks,
}

/// The header's settings popovers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderPopover {
    Auto,
    Mix,
}

/// Which rows Settings > Keybinds lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeybindShow {
    #[default]
    All,
    Assigned,
    Unassigned,
    Changed,
}

pub const MIN_WAVE_ZOOM_SECS: f32 = 2.0;
pub const MAX_WAVE_ZOOM_SECS: f32 = 32.0;
pub const DEFAULT_WAVE_ZOOM_SECS: f32 = 8.0;

type AsioCheckResult = (
    String,
    Result<slktr_core::audio::routing::DeviceCapabilities, String>,
);

pub struct State {
    pub params: Arc<ParamStore>,
    pub engine: Engine,
    pub settings: AppSettings,
    /// The colours of the selected skin. [`State::reload_active_palette`] keeps them current.
    pub(crate) active_palette: slktr_ui::theme::Palette,
    pub(crate) active_skin_name: String,
    /// Warnings and errors for the Diagnostics tab. Never written from the audio callback.
    pub(crate) diagnostics_log: diagnostics::DiagnosticLogRing,
    pub dropdowns: DropdownState,
    pub user_preset_name: Option<String>,
    /// Name of the preset file last created, imported or exported.
    pub preset_file_name: Option<String>,
    pub sound_preset_active: Option<SoundPresetChoice>,
    pub deck_playing: [bool; 2],
    // Pointer step repeats are timed by the existing UI poll, never the audio callback.
    pitch_repeat: [Option<(i8, Instant)>; 2],
    pub deck_names: [String; 2],
    pub deck_artists: [String; 2],
    pub deck_durations: [f64; 2],
    pub deck_generations: [u64; 2],
    pub deck_positions: [f64; 2],

    pub output_status: String,
    pub output_devices: Vec<OutputDevice>,
    pub phones_output_devices: Vec<OutputDevice>,
    pub main_ch34_available: bool,
    pub crate_a: CrateList,
    pub crate_b: CrateList,
    /// Runtime Rune text models for each crate drawer's search field. Mirrored into
    /// `CrateList::query.text`; never serialized.
    pub crate_search_edits: [TextEdit; 2],
    /// Last master-relative reference derived per crate, used to resync filtered rows.
    last_crate_references: [CrateReference; 2],
    /// The load each deck's current track came from. Zero when it did not come from a load.
    pub(crate) deck_loaded_request: [u64; 2],
    /// Error from the most recent failed load on each deck, cleared when a later load lands.
    pub(crate) deck_last_load_error: [Option<String>; 2],
    /// Unified Library engine & virtualized row cache (Phase 3).
    pub library: library::LibraryState,
    pub library_search_edit: TextEdit,
    library_search_pending: bool,
    /// Last drawn step of a VOL knob that AutoDJ is fading.
    fading_knob_step: Option<u8>,
    library_focus_pending: bool,
    library_view_revision: u64,
    pub library_view_cache: crate::track_meta::LibraryViewCache,
    pub library_selection: crate::track_meta::LibrarySidebarSelection,
    pub library_sort_column: crate::track_meta::LibrarySortColumn,
    pub library_sort_direction: crate::track_meta::SortDirection,
    library_anchor: Option<PathBuf>,
    library_selected_paths: HashSet<PathBuf>,
    smart_crate_counts: HashMap<String, usize>,
    /// True when background analysis changed tracks since the counts were last refreshed.
    smart_crate_counts_stale: bool,
    smart_crate_batch_started: Option<Instant>,
    smart_crate_recount_at: Option<Instant>,
    #[cfg(test)]
    smart_crate_recounts: u32,
    library_renaming: Option<String>,
    library_new_tracks: Vec<PathBuf>,
    pub library_selected_row: Option<usize>,
    pub library_key_match_only: bool,
    pub library_bpm_window_active: bool,
    pub library_creating_crate: bool,
    /// The action waiting for its new key in Settings > Keybinds.
    pub(crate) keybind_capture: Option<ActionId>,
    /// The last change of a shortcut could not be saved.
    pub(crate) keybinds_unsaved: bool,
    /// `(action, chord, action that has it)`, waiting for SWAP or CANCEL.
    pub(crate) keybind_conflict: Option<(ActionId, KeyChord, ActionId)>,
    pub(crate) keybind_search: TextEdit,
    /// `None` shows every category.
    pub(crate) keybind_category: Option<ActionCategory>,
    pub(crate) keybind_show: KeybindShow,
    /// RESET ALL was pressed and asks for confirmation.
    pub(crate) keybind_reset_armed: bool,
    /// Live `KEY` mode: a click on a highlighted console control arms its keyboard shortcut.
    /// Never on together with MIDI Learn.
    pub(crate) key_mode: bool,
    pub library_new_crate_edit: TextEdit,
    pub library_visible: bool,
    pub master_side_mode: [MasterSideMode; 2],
    sampler_drawer: bool,
    /// Destination for library keyboard and MIDI loads.
    /// The track last marked PLAYED on each deck, so a playing deck is marked once.
    played_on_deck: [Option<PathBuf>; 2],
    /// Finds the plays that the library keeps.
    play_counter: PlayCounter,
    plays_clock: f64,
    pub crate_deck: usize,
    pub crate_scanning: [bool; 2],
    scanning_root: [Option<FolderScan>; 2],
    crate_scan: [Option<Receiver<Result<CrateScanResult, String>>>; 2],
    crate_scan_queue: [VecDeque<FolderScan>; 2],
    /// Tag/audio analysis shared by both decks. Persisted in `library.db`.
    pub analysis_cache: TrackAnalysisCache,
    analysis_worker: AnalysisWorker,
    /// Lazy background album-art extractor and disk-cache owner.
    art_worker: Option<ArtWorker>,
    persistence: LibraryIo,
    ipc: ipc_host::IpcSlot,
    /// Absent in tests and headless runs, which must stay offline.
    update_checker: Option<UpdateChecker>,
    update_revision: u64,
    pub update: UpdateSnapshot,
    /// Normalized path keys currently queued or resolving in the art worker.
    art_pending: HashSet<String>,
    /// Normalized path keys already known to have no usable embedded art this session.
    art_negative: HashSet<String>,
    /// Every accepted/backlogged analysis path and the fingerprint it was queued with.
    analysis_seen: HashMap<String, FileFingerprint>,
    analysis_backlog: VecDeque<AnalysisRequest>,
    /// Per-path manual beat-grid/downbeat/hot-cue edits that must survive worker merges.
    manual_analysis_edits: HashMap<String, ManualAnalysisEdits>,
    relink_job: Option<RelinkJob>,
    /// Looks for tracks whose file is gone, on its own thread.
    file_check: Option<Receiver<Vec<PathBuf>>>,
    /// The library changed during a check, so another one follows.
    file_check_again: bool,
    pub(crate) bulk_analysis: Option<BulkAnalysisJob>,
    /// The file on each deck, used to republish clock analysis. A load in progress keeps its own
    /// path in its [`DeckLoad`] and replaces this one only when it lands.
    pub(crate) deck_track_paths: [Option<PathBuf>; 2],
    /// Which deck/crate/pad is under a desktop drag right now. The UI draws accent borders
    /// from this; every drop, reject and drag-leave clears it.
    pub drag_hover: DropHover,
    /// Active in-app track drag hover target (deck, custom crate, or Queue insertion slot).
    pub track_drag_hover: Option<TrackDropTarget>,
    pub(crate) modal: Option<Modal>,
    pub(crate) popover: Option<Popover>,
    /// Active visible deck index (`0` or `1`) when `LayoutMode::SingleDeck` is selected.
    /// Remains pinned to the outgoing deck during a shadow-deck transition and flips only
    /// after post-mute cleanup completes.
    pub visible_single_deck: usize,
    /// Momentary controls held by a key, the pointer or MIDI.
    held: HeldControls,
    pub input_devices: Vec<InputDeviceInfo>,
    /// A user-requested RESCAN DEVICES is waiting for its background enumeration.
    device_rescan_pending: bool,
    pub deck_input_status: [CaptureState; 2],
    pub deck_input_underruns: [u64; 2],
    pub deck_input_overruns: [u64; 2],
    pub live_input_stats: [LiveText; 2],
    /// Each deck's source. Read it through [`State::deck_input`].
    deck_inputs: [DeckInput; 2],
    /// Per-deck [L, R] live input meter levels, normalized 0..=1 and smoothed at the poll rate.
    pub live_input_meters: [[Live<f32>; 2]; 2],
    /// Segmented LED ballistics for the LIVE waveform dock's L/R meters.
    pub live_input_segments: [[SegmentMeter; 2]; 2],
    /// Live input format/health line, e.g. "48 kHz · STEREO · 24 ms" or "—" for FILE decks.
    pub live_input_info: [LiveText; 2],
    /// Latched input clip indicator per deck; cleared by the input health reset or poll.
    pub live_input_clip: [bool; 2],
    /// Rolling live-input peak history per deck: 192 bins, chronological oldest to newest.
    pub live_input_waveform: [[f32; INPUT_WAVEFORM_BINS]; 2],
    /// Shared live-input waveform buffers read by `canvas_with_live` without full-tree rebuilds.
    pub live_input_waveform_shared: [Arc<std::sync::Mutex<[f32; INPUT_WAVEFORM_BINS]>>; 2],
    /// Revision handle bumped at 30 Hz when a LIVE deck's waveform updates.
    pub live_input_wave_rev: [LiveRev; 2],
    /// Runtime LIVE jitter-buffer target per deck (15..=80 ms, default 25 ms).
    pub live_buf_ms: [f32; 2],
    /// Runtime LIVE high-pass cutoff per deck (0 = OFF, else 20..=150 Hz).
    pub live_hpf_hz: [f32; 2],
    /// Runtime LIVE stereo width per deck (0 = mono .. 100 = stereo).
    pub live_width_pct: [f32; 2],
    /// Runtime LIVE software phono correction per deck.
    pub live_riaa: [bool; 2],
    /// Per-deck quick Live Input Preset slots.
    pub live_presets: [[LiveInputPreset; 4]; 2],
    /// Slot index whose stored values match the current live BUF/HPF/WIDTH settings.
    pub live_preset_active: [Option<usize>; 2],
    /// Whether the next preset pad click overwrites that slot instead of recalling it.
    pub live_preset_save_armed: [bool; 2],
    /// Latest clock BPM per deck, animated without rebuilding the view.
    pub live_clock_bpm: [LiveText; 2],
    /// Master beat phase and downbeat pulse for the phase-lock indicator.
    pub live_beat_phase: Live<f32>,
    pub live_downbeat_pulse: Live<f32>,
    /// Independent per-deck beat phase `[0.0, 1.0)` and pulse brightness for DJ Mode.
    pub live_deck_beat_phase: [Live<f32>; 2],
    pub live_deck_downbeat_pulse: [Live<f32>; 2],
    /// Rotating platter angle per deck in radians, driven by live velocity telemetry or FILE play.
    pub live_dvs_platter_angle: [Live<f32>; 2],
    pub(crate) live_dvs_platter_rev: [LiveRev; 2],
    /// Live signal quality `0.0..=1.0` per deck for the Row 2 DVS signal readout bar.
    pub live_dvs_quality: [Live<f32>; 2],
    /// Smooth ~1 Hz status pulse opacity shared by fault rings and paused/fallback PLAY.
    pub live_pulse: Live<f32>,
    /// Last INT/ABS/REL mode chosen per deck so FILE can return from THRU.
    pub(crate) last_dvs_file_mode: [slktr_core::audio::dvs::DvsMode; 2],
    /// Debug-only headless preview override per deck; always `None` in normal runs.
    pub(crate) dvs_preview: [Option<dvs::DvsPreviewSignal>; 2],
    /// Visible span in seconds for the DJ Mode zoomed beatgrid waveforms.
    pub deck_wave_zoom: [f32; 2],
    /// Fixed-grid 3-band peak/RMS waveform cache per deck, built off the audio thread on load.
    pub(crate) deck_waveform_cache: [Option<Arc<slktr_core::waveform::WaveformCache>>; 2],
    /// Monotonic generation counter per deck guarding async 3-band waveform cache builds.
    pub(crate) deck_waveform_gen: [u64; 2],
    /// Background channel delivering completed `(deck, generation, cache)` waveform builds.
    waveform_cache_tx:
        std::sync::mpsc::Sender<(usize, u64, Arc<slktr_core::waveform::WaveformCache>)>,
    waveform_cache_rx:
        std::sync::mpsc::Receiver<(usize, u64, Arc<slktr_core::waveform::WaveformCache>)>,
    /// Cached Windows ASIO probe snapshot, populated lazily on a background thread.
    asio_probe: Option<slktr_core::asio_detect::AsioProbeSnapshot>,
    asio_probing: bool,
    asio_probe_tx: std::sync::mpsc::Sender<slktr_core::asio_detect::AsioProbeSnapshot>,
    asio_probe_rx: std::sync::mpsc::Receiver<slktr_core::asio_detect::AsioProbeSnapshot>,
    /// Results of loading a chosen ASIO driver on a background thread, by device ID.
    asio_check_tx: std::sync::mpsc::Sender<AsioCheckResult>,
    asio_check_rx: std::sync::mpsc::Receiver<AsioCheckResult>,
    /// UI-thread playhead smoother per deck driven by `AtomicDeckTransport` snapshots.
    pub(crate) deck_visual_playhead: [slktr_core::waveform::VisualPlayhead; 2],
    /// Active waveform color mode (`Mono` or `Freq3Band`).
    pub waveform_mode: slktr_ui::waveform::WaveformMode,
    /// Active waveform drawing style (`Bars` default or `Continuous`).
    pub waveform_style: slktr_ui::waveform::WaveformStyle,
    pub deck_quantize: [bool; 2],
    pub loop_beats: [u8; 2],
    /// Armed beat-jump size per deck (4, 8 or 16 beats).
    pub beat_jump_size: [i32; 2],
    /// Seconds remaining on the Instant Double flash highlight per deck.
    pub instant_double_flash: [f32; 2],
    pub wide_pitch: [bool; 2],
    /// Canvas repaint trigger and lock-free playhead snapshot for zero-rebuild zoomed scrolling.
    pub live_zoom_wave_rev: [LiveRev; 2],
    pub(crate) library_scroll: ui::library_table::TableScroll,
    /// UI-poll-driven track-title marquee state per deck.
    pub(crate) deck_title_marquees: [ui::dj_deck::TitleMarquee; 2],
    /// Live horizontal marquee offset per deck (negative x scrolls left).
    pub(crate) live_deck_title_offset: [Live<[f32; 2]>; 2],
    pub live_playhead_seconds: [Arc<AtomicU64>; 2],
    pub(crate) last_zoom_position: [f64; 2],
    pub(crate) last_phase_locked: [bool; 2],
    pub(crate) last_active_master: u8,
    /// Headless snapshot-only clock preview; `None` in normal runs.
    pub(crate) staged_clock: Option<ClockFrame>,
    /// Headless snapshot-only meter preview; `None` in normal runs.
    pub(crate) staged_meters: Option<MeterFrame>,
    pub deck_backspinning: [bool; 2],
    /// Runtime-only per-deck FX HOLD paddles. Not a parameter and not serialized.
    pub fx_hold: [bool; 2],
    pub(crate) source_override: bool,

    pub status: Text,
    pub(crate) care: library_care::Care,
    pub(crate) settings_ui: ui::settings::SettingsState,
    /// The Audio Routing draft. It outlives the popup.
    pub(crate) audio_routing_ui: ui::audio_settings::AudioRoutingUiState,
    pub(crate) tooltip: ui::tooltip::TooltipState,
    /// Set after the user confirms EXIT so the close request may proceed.
    exit_confirmed: bool,
    recording: RecordingUi,
    recording_view: recording::RecordingView,
    encoder_check: recording::export::EncoderCheck,
    pub(crate) take_export: Option<Box<recording::export::TakeExport>>,
    pub(crate) transfer: transfer::Transfer,
    /// A take from an earlier run was offered, so the next one follows its result.
    recovered_offered: bool,
    pub sample_names: [String; PAD_COUNT],
    sample_paths: [Option<PathBuf>; PAD_COUNT],
    sample_kit: Option<usize>,
    pub custom_sample_kit_name: Option<String>,
    pub(crate) sample_loads: SampleLoads,
    pub selected_pad: usize,
    pub pad_edit_mode: bool,
    pub shift_held: bool,
    pub last_hit_pad: Option<usize>,
    pub pad_cue_active: Option<usize>,
    pub pad_loop_mask: u16,
    pub live_pad_playhead: Live<f32>,
    pub pad_playhead_visible: bool,
    pub midi: MidiHub,
    pub(crate) midi_host: midi_host::MidiHost,
    pub(crate) dvs_ui_state: [(
        slktr_core::audio::dvs::DvsMode,
        slktr_core::audio::dvs::DvsMachineState,
        slktr_core::audio::dvs::LockState,
        bool,
        bool,
    ); 2],
    midi_batch: Vec<MidiEvent>,
    live_text_buffer: String,
    pub mapping: MappingTable,
    pub learn: LearnSession,
    pub module_presets: [Option<usize>; ModuleKind::COUNT],

    pub live_meters: [Live<f32>; 4],
    pub live_meters_b: [Live<f32>; 4],
    pub live_pad_meters: [Live<f32>; PAD_COUNT],
    pub live_siren: SegmentMeter,
    pub live_peak_l: Live<f32>,
    pub live_peak_r: Live<f32>,
    pub live_rms_l: Live<f32>,
    pub live_rms_r: Live<f32>,
    pub live_gr: LiveText,
    pub live_gr_segment: SegmentMeter,
    pub live_gr_cells: [Live<f32>; 12],
    /// Top-down cells of the limiter's own reduction bar, 1 dB each.
    pub live_limiter_cells: [Live<f32>; 8],
    pub live_master_segments: [SegmentMeter; 2],
    /// Left and right master level from 0 to 1, for the recording chip.
    pub live_record_level: [Live<f32>; 2],
    pub live_band_segments: [[SegmentMeter; 4]; 2],
    pub live_echo_return: Live<f32>,
    pub live_reverb_return: Live<f32>,
    pub live_echo_return_segment: SegmentMeter,
    pub live_reverb_return_segment: SegmentMeter,
    pub live_mic_segment: SegmentMeter,
    pub live_talkover_duck: LiveText,
    pub mic_input_status: CaptureState,
    pub mic_ptt_hold: bool,
    pub mic_visible: bool,
    pub mic_clip_hold: bool,
    mic_peak_hold: f32,
    mic_rms_hold: f32,
    talkover_duck_hold_db: f32,
    last_talkover_tenths: i32,
    pub deck_time_warning: [bool; 2],
    pub live_time_warning: [Live<f32>; 2],
    pub live_autodj_pulse: Live<f32>,
    pub clip_hold: bool,
    pub clip_hold_lr: [bool; 2],
    pub live_progress: [Live<f32>; 2],
    pub live_elapsed: [LiveText; 2],
    pub live_remaining: [LiveText; 2],
    pub live_elapsed_tenths: [LiveText; 2],
    pub live_remaining_tenths: [LiveText; 2],
    tap_tempo: TapTempo,
    meter_hold: [f32; 4],
    meter_hold_b: [f32; 4],
    /// Smoothed live-input meter holds per deck and channel [deck][L/R].
    pub(crate) live_input_meter_hold: [[f32; 2]; 2],
    /// Slower live-input peak-hold caps per deck and channel for the segmented LED meters.
    pub(crate) live_input_peak_hold: [[f32; 2]; 2],
    pad_meter_hold: [f32; PAD_COUNT],
    siren_meter_hold: f32,
    peak_hold_l: f32,
    peak_hold_r: f32,
    rms_hold_l: f32,
    rms_hold_r: f32,
    echo_return_hold: f32,
    reverb_return_hold: f32,
    gr_hold: f32,
    limiter_gr_hold: f32,
    clip_until: f64,
    clip_until_lr: [f64; 2],
    last_poll: f64,
    /// Poll clock of the last control step, which runs faster than the view step at `last_poll`.
    last_control: f64,
    /// A control step changed something the next view step has to draw.
    view_dirty: bool,
    /// Poll clock of the last look for broken skin files.
    last_skin_check: f64,
    /// Skin files already reported to Diagnostics as broken.
    reported_skins: HashSet<PathBuf>,
    last_gr_tenths: i32,
    last_elapsed_secs: [i64; 2],
    last_remaining_secs: [i64; 2],
    last_elapsed_tenths: [i64; 2],
    last_remaining_tenths: [i64; 2],
    pub(crate) autodj: autodj::AutoDjEngine,
    autodj_clock: f64,
    pub auto_popover_anchor: [f32; 4],
    pub mix_popover_anchor: [f32; 4],
    auto_crossfade: AutoCrossfade,
    pub queue_panel_open: bool,
    pub(crate) sidebar_width: f32,
    pub(crate) queue_width: f32,
    fx_visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuePanelItem {
    pub path: PathBuf,
    pub title: String,
    pub bpm: String,
    pub key: String,
    pub preloading: bool,
    pub badge: Option<autodj::QueuePreloadBadge>,
}

impl State {
    fn new() -> Self {
        let mut state = Self::with_library(library_target());
        // An Assisted Test cut off by a crash or a quit leaves its changes on the undo list.
        state.restore_assisted_test_changes();
        state.start_ipc_if_enabled();
        state.start_update_checker();
        state
    }

    fn start_update_checker(&mut self) {
        if rune::is_headless() || cfg!(test) {
            return;
        }
        let checker = UpdateChecker::new(
            env!("CARGO_PKG_VERSION"),
            self.settings.check_for_updates,
            update_cache_path(),
            None,
        );
        self.update_revision = checker.revision();
        self.update = checker.snapshot();
        self.update_checker = Some(checker);
    }

    /// Copies a finished or newly started check into the state the view reads.
    fn poll_update_checker(&mut self) -> bool {
        let Some(checker) = &self.update_checker else {
            return false;
        };
        let revision = checker.revision();
        if revision == self.update_revision {
            return false;
        }
        self.update_revision = revision;
        self.update = checker.snapshot();
        true
    }

    /// The newer release to announce in the header, as `(version, url)`.
    pub fn available_update(&self) -> Option<(&str, &str)> {
        (self.settings.check_for_updates && self.update.update_available)
            .then_some(())
            .and(self.update.latest_version.as_deref())
            .zip(self.update.release_url.as_deref())
    }

    pub fn set_check_for_updates(&mut self, enabled: bool) {
        self.settings.check_for_updates = enabled;
        if enabled && let Some(checker) = &self.update_checker {
            checker.check_if_due();
        }
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => if enabled {
                TextKey::StatusUpdatesOn
            } else {
                TextKey::StatusUpdatesOff
            }
            .into(),
            Err(error) => say::StatusSettingsSaveFailed {
                error: reason(&error),
            }
            .say(),
        };
    }

    pub fn check_updates_now(&mut self) {
        if let Some(checker) = &self.update_checker {
            checker.check_now();
        }
        self.poll_update_checker();
    }

    pub fn open_update_release_url(&mut self) {
        let opened = self
            .update
            .release_url
            .as_deref()
            .is_some_and(open_release_url);
        if !opened {
            self.status = TextKey::StatusReleaseOpenFailed.into();
        }
    }

    pub fn open_manual(&mut self) {
        let local_opened = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(resolve_manual_path))
            .flatten()
            .is_some_and(|path| open_local_manual(&path));
        if local_opened || open_release_url("https://slktr.app/docs/") {
            return;
        }
        self.status = TextKey::StatusManualOpenFailed.into();
    }

    pub(crate) fn open_external_url(&mut self, url: &str) {
        if !open_release_url(url) {
            self.status = say::MessageCouldNotOpen { url: &url }.say();
        }
    }

    pub(crate) fn asio_probe(&self) -> Option<&slktr_core::asio_detect::AsioProbeSnapshot> {
        self.asio_probe.as_ref()
    }

    pub(crate) fn asio_probing(&self) -> bool {
        self.asio_probing
    }

    pub(crate) fn trigger_asio_rescan(&mut self) {
        self.asio_probing = true;
        let tx = self.asio_probe_tx.clone();
        if std::thread::Builder::new()
            .name("slktr-asio-probe".to_owned())
            .spawn(move || {
                use slktr_core::asio_detect::{AudioBackend, probe_asio};
                let snapshot = probe_asio(AudioBackend::compiled());
                let _ = tx.send(snapshot);
            })
            .is_err()
        {
            self.asio_probing = false;
        }
    }

    /// Loads the chosen ASIO driver on its own thread, so a slow or faulty one cannot stall the UI.
    pub(crate) fn check_asio_driver(&mut self, device: slktr_core::audio::routing::DeviceRef) {
        // Tests and snapshots never load a real driver.
        if cfg!(test) || rune::is_headless() {
            return;
        }
        let Some(id) = device.id.clone() else {
            return;
        };
        let tx = self.asio_check_tx.clone();
        let failed_id = id.clone();
        let spawned = std::thread::Builder::new()
            .name("slktr-asio-check".to_owned())
            .spawn(move || {
                let _ = tx.send((id, audio::devices::check_asio_device(&device)));
            });
        if spawned.is_err() {
            let error = "the check could not run".to_owned();
            let _ = self.asio_check_tx.send((failed_id, Err(error)));
        }
    }

    fn poll_asio_checks(&mut self) -> bool {
        let mut changed = false;
        while let Ok((id, result)) = self.asio_check_rx.try_recv() {
            self.audio_routing_ui.finish_asio_check(&id, result);
            changed = true;
        }
        changed
    }

    fn poll_asio_probe(&mut self) -> bool {
        let mut changed = false;
        while let Ok(snapshot) = self.asio_probe_rx.try_recv() {
            self.asio_probe = Some(snapshot);
            self.asio_probing = false;
            changed = true;
        }
        changed
    }

    /// `target` is the library database file, or `None` for a private in-memory one.
    fn with_library(target: Option<PathBuf>) -> Self {
        let params = Arc::new(ParamStore::new());
        // Start Dub Filter powered ON on its neutral Bypass preset (20.0 kHz LP, 0.70 Q)
        // so the FX rack opens with all 5 modules active and zero audio coloration.
        params.set_bool(ParamId::FILTER_ENABLED, true);
        params.set(ParamId::FILTER_MODE, 0.0);
        params.set(ParamId::FILTER_CUTOFF_HZ, 20_000.0);
        params.set(ParamId::FILTER_RESONANCE, 0.7);
        params.set(ParamId::DUB_FILTER_ROUTING, 0.0);
        let diagnostics_log = diagnostics::DiagnosticLogRing::default();
        let mut settings = match preset::load_settings() {
            Ok(Some(settings)) => settings,
            Ok(None) => AppSettings::default(),
            Err(error) => {
                eprintln!("slktr settings: {error}");
                diagnostics_log.error(diagnostics::LogCategory::Config, error);
                AppSettings::default()
            }
        };
        #[cfg(debug_assertions)]
        {
            settings = settings_from_env(settings);
        }
        params.set_bool(
            ParamId::SINGLE_DECK_MODE,
            settings.layout == LayoutMode::SingleDeck,
        );
        let deck_mixer = settings.deck_mixer.sanitized();
        params.apply_isolator_mode_with_overrides(
            settings.isolator_mode,
            deck_mixer.custom_crossovers,
        );
        params.set(
            ParamId::CROSSFADER_CURVE,
            deck_mixer.crossfader_curve.to_choice() as f32,
        );
        params.set_bool(ParamId::CUE_SPLIT_MONO, deck_mixer.split_mono_cue);
        params.set(
            ParamId::CROSSFADER_CUT_IN_PCT,
            deck_mixer.crossfader_cut_in_pct,
        );
        params.set(
            ParamId::VINYL_START_MS,
            f32::from(deck_mixer.vinyl_start_ms),
        );
        params.set(
            ParamId::VINYL_BRAKE_MS,
            f32::from(deck_mixer.vinyl_brake_ms),
        );
        let default_wide_pitch = deck_mixer.default_pitch_range == preset::DefaultPitchRange::Pct12;
        let waveform_mode = match settings.waveform_view {
            preset::WaveformView::Mono => slktr_ui::waveform::WaveformMode::Mono,
            preset::WaveformView::ThreeBand => slktr_ui::waveform::WaveformMode::Freq3Band,
        };
        let waveform_style = match settings.waveform_shape {
            preset::WaveformShape::Bars => slktr_ui::waveform::WaveformStyle::Bars,
            preset::WaveformShape::Continuous => slktr_ui::waveform::WaveformStyle::Continuous,
        };
        #[cfg(debug_assertions)]
        staging::apply_transport_stage(&params);
        let library_file = target.clone();
        // Deserialize the session while device discovery and engine setup run.
        let session = std::thread::Builder::new()
            .name("slktr-session".into())
            .spawn({
                let target = target.clone();
                move || open_library(target)
            });
        let initial_output = settings.output_device.clone();
        let initial_phones = settings.phones_output.clone();
        let (engine, output_selection) = Engine::new_with_output(
            params.clone(),
            settings.audio_routing.clone(),
            rune::is_headless(),
        );
        settings.output_device = output_selection.device;
        settings.phones_output = output_selection.phones_output;
        let output_status = output_selection.note;
        let settings_normalized = dvs::enforce_dvs_gate(&mut settings)
            || settings.output_device != initial_output
            || settings.phones_output != initial_phones;
        dvs::restore_inputs(&engine, &mut settings);
        #[cfg(debug_assertions)]
        let source_override = {
            let source_env = staging::apply_source_env(&params);
            let headless_override = source_env && rune::is_headless();
            if source_env && !headless_override {
                engine.sync_deck_sources();
            }
            headless_override
        };
        #[cfg(not(debug_assertions))]
        let source_override = false;
        // Join the overlapped session deserialization before deciding whether optional demo
        // synthesis is needed. Release builds with a real persisted library skip it; debug
        // builds keep it for the headless staging fixtures.
        let loaded_session = session.map_or_else(
            |_| open_library(target),
            |thread| {
                thread
                    .join()
                    .unwrap_or_else(|_| Err("Session loader stopped".into()))
            },
        );
        let (store, snapshot, crate_error) = match loaded_session {
            Ok((db, snapshot)) => (
                Some(LibraryStore::new(db, snapshot.clone())),
                snapshot,
                None,
            ),
            Err(error) => (None, LibrarySnapshot::default(), Some(error)),
        };
        let LibrarySnapshot {
            library,
            decks: [mut crate_a, mut crate_b],
            analysis: analysis_cache,
        } = snapshot;
        let demo_deferred = !cfg!(debug_assertions) && library.total_track_count() > 0;
        let demo_loaded = if demo_deferred {
            false
        } else {
            engine.load_demo_deck(0).is_ok()
        };
        let deck_names = std::array::from_fn(|deck| engine.track_deck_name(deck));
        let deck_artists = std::array::from_fn(|deck| {
            if deck_names[deck].eq_ignore_ascii_case("SLKTR demo riddim") {
                "SLKTR".to_owned()
            } else {
                String::new()
            }
        });
        let deck_durations = std::array::from_fn(|deck| engine.duration_deck_seconds(deck));
        let deck_generations = std::array::from_fn(|deck| engine.deck_load_generation(deck));
        let play_seconds = settings.record_track_seconds.clamp(1, 60);
        let deck_positions = std::array::from_fn(|deck| engine.position_deck_seconds(deck));
        let deck_visual_playhead = std::array::from_fn(|deck| {
            slktr_core::waveform::VisualPlayhead::new(deck_positions[deck])
        });
        let (waveform_cache_tx, waveform_cache_rx) = std::sync::mpsc::channel();
        let (asio_probe_tx, asio_probe_rx) = std::sync::mpsc::channel();
        let (asio_check_tx, asio_check_rx) = std::sync::mpsc::channel();
        let deck_waveform_cache: [Option<Arc<slktr_core::waveform::WaveformCache>>; 2] =
            [None, None];
        let live_playhead_seconds =
            std::array::from_fn(|deck| Arc::new(AtomicU64::new(deck_positions[deck].to_bits())));
        let last_zoom_position = deck_positions;
        let deck_playing = std::array::from_fn(|deck| engine.is_playing_deck(deck));
        let deck_backspinning = std::array::from_fn(|deck| engine.is_backspinning(deck));
        let input_devices = engine.cached_live_input_devices();
        let deck_input_status = std::array::from_fn(|deck| engine.deck_input_state(deck));
        let mic_input_status = engine.mic_input_state();
        let live_buf_ms =
            std::array::from_fn(|deck| sanitize_live_buf_ms(engine.deck_live_buffer_ms(deck)));
        let live_hpf_hz =
            std::array::from_fn(|deck| sanitize_live_hpf_hz(engine.deck_live_hpf_hz(deck)));
        let live_width_pct =
            std::array::from_fn(|deck| sanitize_live_width_pct(engine.deck_live_width_pct(deck)));
        for deck in 0..2 {
            engine.set_deck_live_buffer_ms(deck, live_buf_ms[deck]);
            engine.set_deck_live_hpf_hz(deck, live_hpf_hz[deck]);
            engine.set_deck_live_width_pct(deck, live_width_pct[deck]);
        }
        let (output_devices, phones_output_devices, main_ch34_available) = engine.output_catalog();
        let sample_names = engine.sample_names();
        let mapping = if cfg!(test) {
            MappingTable::builtin()
        } else {
            match preset::load_default_mapping() {
                Ok(Some(table)) => table,
                Ok(None) => MappingTable::builtin(),
                Err(error) => {
                    eprintln!("slktr midi map: {error}");
                    diagnostics_log.warn(diagnostics::LogCategory::Midi, error);
                    MappingTable::builtin()
                }
            }
        };
        let mut midi = MidiHub::new();
        if let Some(wanted_in) = settings.midi.input_port.as_deref()
            && !cfg!(test)
        {
            midi.select_port(Some(wanted_in));
        }
        let midi_host = midi_host::MidiHost::new(&settings.midi, &mapping);
        let user_preset_name = match preset::load_default_preset() {
            Ok(Some(preset)) => Some(preset.name),
            Ok(None) => None,
            Err(error) => {
                eprintln!("slktr preset: {error}");
                diagnostics_log.warn(diagnostics::LogCategory::Config, error);
                None
            }
        };
        // A persisted `loaded` index describes the previous session, so never paint LOADED
        // until this session has actually loaded that row.
        clear_session_crate_markers(&mut crate_a, &mut crate_b);
        let ipc = ipc_host::IpcSlot::new(crate_error.clone());
        if !rune::is_headless() && engine.audio_active_outputs().main.is_none() {
            diagnostics_log.error(diagnostics::LogCategory::Audio, output_status.clone());
        }
        let status = crate_error.map_or_else(
            || {
                if !demo_loaded {
                    TextKey::MessageLibraryRestoredLoadATrackOnto.into()
                } else if settings.layout == LayoutMode::SingleDeck {
                    TextKey::MessageDemoRiddimLoadedOnDeckAStart.into()
                } else {
                    TextKey::MessageDemoRiddimLoadedOnDeckALoad.into()
                }
            },
            |error| {
                if demo_loaded {
                    say::MessageDemoRiddimLoadedOnDeckA {
                        error: reason(&error),
                    }
                    .say()
                } else {
                    say::MessageLibraryRestoredLibraryUnavailable {
                        error: reason(&error),
                    }
                    .say()
                }
            },
        );
        let initial_side_mode = MasterSideMode::for_console_mode(settings.console_mode);
        let queue_width = f32::from(settings.queue_panel_width);
        let initial_sidebar_width = f32::from(settings.library_sidebar_width);
        let initial_dvs_file_mode = std::array::from_fn(|deck| {
            use slktr_core::audio::dvs::DvsMode;
            let mode = settings.dvs[deck].mode;
            if mode == DvsMode::Thru {
                DvsMode::Int
            } else {
                mode
            }
        });
        let audio_routing_ui = ui::audio_settings::AudioRoutingUiState::new(
            settings.audio_routing.clone(),
            slktr_ipc::protocol::AudioDevicesResult {
                generation: 0,
                devices: Vec::new(),
            },
        );
        let mut state = Self {
            params,
            engine,
            settings,
            active_palette: slktr_ui::theme::MATTE,
            active_skin_name: String::new(),
            diagnostics_log,
            dropdowns: DropdownState::default(),
            user_preset_name,
            preset_file_name: None,
            played_on_deck: [None, None],
            play_counter: PlayCounter::new(play_seconds),
            plays_clock: 0.0,
            sound_preset_active: None,
            deck_playing,
            pitch_repeat: [None; 2],
            deck_names,
            deck_artists,
            deck_durations,
            deck_generations,
            deck_positions,
            output_status,
            output_devices,
            phones_output_devices,
            main_ch34_available,
            crate_a,
            crate_b,
            crate_search_edits: std::array::from_fn(|_| TextEdit::default()),
            last_crate_references: [CrateReference::default(); 2],
            deck_loaded_request: [0, 0],
            deck_last_load_error: [None, None],
            library,
            library_search_edit: TextEdit::default(),
            library_search_pending: false,
            fading_knob_step: None,
            library_focus_pending: false,
            library_view_revision: 0,
            library_view_cache: crate::track_meta::LibraryViewCache::default(),
            library_selection: crate::track_meta::LibrarySidebarSelection::AllTracks,
            library_sort_column: crate::track_meta::LibrarySortColumn::Default,
            library_sort_direction: crate::track_meta::SortDirection::Asc,
            library_anchor: None,
            library_selected_paths: HashSet::new(),
            smart_crate_counts: HashMap::new(),
            smart_crate_counts_stale: false,
            smart_crate_batch_started: None,
            smart_crate_recount_at: None,
            #[cfg(test)]
            smart_crate_recounts: 0,
            library_renaming: None,
            library_new_tracks: Vec::new(),
            library_selected_row: None,
            library_key_match_only: false,
            library_bpm_window_active: false,
            library_creating_crate: false,
            keybind_capture: None,
            keybinds_unsaved: false,
            keybind_conflict: None,
            keybind_search: TextEdit::default(),
            keybind_category: None,
            keybind_show: KeybindShow::default(),
            keybind_reset_armed: false,
            key_mode: false,
            library_new_crate_edit: TextEdit::default(),
            library_visible: true,
            master_side_mode: [initial_side_mode; 2],
            care: library_care::Care::new(),
            settings_ui: Default::default(),
            audio_routing_ui,
            tooltip: Default::default(),
            sampler_drawer: false,
            crate_deck: 0,
            crate_scanning: [false; 2],
            scanning_root: [None, None],
            crate_scan: [None, None],
            crate_scan_queue: std::array::from_fn(|_| VecDeque::new()),
            analysis_cache,
            analysis_worker: AnalysisWorker::new(),
            art_worker: None,
            persistence: LibraryIo::new(store, library_file.as_deref()),
            ipc,
            update_checker: None,
            update_revision: 0,
            update: UpdateSnapshot::default(),
            art_pending: HashSet::new(),
            art_negative: HashSet::new(),
            analysis_seen: HashMap::new(),
            analysis_backlog: VecDeque::new(),
            manual_analysis_edits: HashMap::new(),
            relink_job: None,
            file_check: None,
            file_check_again: false,
            bulk_analysis: None,
            deck_track_paths: [None, None],
            drag_hover: DropHover::default(),
            input_devices,
            device_rescan_pending: false,
            deck_input_status,
            deck_input_underruns: [0; 2],
            deck_input_overruns: [0; 2],
            live_input_stats: std::array::from_fn(|_| LiveText::new("UR 0 · OR 0")),
            deck_inputs: [DeckInput::File; 2],
            live_input_meters: std::array::from_fn(|_| std::array::from_fn(|_| Live::new(0.0))),
            live_input_segments: std::array::from_fn(|_| {
                std::array::from_fn(|_| SegmentMeter::new())
            }),
            live_input_info: std::array::from_fn(|_| LiveText::new("—")),
            live_input_clip: [false; 2],
            live_input_waveform: [[0.0; INPUT_WAVEFORM_BINS]; 2],
            live_input_waveform_shared: std::array::from_fn(|_| {
                Arc::new(std::sync::Mutex::new([0.0; INPUT_WAVEFORM_BINS]))
            }),
            live_input_wave_rev: std::array::from_fn(|_| LiveRev::new()),
            live_buf_ms,
            live_hpf_hz,
            live_width_pct,
            live_riaa: [false; 2],
            live_presets: LIVE_INPUT_PRESETS,
            live_preset_active: [Some(3); 2],
            live_preset_save_armed: [false; 2],
            live_clock_bpm: std::array::from_fn(|_| LiveText::new("— BPM")),
            live_beat_phase: Live::new(0.0),
            live_downbeat_pulse: Live::new(0.35),
            live_deck_beat_phase: std::array::from_fn(|_| Live::new(0.0)),
            live_deck_downbeat_pulse: std::array::from_fn(|_| Live::new(0.25)),
            live_dvs_platter_angle: std::array::from_fn(|_| Live::new(0.0)),
            live_dvs_platter_rev: std::array::from_fn(|_| LiveRev::new()),
            live_dvs_quality: std::array::from_fn(|_| Live::new(0.0)),
            live_pulse: Live::new(dvs::LIVE_PULSE_STATIC_OPACITY),
            last_dvs_file_mode: initial_dvs_file_mode,
            dvs_preview: [None; 2],
            deck_wave_zoom: [DEFAULT_WAVE_ZOOM_SECS; 2],
            deck_waveform_cache,
            deck_waveform_gen: [0, 0],
            waveform_cache_tx,
            waveform_cache_rx,
            asio_probe: None,
            asio_probing: false,
            asio_probe_tx,
            asio_probe_rx,
            asio_check_tx,
            asio_check_rx,
            deck_visual_playhead,
            waveform_mode,
            waveform_style,
            deck_quantize: [false; 2],
            loop_beats: [4; 2],
            beat_jump_size: [4, 4],
            instant_double_flash: [0.0, 0.0],
            wide_pitch: [default_wide_pitch; 2],
            live_zoom_wave_rev: std::array::from_fn(|_| LiveRev::new()),
            library_scroll: ui::library_table::TableScroll::default(),
            deck_title_marquees: std::array::from_fn(|_| ui::dj_deck::TitleMarquee::default()),
            live_deck_title_offset: std::array::from_fn(|_| Live::new([0.0, 0.0])),
            live_playhead_seconds,
            last_zoom_position,
            last_phase_locked: [false; 2],
            last_active_master: MASTER_NONE,
            staged_clock: None,
            staged_meters: None,
            deck_backspinning,
            fx_hold: [false; 2],
            source_override,
            status,
            exit_confirmed: false,
            track_drag_hover: None,
            modal: None,
            popover: None,
            visible_single_deck: 0,
            held: HeldControls::default(),
            recording: RecordingUi::Idle,
            recording_view: Default::default(),
            encoder_check: Default::default(),
            take_export: None,
            transfer: transfer::Transfer::new(),
            recovered_offered: false,
            sample_names,
            sample_paths: std::array::from_fn(|_| None),
            sample_loads: SampleLoads::default(),
            sample_kit: None,
            custom_sample_kit_name: None,
            selected_pad: 0,
            pad_edit_mode: false,
            shift_held: false,
            last_hit_pad: None,
            pad_cue_active: None,
            pad_loop_mask: 0,
            live_pad_playhead: Live::new(0.0),
            pad_playhead_visible: false,
            midi,
            midi_host,
            dvs_ui_state: [(
                slktr_core::audio::dvs::DvsMode::Int,
                slktr_core::audio::dvs::DvsMachineState::Idle,
                slktr_core::audio::dvs::LockState::Unlocked,
                false,
                false,
            ); 2],
            midi_batch: Vec::with_capacity(128),
            live_text_buffer: String::with_capacity(48),
            mapping,
            learn: LearnSession::new(),
            module_presets: [None; ModuleKind::COUNT],
            live_meters: std::array::from_fn(|_| Live::new(0.0)),
            live_meters_b: std::array::from_fn(|_| Live::new(0.0)),
            live_pad_meters: std::array::from_fn(|_| Live::new(0.0)),
            live_siren: SegmentMeter::new(),
            live_peak_l: Live::new(0.0),
            live_peak_r: Live::new(0.0),
            live_rms_l: Live::new(0.0),
            live_rms_r: Live::new(0.0),
            live_gr: LiveText::new("GR 0.0 dB"),
            live_gr_segment: SegmentMeter::new(),
            live_gr_cells: std::array::from_fn(|_| Live::new(0.0)),
            live_limiter_cells: std::array::from_fn(|_| Live::new(0.0)),
            live_master_segments: std::array::from_fn(|_| SegmentMeter::new()),
            live_record_level: std::array::from_fn(|_| Live::new(0.0)),
            live_band_segments: std::array::from_fn(|_| {
                std::array::from_fn(|_| SegmentMeter::new())
            }),
            live_echo_return: Live::new(0.0),
            live_reverb_return: Live::new(0.0),
            live_echo_return_segment: SegmentMeter::new(),
            live_reverb_return_segment: SegmentMeter::new(),
            live_mic_segment: SegmentMeter::new(),
            live_talkover_duck: LiveText::new(""),
            mic_input_status,
            mic_ptt_hold: false,
            mic_visible: false,
            mic_clip_hold: false,
            mic_peak_hold: 0.0,
            mic_rms_hold: 0.0,
            talkover_duck_hold_db: 0.0,
            last_talkover_tenths: i32::MIN,
            deck_time_warning: [false; 2],
            live_time_warning: std::array::from_fn(|_| Live::new(1.0)),
            live_autodj_pulse: Live::new(1.0),
            clip_hold: false,
            clip_hold_lr: [false; 2],
            live_progress: std::array::from_fn(|_| Live::new(0.0)),
            live_elapsed: std::array::from_fn(|_| LiveText::new("0:00")),
            live_remaining: std::array::from_fn(|_| LiveText::new("-0:00")),
            live_elapsed_tenths: std::array::from_fn(|_| LiveText::new("00:00.0")),
            live_remaining_tenths: std::array::from_fn(|_| LiveText::new("-00:00.0")),
            tap_tempo: TapTempo::new(),
            meter_hold: [0.0; 4],
            meter_hold_b: [0.0; 4],
            live_input_meter_hold: [[0.0; 2]; 2],
            live_input_peak_hold: [[0.0; 2]; 2],
            pad_meter_hold: [0.0; PAD_COUNT],
            siren_meter_hold: 0.0,
            peak_hold_l: 0.0,
            peak_hold_r: 0.0,
            rms_hold_l: 0.0,
            rms_hold_r: 0.0,
            echo_return_hold: 0.0,
            reverb_return_hold: 0.0,
            gr_hold: 0.0,
            limiter_gr_hold: 0.0,
            clip_until: 0.0,
            clip_until_lr: [0.0; 2],
            last_poll: -1.0,
            last_control: -1.0,
            view_dirty: false,
            last_skin_check: 0.0,
            reported_skins: HashSet::new(),
            last_gr_tenths: i32::MIN,
            last_elapsed_secs: [i64::MIN; 2],
            last_remaining_secs: [i64::MIN; 2],
            last_elapsed_tenths: [i64::MIN; 2],
            last_remaining_tenths: [i64::MIN; 2],
            autodj: Default::default(),
            autodj_clock: 0.0,
            auto_popover_anchor: [0.; 4],
            mix_popover_anchor: [0.; 4],
            auto_crossfade: AutoCrossfade::default(),
            queue_panel_open: true,
            sidebar_width: initial_sidebar_width,
            queue_width,
            fx_visible: true,
        };
        if std::env::args().any(|argument| argument == "--autoplay") {
            state.engine.play_deck(0);
            state.deck_playing[0] = true;
        }
        state.apply_learn_options();
        state.reload_active_palette();
        state.report_broken_skins(&config_io::skins_dir());
        // Tests share one settings folder, so a test starts with every panel at its default.
        if !cfg!(test) {
            state.apply_layout_visibility();
        }
        for deck in 0..2 {
            let input = state.engine.deck_input_state(deck);
            if state.settings.dvs[deck].mode != slktr_core::audio::dvs::DvsMode::Int
                && input.is_failure()
            {
                state.diagnostics_log.warn(
                    diagnostics::LogCategory::Dvs,
                    format!("{} DVS: {input}", deck_label(deck)),
                );
            }
        }
        #[cfg(debug_assertions)]
        {
            staging::apply_crate_stage_env(&mut state);
            staging::apply_learn_stage_env(&mut state);
        }
        apply_sample_stage_env(&mut state);
        #[cfg(debug_assertions)]
        {
            staging::apply_live_preview_env(&mut state);
            staging::apply_dj_stage_env(&mut state);
            dvs::apply_dvs_preview_env(&mut state);
            staging::apply_smart_crate_stage_env(&mut state);
            staging::apply_footer_stage_env(&mut state);
            staging::apply_ask_stage_env(&mut state);
            staging::apply_export_stage_env(&mut state);
            staging::apply_transfer_stage_env(&mut state);
            #[cfg(debug_assertions)]
            state.apply_key_mode_stage_env();
            staging::apply_settings_stage_env(&mut state);
        }
        // A missing device or an unavailable phone route is normalised to a valid fallback at
        // boot; write that back only when normalisation changed the persisted selection.
        if settings_normalized {
            let _ = preset::save_settings(&state.settings);
        }
        if let Some(error) = state.persistence.take_failure_note() {
            state.status = say::MessageTheLastLibraryChangesWereNot {
                error: reason(&error),
            }
            .say();
        }
        if let Some(notice) = state.engine.take_skipped_asio_notice() {
            state.status = Text::from(notice);
        }
        state.start_file_check();
        // Tests share one settings folder, so they must not adopt each other's takes.
        if !cfg!(test) {
            state.engine.find_unsaved_recordings();
        }
        state.sync_single_deck_audio();
        state.rebuild_library_cache();
        for deck in 0..2 {
            state.rebuild_deck_waveform_cache(deck);
        }
        state
    }

    pub fn param(&self, id: ParamId) -> f32 {
        self.params.get(id)
    }

    fn arm_learn(&mut self, id: ParamId) -> bool {
        if !self.learn.arm(id) {
            return false;
        }
        self.status = say::MessageMidiLearnArmedMoveAControl {
            control: control_name(id),
        }
        .say();
        true
    }

    pub fn set_param(&mut self, id: ParamId, value: f32) {
        if self.arm_learn(id) {
            return;
        }
        if id == ParamId::CROSSFADER {
            self.handle_manual_crossfader_touch();
        } else if Self::manual_control(id) {
            self.disengage_manual_override();
        }
        self.sound_preset_active = None;
        self.params.set(id, value);
    }

    pub fn toggle_param(&mut self, id: ParamId) {
        if id == ParamId::MIC_ENABLED {
            self.toggle_mic_enabled();
            return;
        }
        if self.arm_learn(id) {
            return;
        }
        self.sound_preset_active = None;
        self.params.set_bool(id, !self.params.get_bool(id));
    }

    pub fn toggle_mic_panel(&mut self) {
        self.mic_visible = !self.mic_visible;
        if !self.mic_visible {
            self.release_mic_ptt_holds();
        }
        self.settings.layout_config.show_mic = self.mic_visible;
        self.save_layout();
    }

    pub fn mic_ptt_active(&self) -> bool {
        self.mic_ptt_hold
    }

    fn set_mic_ptt_hold(&mut self, held: bool) {
        self.mic_ptt_hold = held;
        self.engine.set_mic_ptt_hold(held);
    }

    pub fn toggle_mic_enabled(&mut self) {
        if self.arm_learn(ParamId::MIC_ENABLED) {
            return;
        }
        let next = !self.params.get_bool(ParamId::MIC_ENABLED);
        if !next {
            self.release_mic_ptt_holds();
        }
        match self.engine.set_mic_enabled(next) {
            Ok(()) => {
                self.mic_input_status = self.engine.mic_input_state();
                self.status = if next {
                    say::MessageMicOn {
                        device: self.mic_input_device_name(),
                    }
                    .say()
                } else {
                    TextKey::MessageMicOff.into()
                };
            }
            Err(failure) => {
                self.mic_input_status = failure.clone();
                self.status = say::MessageMic {
                    error: reason(&failure),
                }
                .say();
            }
        }
    }

    pub fn mic_input_device_name(&self) -> String {
        self.settings.mic_input_device.clone().unwrap_or_else(|| {
            TextKey::StatusSystemDefaultCaps
                .text(self.settings.locale)
                .to_owned()
        })
    }

    pub fn set_mic_input_device(&mut self, name: Option<String>) {
        match self.engine.set_mic_input_device(name.clone()) {
            Ok(()) => {
                self.settings.audio_routing.mic.device =
                    name.map(slktr_core::audio::routing::DeviceRef::from_name);
                self.settings.mirror_routing_to_legacy_fields();
                self.status = match preset::save_settings(&self.settings) {
                    Ok(()) => say::MessageMicInput {
                        device: self.mic_input_device_name(),
                    }
                    .say(),
                    Err(error) => say::MessageMicInputChangedCouldNotSave {
                        error: reason(&error),
                    }
                    .say(),
                };
                self.mic_input_status = self.engine.mic_input_state();
                self.sync_audio_routing_ui();
            }
            Err(failure) => {
                self.status = say::MessageMicInput {
                    device: reason(&failure),
                }
                .say();
                self.diagnostics_log
                    .error(diagnostics::LogCategory::Audio, self.status.en());
                self.mic_input_status = failure;
            }
        }
    }

    /// Master-clock election is a radio group: enabling one deck clears the other.
    pub fn toggle_deck_master(&mut self, deck: usize) {
        let deck = deck.min(1);
        let id = ParamId::DECK_MASTERS[deck];
        if self.arm_learn(id) {
            return;
        }
        let enable = !self.params.get_bool(id);
        for (index, master) in ParamId::DECK_MASTERS.iter().enumerate() {
            self.params.set_bool(*master, enable && index == deck);
        }
        self.sound_preset_active = None;
        self.status = if enable {
            say::MessageIsTheMasterClock {
                deck: deck_text(deck),
            }
            .say()
        } else {
            TextKey::MessageMasterClockReleased.into()
        };
    }

    pub fn fx_hold_active(&self, deck: usize) -> bool {
        self.fx_hold[deck.min(1)]
    }

    /// Applies a runtime FX HOLD state. This never touches `ParamStore`, presets or crate files.
    fn set_fx_hold(&mut self, deck: usize, held: bool) {
        let deck = deck.min(1);
        if self.fx_hold[deck] == held {
            self.engine.set_deck_fx_hold(deck, held);
            return;
        }
        self.fx_hold[deck] = held;
        self.engine.set_deck_fx_hold(deck, held);
        self.status = if held {
            say::MessageFxHold {
                deck: deck_text(deck),
                effect: if self.params.get_bool(ParamId::DECK_FX_ENABLED[deck]) {
                    TextKey::FxPunchDry
                } else {
                    TextKey::FxPunchWet
                },
            }
            .say()
        } else {
            say::MessageFxHoldReleased {
                deck: deck_text(deck),
            }
            .say()
        };
    }

    pub(crate) fn enter_key_mode(&mut self) {
        if self.learn.active() {
            self.learn.toggle();
        }
        self.close_settings();
        // Unapplied audio edits keep Settings open, and KEY mode works on the console behind it.
        if self.settings_open() {
            return;
        }
        self.close_top_popover();
        self.cancel_keybind_capture();
        self.key_mode = true;
        self.status = TextKey::StatusKeyModeOn.into();
    }

    pub(crate) fn exit_key_mode(&mut self) {
        if !self.key_mode {
            return;
        }
        self.key_mode = false;
        self.cancel_keybind_capture();
        self.status = TextKey::StatusKeyModeOff.into();
    }

    pub(crate) fn toggle_key_mode(&mut self) {
        if self.key_mode {
            self.exit_key_mode();
        } else {
            self.enter_key_mode();
        }
    }

    /// Screenshot staging: `SLKTR_STAGE_KEY_MODE=1` turns `KEY` mode on with a key conflict
    /// waiting for Swap or Cancel; `armed` stops at the armed control. Headless only, and nothing
    /// is saved.
    #[cfg(debug_assertions)]
    fn apply_key_mode_stage_env(&mut self) {
        if !rune::is_headless() {
            return;
        }
        let Ok(stage) = std::env::var("SLKTR_STAGE_KEY_MODE") else {
            return;
        };
        self.enter_key_mode();
        let target = ActionId::DeckPlayPause(0);
        let other = ActionId::DeckPlayPause(1);
        match self.settings.keybinds.chord_for(other) {
            Some(chord) if !stage.trim().eq_ignore_ascii_case("armed") => {
                self.keybind_conflict = Some((target, chord, other));
            }
            _ => self.keybind_capture = Some(target),
        }
    }

    pub fn toggle_midi_learn(&mut self) {
        if self.learn.toggle() {
            self.exit_key_mode();
            self.status = TextKey::StatusMidiLearnOn.into();
        } else {
            self.status = TextKey::StatusMidiLearnOff.into();
        }
    }

    pub fn clear_armed_mapping(&mut self) {
        let Some(target) = self.learn.selected() else {
            self.status = TextKey::StatusMidiNoControl.into();
            return;
        };
        let name: Text = match target {
            LearnTarget::Param(id) => {
                self.mapping.clear_param(id);
                control_name(id)
            }
            LearnTarget::Action(action) => {
                self.mapping.clear_action(action);
                action_label(action).into()
            }
        };
        self.learn.clear_armed();
        match preset::save_default_mapping(&self.mapping) {
            Ok(()) => self.status = say::MessageClearedMidiBindingsFor { name: &name }.say(),
            Err(error) => {
                self.status = say::MessageClearedInMemoryCouldNotSave {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn toggle_play(&mut self, deck: usize) {
        if self.deck_source_live(deck) {
            self.status = say::MessageIsInLiveModePlayAnd {
                deck: deck_text(deck),
            }
            .say();
            return;
        }
        self.disengage_manual_override();
        if self.engine.is_playing_deck(deck) {
            // Pausing means silence: a load in progress must not start the deck again.
            self.engine.cancel_load_autoplay(deck);
        }
        self.engine.toggle_play_deck(deck);
        self.deck_playing[deck] = self.engine.is_playing_deck(deck);
        let label = deck_text(deck);
        self.status = if self.deck_playing[deck] {
            say::MessagePlayingCutTheBandsThenThrow { deck: &label }.say()
        } else {
            say::MessagePausedTheEchoAndReverbTails { deck: &label }.say()
        };
    }

    pub fn show_exit_confirm(&self) -> bool {
        matches!(self.confirmation(), Some(PendingModal::Exit))
    }

    pub fn stop_pending(&self) -> bool {
        matches!(self.confirmation(), Some(PendingModal::Stop))
    }

    pub fn pending_deck_drop(&self) -> Option<&PendingDeckDrop> {
        match self.confirmation() {
            Some(PendingModal::DeckDrop(pending)) => Some(pending),
            _ => None,
        }
    }

    pub fn pending_source_switch(&self) -> Option<&PendingSourceSwitch> {
        match self.confirmation() {
            Some(PendingModal::SourceSwitch(pending)) => Some(pending),
            _ => None,
        }
    }

    /// Global Stop / Panic: pauses both decks (a load in progress lands paused), stops the sampler, silences active live inputs,
    /// releases every held control and clears runaway echo/reverb tails. User settings, presets, gains,
    /// isolators, crossfader, master and recorded takes are left untouched. Idempotent and safe
    /// during MIDI learn (it writes parameters directly and never arms learn).
    fn request_stop(&mut self) {
        self.ask(PendingModal::Stop);
    }
    fn resolve_stop(&mut self, confirmed: bool) {
        let asked = self.take_confirmation(|ask| *ask == PendingModal::Stop);
        if asked.is_some() && confirmed {
            self.global_stop();
        }
    }
    pub fn global_stop(&mut self) {
        self.disengage_manual_override();
        self.release_all_holds();
        for deck in 0..2 {
            // Before the pause: a load landing in between would start the deck again.
            self.engine.cancel_load_autoplay(deck);
            if self.engine.is_backspinning(deck) || self.deck_backspinning[deck] {
                // play_deck is the engine's public path that requests backspin cancellation;
                // pause immediately after so the deck does not start playing.
                self.engine.play_deck(deck);
            }
            self.engine.pause_deck(deck);
            self.deck_playing[deck] = false;
            self.deck_backspinning[deck] = false;
        }
        self.engine.stop_all_samples();
        self.engine.stop_cue_sample();
        self.pad_cue_active = None;
        self.pad_loop_mask = 0;
        self.last_hit_pad = None;
        stop_latched_fx(&self.params);
        for deck in 0..2 {
            self.set_deck_input(deck, self.deck_input(deck).with_mute());
        }
        self.engine.clear_fx_tails();
        self.status = TextKey::MessageGlobalStopDecksPausedSamplerStopped.into();
    }

    fn close_activity_snapshot(&self) -> ([bool; 2], [bool; 2], bool, CloseRecordingState) {
        let playing = std::array::from_fn(|deck| {
            self.deck_playing[deck] || self.engine.is_playing_deck(deck)
        });
        let live = std::array::from_fn(|deck| {
            self.deck_source_live(deck) || self.engine.deck_source_live(deck)
        });
        let looping_pads = self.pad_loop_mask != 0 || self.engine.sampler_loop_mask() != 0;
        let recording = CloseRecordingState::from_ui(&self.recording);
        (playing, live, looping_pads, recording)
    }

    /// Pure-state summary of everything that close/quit would interrupt. An idle app returns
    /// an empty list so closing needs no prompt.
    fn close_activity_reasons(&self) -> Vec<&'static str> {
        let (playing, live, looping_pads, recording) = self.close_activity_snapshot();
        close_activity_reasons_for(self.settings.locale, playing, live, looping_pads, recording)
    }

    /// Status lines shown by the custom exit confirmation modal. Empty for a clean close.
    pub(crate) fn exit_confirm_reasons(&self) -> Vec<&'static str> {
        self.close_activity_reasons()
    }

    /// Opens the custom in-app exit modal unless the exit has already been confirmed.
    pub fn request_exit_confirmation(&mut self) {
        if !self.exit_confirmed {
            self.ask(PendingModal::Exit);
        }
    }

    /// Cancels the exit confirmation modal and keeps the app running.
    pub fn cancel_exit_confirmation(&mut self) {
        self.take_confirmation(|ask| *ask == PendingModal::Exit);
    }

    /// Confirms exiting: hides the modal and allows the pending close to proceed.
    pub fn confirm_exit_confirmation(&mut self) {
        self.take_confirmation(|ask| *ask == PendingModal::Exit);
        self.exit_confirmed = true;
    }

    pub fn toggle_kill(&mut self, index: usize) {
        self.toggle_band_kill(0, index);
    }

    pub fn toggle_band_kill(&mut self, deck: usize, index: usize) {
        self.disengage_manual_override();
        let id = ParamId::BAND_KILLS[deck][index];
        if self.arm_learn(id) {
            return;
        }
        self.params.toggle_band_kill(deck, index);
    }

    /// Saves a mixer choice. Tests share one settings folder and run side by side, so they keep it
    /// in memory.
    fn save_mixer_choice(&self) -> Result<(), String> {
        if cfg!(test) {
            Ok(())
        } else {
            preset::save_settings(&self.settings)
        }
    }

    /// Changes the isolator mode of both decks and saves it. Stored band values are kept.
    pub fn set_isolator_mode(&mut self, mode: IsolatorMode) {
        self.params
            .apply_isolator_mode_with_overrides(mode, self.settings.deck_mixer.custom_crossovers);
        // The same gain can now sit at another knob position, so controllers must pick up again.
        for id in ParamId::BAND_GAINS.into_iter().flatten() {
            self.midi_host.soft_takeover.reset_param(id);
        }
        self.settings.isolator_mode = mode;
        self.status = match self.save_mixer_choice() {
            Ok(()) => say::MessageIsolator { mode: mode.label() }.say(),
            Err(error) => say::MessageIsolatorCouldNotSaveSettings {
                mode: mode.label(),
                error: reason(&error),
            }
            .say(),
        };
    }

    /// Chooses whether a deck's top-right knob is its trim or its channel fader.
    pub fn set_deck_knob_mode(&mut self, deck: usize, mode: DeckKnobMode) {
        self.settings.deck_knob_mode[deck] = mode;
        if let Err(error) = self.save_mixer_choice() {
            self.status = say::StatusSettingsSaveFailed { error }.say();
        }
    }

    fn deck_knob_shows_volume(&self, deck: usize) -> bool {
        self.settings.deck_knob_mode[deck] == DeckKnobMode::Vol
    }

    /// Redraws while AutoDJ fades a deck whose knob shows VOL, once per visible step.
    fn follow_fading_volume_knob(&mut self) -> bool {
        let deck = self
            .autodj
            .fading_deck()
            .filter(|&deck| self.deck_knob_shows_volume(deck));
        let step = deck.map(|deck| {
            let position = params::channel_fader_from_db(self.param(ParamId::DECK_FADERS[deck]));
            (position * 100.0).round() as u8
        });
        std::mem::replace(&mut self.fading_knob_step, step) != step
    }

    /// Whether this deck's channel fader is below 0 dB while no control on screen shows it. A
    /// fader that AutoDJ is fading out does not count, because AutoDJ puts it back.
    pub fn hidden_fader_low(&self, deck: usize) -> bool {
        let deck_visible =
            self.settings.layout == LayoutMode::DualDeck || self.visible_single_deck == deck;
        deck_visible
            && self.library_visible
            && (self.deck_source_live(deck) || !self.deck_knob_shows_volume(deck))
            && self.autodj.fading_deck() != Some(deck)
            && self.param(ParamId::DECK_FADERS[deck]) < -0.05
    }

    /// Synchronizes single-deck audio lock (`SINGLE_DECK_MODE` + `single_deck_side`) and hidden
    /// crossfader parking with `settings.layout`, `visible_single_deck`, and `autodj.is_busy()`.
    pub fn sync_single_deck_audio(&mut self) {
        if self.settings.layout == LayoutMode::SingleDeck {
            let busy = self.autodj.is_busy();
            let side = self.visible_single_deck.min(1);
            self.engine.set_single_deck_side(side);
            if !busy {
                let target_xf = if side == 0 { -1.0 } else { 1.0 };
                self.params.set(ParamId::CROSSFADER, target_xf);
            }
            self.params.set_bool(ParamId::SINGLE_DECK_MODE, !busy);
        } else {
            self.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
        }
    }

    pub fn set_layout(&mut self, layout: LayoutMode) {
        self.close_dropdown();
        for deck in 0..2 {
            self.pitch_press(deck, 0, false);
        }
        self.settings.layout = layout;
        self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
        if layout == LayoutMode::SingleDeck {
            let p0 = self.engine.is_playing_deck(0);
            let p1 = self.engine.is_playing_deck(1);
            let active_deck = match self.autodj.phase() {
                autodj::AutoDjPhase::Transitioning { source_deck, .. } => source_deck.min(1),
                _ if p1 && !p0 => 1,
                _ if p0 && !p1 => 0,
                _ if p0 && p1 => usize::from(self.params.get(ParamId::CROSSFADER) >= 0.0),
                _ => self.visible_single_deck.min(1),
            };
            self.visible_single_deck = active_deck;
            self.crate_deck = active_deck;
        }
        self.sync_single_deck_audio();
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => say::MessageConsoleLayout {
                layout: match layout {
                    LayoutMode::SingleDeck => TextKey::Common1DeckCaps,
                    LayoutMode::DualDeck => TextKey::Common2DeckCaps,
                },
            }
            .say(),
            Err(error) => say::StatusSettingsSaveFailed {
                error: reason(&error),
            }
            .say(),
        };
    }

    pub fn toggle_layout(&mut self) {
        self.set_layout(self.settings.layout.toggled());
    }

    pub fn console_mode(&self) -> ConsoleMode {
        self.settings.console_mode
    }

    pub fn set_console_mode(&mut self, mode: ConsoleMode) {
        self.close_header_popover();
        self.close_dropdown();
        self.settings.console_mode = mode;
        self.master_side_mode = [MasterSideMode::for_console_mode(mode); 2];
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => say::MessageConsoleMode { mode: mode.label() }.say(),
            Err(error) => say::StatusSettingsSaveFailed {
                error: reason(&error),
            }
            .say(),
        };
    }

    pub fn master_side_mode(&self, deck: usize) -> MasterSideMode {
        self.master_side_mode[deck.min(1)]
    }

    pub fn set_master_side_mode(&mut self, deck: usize, mode: MasterSideMode) {
        let deck = deck.min(1);
        self.master_side_mode[deck] = mode;
        self.status = say::MessageMasterBank {
            deck: deck_text(deck),
            bank: match mode {
                MasterSideMode::Fx => "FX",
                MasterSideMode::Iso => "ISO",
            },
        }
        .say();
    }

    pub fn toggle_console_mode(&mut self) {
        self.set_console_mode(self.settings.console_mode.toggled());
    }

    pub fn toggle_dj_library(&mut self) {
        self.close_header_popover();
        self.library_visible = !self.library_visible;
        self.close_library_menu();
        self.library_cancel_create_crate();
        if self.library_visible {
            self.queue_panel_open = true;
            self.status = TextKey::StatusLibraryActive.into();
        } else {
            self.status = TextKey::StatusIsolatorsVisible.into();
        }
        self.settings.layout_config.show_library = self.library_visible;
        self.save_layout();
    }

    pub fn toggle_fx_console(&mut self) {
        self.fx_visible = !self.fx_visible;
        self.settings.layout_config.show_fx_rack = self.fx_visible;
        self.save_layout();
    }

    pub fn deck_artist(&self, deck: usize) -> &str {
        &self.deck_artists[deck.min(1)]
    }

    /// True from an accepted load until its outcome has been adopted. Until then the deck's
    /// identity fields describe the track it had before.
    pub fn deck_loading(&self, deck: usize) -> bool {
        self.engine.unsettled_deck_load(deck).is_some()
    }

    fn resolve_artist_for_path(&self, deck: usize, path: &Path) -> String {
        if let Some(artist) = self
            .analysis_cache
            .get(path)
            .and_then(|analysis| analysis.artist.as_deref())
            .map(str::trim)
            .filter(|artist| !artist.is_empty())
        {
            return artist.to_owned();
        }
        for crate_list in [self.crate_for(deck), self.crate_for(1 - deck)] {
            if let Some(artist) = crate_list
                .entries
                .iter()
                .find(|entry| entry.path == path)
                .and_then(|entry| entry.artist.as_deref())
                .map(str::trim)
                .filter(|artist| !artist.is_empty())
            {
                return artist.to_owned();
            }
            for vcrate in &crate_list.virtual_crates {
                for playlist in &vcrate.playlists {
                    if let Some(track) = playlist
                        .tracks
                        .iter()
                        .find(|track| track.path == path && !track.artist.trim().is_empty())
                    {
                        return track.artist.trim().to_owned();
                    }
                }
            }
        }
        String::new()
    }

    fn compact(&self) -> bool {
        self.window_size()[0] < 1440.
    }
    fn toggle_sampler_panel(&mut self) {
        if self.window_size()[1] < ui::INLINE_SAMPLER_HEIGHT {
            self.sampler_drawer = !self.sampler_drawer;
            return;
        }
        self.settings.sampler_hidden = self.sampler_visible();
        self.settings.layout_config.show_sampler = !self.settings.sampler_hidden;
        if let Err(error) = preset::save_settings(&self.settings) {
            self.status = say::MessageCouldNotSaveSamplerPreference {
                error: reason(&error),
            }
            .say();
        }
    }
    fn toggle_analysis(&mut self) {
        self.library_action(if self.analysis_progress().active {
            LibraryAction::CancelAnalysis
        } else {
            LibraryAction::AnalyzeSelection(AnalysisScope::View)
        })
    }
    fn sampler_visible(&self) -> bool {
        !self.settings.sampler_hidden
    }

    fn analysis_progress(&self) -> AnalysisProgress {
        let job = self.bulk_analysis.as_ref();
        AnalysisProgress {
            active: job.is_some(),
            done: job.map_or(0, |j| j.completed),
            total: job.map_or(0, |j| {
                if j.collector_done {
                    j.total
                } else {
                    j.total_hint
                }
            }),
        }
    }

    // ── Unified Library UI contract methods (Phase 3) ─────────────────────────────────────

    fn sync_crates_into_library(&mut self) {
        let mut entry_keys: HashSet<String> = self
            .library
            .entries
            .iter()
            .map(|entry| track_meta::path_cache_key(&entry.path))
            .collect();
        let mut folder_keys: HashSet<String> = self
            .library
            .folders
            .iter()
            .map(|folder| track_meta::path_cache_key(folder))
            .collect();
        let mut vcrate_ids: HashSet<String> = self
            .library
            .virtual_crates
            .iter()
            .map(|vcrate| vcrate.id.clone())
            .collect();
        for list in [&self.crate_a, &self.crate_b] {
            for entry in &list.entries {
                if entry_keys.insert(track_meta::path_cache_key(&entry.path)) {
                    self.library.entries.push(entry.clone());
                }
            }
            for folder in &list.folders {
                if folder_keys.insert(track_meta::path_cache_key(folder)) {
                    self.library.folders.push(folder.clone());
                }
            }
            for vcrate in &list.virtual_crates {
                if vcrate_ids.insert(vcrate.id.clone()) {
                    self.library.virtual_crates.push(vcrate.clone());
                }
            }
        }
        // Propagate any cached tag artist into local CrateEntry records.
        for entry in &mut self.library.entries {
            if entry.artist.is_none()
                && let Some(artist) = self
                    .analysis_cache
                    .get(&entry.path)
                    .and_then(|analysis| analysis.artist.as_ref())
                    .filter(|artist| !artist.trim().is_empty())
            {
                entry.artist = Some(artist.clone());
            }
        }
        // Any pushes or artist propagation above invalidate cached search/sidebar indexes.
        self.library.invalidate_indexes();
    }

    pub fn library_search_changed(&mut self) {
        self.clear_library_selection();
        self.library_search_pending = true;
    }

    pub fn rebuild_library_cache(&mut self) {
        self.refresh_smart_crate_counts();
        self.rebuild_library_view_cache();
    }

    /// Rebuilds the row view without forcing a smart-crate recount. Background analysis marks
    /// counts stale and recounts them once the batch settles.
    fn rebuild_library_view_cache(&mut self) {
        self.library_search_pending = false;
        self.library_view_revision = self.library_view_revision.wrapping_add(1);
        self.library.selection = self.library_selection.clone();
        self.library.sort_column = self.library_sort_column;
        self.library.sort_direction = self.library_sort_direction;
        self.library.search_text = self.library_search_edit.text.clone();
        self.library.key_match_only = self.library_key_match_only;
        self.library.bpm_window_pct = self
            .library_bpm_window_active
            .then_some(DEFAULT_BPM_WINDOW_PCT);
        let ref_deck = if self.settings.layout == LayoutMode::SingleDeck {
            self.visible_single_deck.min(1)
        } else {
            0
        };
        let reference = self.crate_reference_for(ref_deck);
        let deck_paths = std::array::from_fn(|deck| {
            if self.settings.layout == LayoutMode::SingleDeck
                && deck != self.visible_single_deck.min(1)
            {
                &None
            } else {
                &self.deck_track_paths[deck]
            }
        });
        self.library.rebuild_view_cache(
            &self.analysis_cache,
            reference,
            deck_paths,
            self.settings.key_notation,
            &mut self.library_view_cache,
        );
        if let Some(selected) = self.library_selected_row
            && self
                .library_path(selected)
                .is_none_or(|p| !self.library_selected_paths.contains(&p))
        {
            self.library_selected_row = (0..self.library_view_cache.rows.len()).find(|&i| {
                self.library_path(i)
                    .is_some_and(|p| self.library_selected_paths.contains(&p))
            });
        }
    }

    /// Updates the TIME-sorted library view after a duration change by moving only the rows
    /// that changed. Returns false when the caller must schedule a full rebuild instead.
    fn update_library_view_after_duration(&mut self) -> bool {
        if self.library_search_pending {
            return false;
        }
        self.library.selection = self.library_selection.clone();
        self.library.sort_column = self.library_sort_column;
        self.library.sort_direction = self.library_sort_direction;
        self.library.search_text = self.library_search_edit.text.clone();
        self.library.key_match_only = self.library_key_match_only;
        self.library.bpm_window_pct = self
            .library_bpm_window_active
            .then_some(DEFAULT_BPM_WINDOW_PCT);
        let ref_deck = if self.settings.layout == LayoutMode::SingleDeck {
            self.visible_single_deck.min(1)
        } else {
            0
        };
        let reference = self.crate_reference_for(ref_deck);
        let deck_paths = std::array::from_fn(|deck| {
            if self.settings.layout == LayoutMode::SingleDeck
                && deck != self.visible_single_deck.min(1)
            {
                &None
            } else {
                &self.deck_track_paths[deck]
            }
        });
        let selected_row = self.library_selected_row;
        let selected_id =
            selected_row.and_then(|index| self.library_view_cache.rows.get(index).cloned());
        let outcome = self.library.apply_duration_changes_to_view_cache(
            reference,
            deck_paths,
            &mut self.library_view_cache,
        );
        if outcome != library::DurationViewUpdate::Updated {
            return false;
        }
        self.library_view_revision = self.library_view_revision.wrapping_add(1);
        if selected_row.is_some() {
            self.library_selected_row = selected_id
                .and_then(|old_id| {
                    self.library_view_cache
                        .rows
                        .iter()
                        .position(|id| id == &old_id)
                })
                .or_else(|| {
                    (0..self.library_view_cache.rows.len()).find(|&i| {
                        self.library_path(i)
                            .is_some_and(|p| self.library_selected_paths.contains(&p))
                    })
                });
        }
        true
    }

    pub fn library_search_text(&self) -> &str {
        self.library_search_edit.text.as_str()
    }

    pub fn set_library_search_text(&mut self, text: String) {
        self.library_search_edit.replace_text(text);
        self.library_search_changed();
    }

    pub fn library_toggle_key_match(&mut self) {
        self.clear_library_selection();
        self.library_key_match_only = !self.library_key_match_only;
        self.rebuild_library_cache();
    }

    pub fn library_toggle_bpm_window(&mut self) {
        self.clear_library_selection();
        self.library_bpm_window_active = !self.library_bpm_window_active;
        self.rebuild_library_cache();
    }

    pub fn library_reference_key_label(&self) -> Option<String> {
        self.crate_reference_for(0)
            .key
            .map(|key| key.notation(self.settings.key_notation))
    }

    pub fn library_reference_bpm_label(&self) -> Option<String> {
        self.crate_reference_for(0)
            .bpm
            .map(|bpm| format!("{bpm:.1}"))
    }

    pub fn library_counts(&self) -> (usize, usize) {
        (
            self.library_view_cache.rows.len(),
            self.library_view_cache.total_tracks,
        )
    }

    pub fn library_select_sidebar(
        &mut self,
        selection: crate::track_meta::LibrarySidebarSelection,
    ) {
        if self.library_selection != selection {
            self.library_selection = selection;
            self.clear_library_selection();
            self.rebuild_library_cache();
        }
    }

    pub fn library_toggle_sidebar_expand(
        &mut self,
        selection: &crate::track_meta::LibrarySidebarSelection,
    ) {
        if !self.library.expanded_nodes.remove(selection) {
            self.library.expanded_nodes.insert(selection.clone());
        }
        self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
    }

    pub fn library_all_tracks_count(&self) -> usize {
        self.library.total_track_count()
    }

    pub fn library_prepare_count(&self) -> usize {
        self.library.prepare.len()
    }

    pub fn library_custom_crates(&self) -> Vec<crate::track_meta::LibrarySidebarItem> {
        self.library.sidebar_custom_crates()
    }

    pub fn library_imported_items(&self) -> Vec<crate::track_meta::LibrarySidebarItem> {
        self.library.sidebar_imported_items()
    }

    pub fn library_folder_items(&self) -> Vec<crate::track_meta::LibrarySidebarItem> {
        self.library.sidebar_folder_items()
    }

    /// Count for the sidebar only. It can be up to two seconds behind while analysis runs; an open
    /// smart crate and the remote commands work out their own tracks.
    pub fn smart_crate_count(&self, id: &str) -> usize {
        self.smart_crate_counts.get(id).copied().unwrap_or(0)
    }

    pub(crate) fn refresh_smart_crate_counts(&mut self) {
        self.smart_crate_counts =
            smart_crate::evaluate_smart_crate_counts(&self.library, &self.analysis_cache)
                .into_iter()
                .collect();
        self.smart_crate_counts_stale = false;
        self.smart_crate_batch_started = None;
        self.smart_crate_recount_at = None;
        #[cfg(test)]
        {
            self.smart_crate_recounts = self.smart_crate_recounts.wrapping_add(1);
        }
    }

    /// Marks smart-crate counts stale after background analysis. They are recounted once results
    /// have been quiet for [`SMART_CRATE_RECOUNT_SETTLE`], and at least every
    /// [`SMART_CRATE_RECOUNT_MAX_DELAY`] while a long scan keeps finishing tracks.
    fn mark_smart_crate_counts_stale(&mut self, now: Instant) {
        if !self.smart_crate_counts_stale {
            self.smart_crate_counts_stale = true;
            self.smart_crate_batch_started = Some(now);
        }
        let started = self.smart_crate_batch_started.unwrap_or(now);
        let quiet_due = now + SMART_CRATE_RECOUNT_SETTLE;
        let cap_due = started + SMART_CRATE_RECOUNT_MAX_DELAY;
        self.smart_crate_recount_at = Some(quiet_due.min(cap_due));
    }

    /// Runs a pending smart-crate recount when its settle or cap deadline has arrived.
    fn poll_smart_crate_counts(&mut self, now: Instant) -> bool {
        if !self.smart_crate_counts_stale {
            return false;
        }
        if self.smart_crate_recount_at.is_some_and(|due| now >= due) {
            self.refresh_smart_crate_counts();
            true
        } else {
            false
        }
    }

    pub(crate) fn open_smart_crate_modal_create(&mut self) {
        self.open_editor(Editor::SmartCrate(Box::new(SmartCrateModal {
            id: None,
            name: TextEdit::default(),
            match_mode: MatchMode::All,
            rules: vec![SmartCrateRuleDraft::default()],
            error: None,
        })));
    }

    pub(crate) fn open_smart_crate_modal_edit(&mut self, id: &str) {
        let Some(smart_crate) = self.library.smart_crate(id).cloned() else {
            return;
        };
        self.open_editor(Editor::SmartCrate(Box::new(SmartCrateModal {
            id: Some(smart_crate.id.clone()),
            name: TextEdit::new(&smart_crate.name),
            match_mode: smart_crate.match_mode,
            rules: smart_crate
                .rules
                .iter()
                .map(SmartCrateRuleDraft::from_rule)
                .collect(),
            error: None,
        })));
    }

    pub(crate) fn save_smart_crate_modal(&mut self) {
        if self.library_writes_paused() {
            return;
        }
        let Some(modal) = self.smart_crate_editor() else {
            return;
        };
        let editing_id = modal.id.clone();
        let draft = modal.to_smart_crate();
        let saved_name = draft.name.clone();
        let result = match editing_id.clone() {
            Some(id) => self.library.update_smart_crate(draft).map(|()| id),
            None => self.library.add_smart_crate(draft),
        };
        match result {
            Ok(id) => {
                self.close_editor();
                if editing_id.is_none() {
                    self.library_selection = track_meta::LibrarySidebarSelection::SmartCrate(id);
                    self.clear_library_selection();
                }
                self.library.invalidate_indexes();
                self.rebuild_library_cache();
                self.schedule_library_save();
                self.status = say::StatusSmartCrateSaved { name: &saved_name }.say();
            }
            Err(error) => {
                if let Some(modal) = self.smart_crate_editor_mut() {
                    modal.error = Some(error);
                }
            }
        }
    }

    pub(crate) fn delete_smart_crate(&mut self, id: &str) -> bool {
        let removed = self.library.remove_smart_crate(id);
        if removed {
            if self.library_selection
                == track_meta::LibrarySidebarSelection::SmartCrate(id.to_owned())
            {
                self.library_selection = track_meta::LibrarySidebarSelection::AllTracks;
            }
            self.clear_library_selection();
            self.rebuild_library_cache();
            self.schedule_library_save();
            self.status = TextKey::StatusSmartCrateDeleted.into();
        }
        removed
    }

    pub(crate) fn delete_smart_crate_from_modal(&mut self) {
        let Some(id) = self.smart_crate_editor().and_then(|modal| modal.id.clone()) else {
            return;
        };
        self.close_editor();
        if !self.delete_smart_crate(&id) {
            self.status = TextKey::StatusSmartCrateMissing.into();
        }
    }

    pub(crate) fn open_track_tag_modal(&mut self, path: PathBuf) {
        let title = self.library.title_for_path(&path);
        let analysis = self.analysis_cache.get(&path);
        let genre = analysis
            .and_then(|analysis| analysis.genre.clone())
            .unwrap_or_default();
        let riddim = analysis
            .and_then(|analysis| analysis.riddim.clone())
            .unwrap_or_default();
        let tags = analysis
            .map(|analysis| analysis.tags.join(", "))
            .unwrap_or_default();
        self.open_editor(Editor::TrackTags(Box::new(TrackTagModal {
            path,
            title,
            genre: TextEdit::new(&genre),
            riddim: TextEdit::new(&riddim),
            tags: TextEdit::new(&tags),
            error: None,
        })));
    }

    pub(crate) fn save_track_tag_modal(&mut self) {
        let Some(modal) = self.track_tag_editor() else {
            return;
        };
        let path = modal.path.clone();
        let genre = modal.genre.text.clone();
        let riddim = modal.riddim.text.clone();
        let tags = modal
            .tags
            .text
            .split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned)
            .collect();
        self.close_editor();
        self.save_track_tags(path, genre, riddim, tags);
    }

    pub fn save_track_tags(
        &mut self,
        path: PathBuf,
        genre: String,
        riddim: String,
        tags: Vec<String>,
    ) {
        if self.library_writes_paused() {
            return;
        }
        self.analysis_cache.set_track_tags(
            &path,
            track_meta::normalize_tag_text(&genre),
            track_meta::normalize_tag_text(&riddim),
            tags,
        );
        self.library.invalidate_analysis();
        self.republish_analysis_for_path(&path);
        self.rebuild_library_cache();
        self.schedule_library_save();
        let title = self.library.title_for_path(&path);
        self.status = say::StatusTagsSaved { title: &title }.say();
    }

    fn begin_crate_edit(&mut self, rename: Option<String>, paths: Vec<PathBuf>) {
        self.close_library_menu();
        self.library_creating_crate = true;
        self.library_new_crate_edit = TextEdit::new(rename.as_deref().unwrap_or_default());
        self.library_renaming = rename;
        self.library_new_tracks = paths;
    }

    fn library_cancel_create_crate(&mut self) {
        self.library_creating_crate = false;
        self.library_renaming = None;
        self.library_new_tracks.clear();
        self.library_new_crate_edit = TextEdit::default();
    }

    fn commit_library_edit(&mut self) {
        let name = self.library_new_crate_edit.text.trim().to_owned();
        let action = match self.library_renaming.take() {
            Some(id) => LibraryAction::RenameCrate(id, name),
            None => LibraryAction::CreateCrate(name),
        };
        self.library_action(action);
        self.library_cancel_create_crate();
    }

    fn clear_library_selection(&mut self) {
        self.library_anchor = None;
        self.library_selected_paths.clear();
        self.library_selected_row = None;
        self.close_library_menu();
    }

    pub(crate) fn library_path(&self, index: usize) -> Option<PathBuf> {
        match self.library_view_cache.rows.get(index)? {
            track_meta::LibraryRowId::Local(i) => Some(self.library.entries.get(*i)?.path.clone()),
            track_meta::LibraryRowId::Virtual {
                crate_id,
                playlist,
                track,
            } => {
                let source = self
                    .library
                    .virtual_crates
                    .iter()
                    .find(|v| v.id == *crate_id)?;
                let (first, rest) = playlist.split_first()?;
                let mut node = source.playlists.get(*first)?;
                for i in rest {
                    node = node.children.get(*i)?;
                }
                Some(node.tracks.get(*track)?.path.clone())
            }
        }
    }

    pub(crate) fn select_library_row(&mut self, index: usize, shift: bool, ctrl: bool) {
        let Some(path) = self.library_path(index) else {
            return;
        };
        if !ctrl {
            self.library_selected_paths.clear();
        }
        if shift
            && let Some(anchor) = &self.library_anchor
            && let Some(start) = (0..self.library_view_cache.rows.len())
                .find(|&i| self.library_path(i).as_ref() == Some(anchor))
        {
            for i in start.min(index)..=start.max(index) {
                if let Some(p) = self.library_path(i) {
                    self.library_selected_paths.insert(p);
                }
            }
        } else {
            self.library_anchor = Some(path.clone());
            if !ctrl || !self.library_selected_paths.remove(&path) {
                self.library_selected_paths.insert(path.clone());
            }
        }
        self.library_selected_row = self.library_selected_paths.contains(&path).then_some(index);
        self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
    }

    fn menu_paths(&self, path: &Path) -> Vec<PathBuf> {
        if !self.library_selected_paths.contains(path) {
            return vec![path.to_owned()];
        }
        self.visible_analysis_paths()
    }

    fn visible_analysis_paths(&self) -> Vec<PathBuf> {
        (0..self.library_view_cache.rows.len())
            .filter_map(|i| self.library_path(i))
            .filter(|p| {
                self.library_selected_paths.is_empty() || self.library_selected_paths.contains(p)
            })
            .collect()
    }

    fn library_action(&mut self, action: LibraryAction) {
        if self.library_writes_paused() {
            return;
        }
        use LibraryAction::*;
        use track_meta::LibrarySidebarSelection as Source;
        self.close_library_menu();
        let changed = match action {
            CreateCrate(name) => {
                if !self.library.create_custom_crate(&name) {
                    self.status = TextKey::StatusCrateNameTaken.into();
                    return;
                }
                let tracks = std::mem::take(&mut self.library_new_tracks);
                if !tracks.is_empty() {
                    self.library.add_tracks_to_crate(&name, tracks);
                }
                self.library_selection = Source::CustomCrate(name);
                true
            }
            RenameCrate(id, name) => {
                if !self.library.rename_custom_crate(&id, &name) {
                    self.status = TextKey::StatusCrateNameTaken.into();
                    return;
                }
                if self.library_selection == Source::CustomCrate(id) {
                    self.library_selection = Source::CustomCrate(name);
                }
                true
            }
            DeleteCrate(id) => {
                let removed = self.library.delete_custom_crate(&id);
                if self.library_selection == Source::CustomCrate(id) {
                    self.library_selection = Source::AllTracks;
                }
                removed
            }
            RescanFolder(folder) => {
                self.queue_crate_folder(self.active_crate_deck(), folder);
                return;
            }
            RemoveFolder(folder) => {
                if !self.library.remove_folder(&folder) {
                    return;
                }
                // Keep the deck mirrors from restoring a removed source during the next scan.
                let still_covered = |p: &Path| {
                    self.library
                        .folders
                        .iter()
                        .any(|root| self.library.folder_includes(root, p))
                };
                for list in [&mut self.crate_a, &mut self.crate_b] {
                    list.folders.retain(|p| self.library.folders.contains(p));
                    list.directories.retain(|p| !p.starts_with(&folder));
                    list.expanded.retain(|p| !p.starts_with(&folder));
                    list.entries
                        .retain(|e| !e.path.starts_with(&folder) || still_covered(&e.path));
                }
                for deck in 0..2 {
                    self.crate_scan_queue[deck].retain(|scan| !scan.path.starts_with(&folder));
                    if self.scanning_root[deck]
                        .as_ref()
                        .is_some_and(|scan| scan.path.starts_with(&folder))
                    {
                        self.crate_scan[deck] = None;
                        self.scanning_root[deck] = None;
                        self.crate_scanning[deck] = false;
                        self.begin_next_crate_scan(deck);
                    }
                }
                self.library_selection = Source::AllTracks;
                true
            }
            AddTracksToCrate(id, paths) => self.library.add_tracks_to_crate(&id, paths),
            RemoveTracksFromCrate(id, paths) => self.library.remove_tracks_from_crate(&id, paths),
            AddToPrepare(paths) => {
                let mut keys: HashSet<_> = self
                    .library
                    .prepare
                    .iter()
                    .map(|p| path_cache_key(p))
                    .collect();
                let before = self.library.prepare.len();
                self.library
                    .prepare
                    .extend(paths.into_iter().filter(|p| keys.insert(path_cache_key(p))));
                self.library.prepare.len() != before
            }
            AnalyzeSelection(scope) => {
                let paths = match scope {
                    AnalysisScope::Source(Source::CustomCrate(id)) => self
                        .library
                        .custom_crates
                        .iter()
                        .find(|c| c.name == id)
                        .map(|c| c.tracks.clone())
                        .unwrap_or_default(),
                    AnalysisScope::Source(Source::Folder(folder)) => self
                        .library
                        .entries
                        .iter()
                        .filter(|e| self.library.folder_includes(&folder, &e.path))
                        .map(|e| e.path.clone())
                        .collect(),
                    AnalysisScope::Paths(paths) => paths,
                    _ => self.visible_analysis_paths(),
                };
                self.start_library_analysis(paths);
                return;
            }
            CancelAnalysis => {
                self.cancel_bulk_analysis();
                return;
            }
        };
        if changed {
            self.clear_library_selection();
            self.library.invalidate_indexes();
            self.rebuild_library_cache();
            self.schedule_library_save();
        }
    }

    pub fn library_sort_by(&mut self, column: crate::track_meta::LibrarySortColumn) {
        if self.library_sort_column == column {
            self.library_sort_direction = self.library_sort_direction.toggle();
        } else {
            self.library_sort_column = column;
            self.library_sort_direction = crate::track_meta::SortDirection::Asc;
        }
        self.rebuild_library_cache();
    }

    pub fn library_select_row(&mut self, index: usize) {
        self.select_library_row(index, false, false);
    }

    pub fn library_selected_row_key(&self) -> Option<String> {
        let index = self.library_selected_row?;
        (index < self.library_view_cache.rows.len()).then(|| self.library_row_key(index))
    }

    pub fn library_row_key(&self, index: usize) -> String {
        match self.library_view_cache.rows.get(index) {
            Some(crate::track_meta::LibraryRowId::Local(i)) => format!("lib-local-{i}"),
            Some(crate::track_meta::LibraryRowId::Virtual {
                crate_id,
                playlist,
                track,
            }) => {
                let path = playlist
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(".");
                format!("lib-virt-{crate_id}-{path}-{track}")
            }
            None => format!("lib-row-{index}"),
        }
    }

    pub fn library_row_view(&self, index: usize) -> Option<crate::track_meta::LibraryRowView> {
        let row_id = self.library_view_cache.rows.get(index)?;
        let ref_deck = if self.settings.layout == LayoutMode::SingleDeck {
            self.visible_single_deck.min(1)
        } else {
            0
        };
        let reference = self.crate_reference_for(ref_deck);
        let deck_paths = std::array::from_fn(|deck| {
            if (self.settings.layout == LayoutMode::SingleDeck
                && deck != self.visible_single_deck.min(1))
                || self.deck_source_live(deck)
            {
                &None
            } else {
                &self.deck_track_paths[deck]
            }
        });
        self.library.row_view(
            row_id,
            &self.analysis_cache,
            reference,
            deck_paths,
            self.settings.key_notation,
        )
    }

    pub fn library_load_row_to_deck(&mut self, index: usize, deck: usize) {
        let Some(row) = self.library_row_view(index) else {
            return;
        };
        if row.missing {
            self.status = say::StatusTrackMissing { title: &row.title }.say();
            return;
        }
        self.load_track(deck, row.path);
    }

    /// Every track the DJ picks reaches a deck through here: library clicks and drags, `Enter`,
    /// MIDI, the queue, menus and files from the desktop. The track always waits for PLAY. A
    /// playing deck, or a LIVE one that is on, asks first.
    pub fn load_track(&mut self, deck: usize, path: PathBuf) {
        let deck = deck.min(1);
        self.close_library_menu();
        let was_live = self.deck_source_live(deck);
        let live_on = self.deck_live_is_on(deck);
        let playing = !was_live && (self.engine.is_playing_deck(deck) || self.deck_playing[deck]);
        if playing || live_on {
            let title = self.library.title_for_path(&path);
            self.ask(PendingModal::DeckDrop(PendingDeckDrop {
                deck,
                path,
                title,
                was_live,
            }));
            return;
        }
        self.execute_track_load(deck, DeckLoad::picked(path), was_live);
    }

    /// `deck.load` from the command line or an assistant. It never replaces a load in progress.
    pub(crate) fn load_track_remote(&mut self, deck: usize, path: PathBuf) {
        let was_live = self.deck_source_live(deck);
        // Refuse before touching anything: the load in progress and its AutoDJ preload go on.
        if self.engine.deck_loading(deck) {
            self.status = TextKey::StatusDeckLoading.into();
            return;
        }
        self.execute_track_load(deck, DeckLoad::background(path), was_live);
    }

    /// Smart double-click load from the library table: loads paused.
    /// In 2-Deck mode, targets an empty non-LIVE deck first, then a paused non-LIVE deck;
    /// falls back to Deck A (opening the confirmation modal) only when both decks are playing/LIVE.
    /// In 1-Deck mode, targets `visible_single_deck`.
    pub fn load_library_double_click(&mut self, path: PathBuf) {
        let target = if self.settings.layout == LayoutMode::SingleDeck {
            self.visible_single_deck.min(1)
        } else {
            let is_non_live_paused = |d: usize| {
                !self.deck_source_live(d)
                    && !(self.engine.is_playing_deck(d) || self.deck_playing[d])
            };
            let is_non_live_empty = |d: usize| {
                is_non_live_paused(d)
                    && !self.deck_loading(d)
                    && self.deck_track_paths[d].is_none()
                    && self.engine.duration_deck_seconds(d) <= 0.0
            };
            if is_non_live_empty(0) {
                0
            } else if is_non_live_empty(1) {
                1
            } else if is_non_live_paused(0) {
                0
            } else if is_non_live_paused(1) {
                1
            } else {
                0
            }
        };
        self.load_track(target, path);
    }

    fn execute_track_load(&mut self, deck: usize, load: DeckLoad, was_live: bool) {
        self.close_library_menu();
        if was_live {
            self.set_deck_source(deck, false);
        }
        if self.autodj.is_busy() {
            self.disengage_manual_override();
        } else {
            self.auto_crossfade.cancel();
            self.autodj.clear_preload_for_deck(deck);
        }
        if self.request_external_track(deck, load).is_none() {
            return;
        }
        self.schedule_library_save();
        self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
    }

    pub fn library_toggle_row_prepare(&mut self, index: usize) {
        let Some(row) = self.library_row_view(index) else {
            return;
        };
        let added = self.library.toggle_prepare(&row.path);
        self.status = if added {
            say::MessageAddedToPrepare { title: row.title }.say()
        } else {
            say::MessageRemovedFromPrepare { title: row.title }.say()
        };
        self.rebuild_library_cache();
        self.schedule_library_save();
    }

    pub fn toggle_queue_panel(&mut self) {
        self.queue_panel_open = !self.queue_panel_open;
    }

    pub fn library_select_prepare(&mut self) {
        if self.library_selection == track_meta::LibrarySidebarSelection::Prepare {
            self.queue_panel_open = !self.queue_panel_open;
        } else {
            self.queue_panel_open = true;
            self.library_select_sidebar(track_meta::LibrarySidebarSelection::Prepare);
        }
    }

    #[cfg(test)]
    pub fn queue_move(&mut self, index: usize, delta: isize) {
        if self.library_writes_paused() {
            return;
        }
        if self.library.move_prepare(index, delta) {
            self.rebuild_library_cache();
            self.schedule_library_save();
        }
    }

    pub fn queue_remove(&mut self, index: usize) {
        if self.library_writes_paused() {
            return;
        }
        if self.library.remove_prepare_at(index) {
            self.rebuild_library_cache();
            self.schedule_library_save();
        }
    }

    pub fn queue_clear(&mut self) {
        if self.library_writes_paused() {
            return;
        }
        if self.library.clear_prepare() {
            self.status = TextKey::StatusQueueCleared.into();
            self.rebuild_library_cache();
            self.schedule_library_save();
        }
    }

    pub fn queue_load_to_deck(&mut self, index: usize, deck: usize) {
        let Some(path) = self.library.prepare.get(index).cloned() else {
            return;
        };
        self.load_track(deck, path);
    }

    pub fn set_track_drag_hover(&mut self, target: Option<TrackDropTarget>) {
        self.track_drag_hover = target;
    }

    pub fn is_deck_track_drag_hovered(&self, deck: usize) -> bool {
        matches!(
            (deck.min(1), &self.track_drag_hover),
            (0, Some(TrackDropTarget::DeckA)) | (1, Some(TrackDropTarget::DeckB))
        )
    }

    pub fn queue_drop_insert_index(&self) -> Option<usize> {
        match &self.track_drag_hover {
            Some(TrackDropTarget::Queue { insert_index }) => Some(*insert_index),
            _ => None,
        }
    }

    pub fn handle_track_drop(&mut self, payload: TrackDragPayload, target: TrackDropTarget) {
        self.track_drag_hover = None;
        if self.library_writes_paused() {
            return;
        }
        match target {
            TrackDropTarget::Queue { insert_index } => {
                let changed = match payload {
                    TrackDragPayload::QueueItem { source_index, .. } => {
                        self.library.reorder_prepare(source_index, insert_index)
                    }
                    TrackDragPayload::LibraryTrack { path, title } => {
                        let ok = self.library.insert_prepare_at(&path, insert_index);
                        self.status = if ok {
                            say::MessageQueued { title: &title }.say()
                        } else {
                            say::MessageAlreadyInTheQueue { title: &title }.say()
                        };
                        ok
                    }
                };
                if changed {
                    self.rebuild_library_cache();
                    self.schedule_library_save();
                }
            }
            TrackDropTarget::DeckA | TrackDropTarget::DeckB => {
                let deck = usize::from(target == TrackDropTarget::DeckB);
                let path = payload.path().to_path_buf();
                self.load_track(deck, path);
            }
            TrackDropTarget::UserCrate(name) => {
                let path = payload.path().to_path_buf();
                self.status = match self.add_to_user_crate(&name, vec![path]) {
                    Some(0) => say::MessageAlreadyInCrate { crate_name: &name }.say(),
                    Some(_) => {
                        self.rebuild_library_cache();
                        self.schedule_library_save();
                        say::MessageAddedToCrate {
                            title: payload.title(),
                            crate_name: &name,
                        }
                        .say()
                    }
                    None => say::MessageCrateNoLongerExists { crate_name: &name }.say(),
                };
            }
        }
    }

    /// Adds tracks to a custom crate and returns how many were new to it, or `None` when the
    /// crate is gone. The caller refreshes the view and schedules the save.
    fn add_to_user_crate(&mut self, name: &str, paths: Vec<PathBuf>) -> Option<usize> {
        let index = self
            .library
            .custom_crates
            .iter()
            .position(|custom| custom.name == name)?;
        let before = self.library.custom_crates[index].tracks.len();
        self.library.add_tracks_to_crate(name, paths);
        Some(self.library.custom_crates[index].tracks.len() - before)
    }

    pub fn confirm_pending_deck_drop(&mut self) {
        let asked = self.take_confirmation(|ask| matches!(ask, PendingModal::DeckDrop(_)));
        if let Some(PendingModal::DeckDrop(pending)) = asked {
            let load = DeckLoad::picked(pending.path);
            self.execute_track_load(pending.deck, load, pending.was_live);
        }
    }

    pub fn cancel_pending_deck_drop(&mut self) {
        self.take_confirmation(|ask| matches!(ask, PendingModal::DeckDrop(_)));
    }

    fn queue_item(&self, index: usize) -> Option<QueuePanelItem> {
        let visual = self.cached_autodj_visual();
        let preloading_key = self
            .autodj
            .preloading_path()
            .map(track_meta::path_cache_key);
        self.library.prepare.get(index).map(|path| {
            let key = track_meta::path_cache_key(path);
            let title = self.library.title_for_path(path);
            let analysis = self.analysis_cache.get(path);
            let bpm = analysis
                .and_then(|a| a.effective_bpm())
                .filter(|bpm| track_meta::is_valid_bpm(*bpm))
                .map(|bpm| format!("{bpm:.1}"))
                .unwrap_or_default();
            let key_text = analysis
                .and_then(|a| a.key)
                .map(|k| k.notation(self.settings.key_notation))
                .unwrap_or_default();
            QueuePanelItem {
                path: path.clone(),
                title,
                bpm,
                key: key_text,
                preloading: preloading_key.as_deref() == Some(key.as_str()),
                badge: (index == 0).then_some(visual.queue_badge),
            }
        })
    }

    pub fn queue_rows_version(&self) -> u64 {
        let badge_tag: u64 = match self.cached_autodj_visual().queue_badge {
            autodj::QueuePreloadBadge::Next => 0,
            autodj::QueuePreloadBadge::Loading => 1,
            autodj::QueuePreloadBadge::Ready(0) => 2,
            autodj::QueuePreloadBadge::Ready(_) => 3,
        };
        self.library_view_cache
            .version
            .wrapping_mul(4)
            .wrapping_add(badge_tag)
    }

    pub fn cached_autodj_visual(&self) -> autodj::AutoDjVisualState {
        self.autodj
            .cached_visual_state()
            .cloned()
            .unwrap_or_else(|| self.autodj.visual_state(self))
    }

    pub fn autodj_visual_state(&self) -> autodj::AutoDjVisualState {
        self.cached_autodj_visual()
    }

    /// Advances the AutoDJ state machine by `audio_elapsed` seconds and applies post-cleanup
    /// 1-deck visibility flips and audio crossfader mode synchronization.
    pub fn step_autodj(&mut self, audio_elapsed: f32, ended: [bool; 2]) -> bool {
        let mut dj = std::mem::take(&mut self.autodj);
        let mut changed = dj.tick_with_ended(self, audio_elapsed, ended);
        let completed_target = dj.take_completed_target_deck();
        let _ = dj.refresh_visual_state(self);
        self.autodj = dj;
        if let Some(target_deck) = completed_target
            && self.settings.layout == LayoutMode::SingleDeck
            && self.visible_single_deck != target_deck
        {
            self.visible_single_deck = target_deck.min(1);
            self.crate_deck = self.visible_single_deck;
            self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
            changed = true;
        }
        self.sync_single_deck_audio();
        changed
    }

    pub(crate) fn resolve_clear_played(&mut self, confirmed: bool) {
        let asked = self.take_confirmation(|ask| *ask == PendingModal::ClearPlayed);
        if asked.is_some() && confirmed {
            self.clear_played();
        }
    }

    pub(crate) fn resolve_library_reset(&mut self, confirmed: bool) {
        let asked = self.take_confirmation(|ask| *ask == PendingModal::ResetLibrary);
        if asked.is_some() && confirmed {
            self.reset_library();
        }
    }

    pub(crate) fn resolve_remove_folder(&mut self, confirmed: bool) {
        let asked = self.take_confirmation(|ask| matches!(ask, PendingModal::RemoveFolder(_)));
        if let Some(PendingModal::RemoveFolder(folder)) = asked
            && confirmed
        {
            self.library_action(LibraryAction::RemoveFolder(folder));
        }
    }

    pub fn reset_library(&mut self) {
        let started = self.start_library_mutation(
            TextKey::JobResetting,
            LibraryDb::reset_library,
            |state, result| match result {
                Ok(()) => state.finish_library_reset(),
                Err(error) => {
                    state.status =
                        state.log_library_fault(TextKey::MessageLibraryResetFailed, &error);
                }
            },
        );
        if let Err(error) = started {
            self.status = self.log_library_fault(TextKey::MessageLibraryResetCancelled, &error);
        }
    }

    fn discard_stale_library_work(&mut self) {
        self.cancel_bulk_analysis();
        self.analysis_worker = AnalysisWorker::new();
        self.analysis_seen.clear();
        self.analysis_backlog.clear();
        self.manual_analysis_edits.clear();
        self.art_worker = None;
        self.art_pending.clear();
        self.art_negative.clear();
        self.file_check = None;
        self.file_check_again = false;
        for deck in 0..2 {
            self.crate_scan[deck] = None;
            self.crate_scan_queue[deck].clear();
            self.crate_scanning[deck] = false;
            self.scanning_root[deck] = None;
        }
        self.relink_job = None;
    }

    fn finish_library_reset(&mut self) {
        self.care.forget_results();
        self.library.clear_played();
        self.library.missing_files.clear();
        self.library.expanded_nodes.clear();
        self.library_selection = track_meta::LibrarySidebarSelection::AllTracks;
        self.clear_library_selection();
        self.library_search_edit = rune::TextEdit::new("");
        self.library_key_match_only = false;
        self.library_bpm_window_active = false;
        self.close_library_menu();
        self.close_editor();
        self.smart_crate_counts.clear();
        self.rebuild_library_cache();
        self.status = TextKey::StatusLibraryReset.into();
    }

    fn library_window_width(&self) -> f32 {
        let width = self.window_size()[0];
        if self.settings.layout == LayoutMode::SingleDeck {
            width - ui::single_master_width(width) - 6.
        } else {
            width
        }
    }
    fn effective_queue_width(&self) -> f32 {
        preset::clamp_queue_width(
            self.queue_width,
            self.library_window_width(),
            self.effective_sidebar_width(),
        )
    }
    fn commit_queue_width(&mut self) {
        let width = self.effective_queue_width().round() as u16;
        self.queue_width = width as f32;
        if self.settings.queue_panel_width != width {
            self.settings.queue_panel_width = width;
            if let Err(error) = preset::save_settings(&self.settings) {
                self.status = say::MessageCouldNotSaveQueueWidth {
                    error: reason(&error),
                }
                .say();
            }
        }
    }
    pub fn effective_sidebar_width(&self) -> f32 {
        let window_w = self.library_window_width();
        preset::clamp_sidebar_width(self.sidebar_width, window_w, self.queue_panel_open)
    }

    pub fn set_sidebar_width_live(&mut self, width: f32) {
        let window_w = self.library_window_width();
        let reserved = if self.queue_panel_open {
            self.effective_queue_width() - 250.0
        } else {
            0.0
        };
        self.sidebar_width =
            preset::clamp_sidebar_width(width, window_w - reserved, self.queue_panel_open);
    }

    pub fn commit_sidebar_width(&mut self) {
        let clamped = self.effective_sidebar_width().round() as u16;
        self.sidebar_width = f32::from(clamped);
        if self.settings.library_sidebar_width != clamped {
            self.settings.library_sidebar_width = clamped;
            if let Err(error) = preset::save_settings(&self.settings) {
                self.status = say::MessageCouldNotSaveSidebarWidth {
                    error: reason(&error),
                }
                .say();
            }
        }
    }

    pub fn reset_sidebar_width(&mut self) {
        let default = preset::SIDEBAR_WIDTH_DEFAULT;
        self.sidebar_width = f32::from(default);
        if self.settings.library_sidebar_width != default {
            self.settings.library_sidebar_width = default;
            if let Err(error) = preset::save_settings(&self.settings) {
                self.status = say::MessageCouldNotSaveSidebarWidth {
                    error: reason(&error),
                }
                .say();
            }
        }
        self.status = TextKey::StatusSidebarWidthReset.into();
    }

    pub fn library_relink_row(&mut self, index: usize, tx: &mut Tx) {
        if let Some(row) = self.library_row_view(index) {
            self.status = say::StatusChooseTrackFolder { title: &row.title }.say();
        }
        ui::actions::relink_crate(self.settings.locale, tx);
    }

    /// High-resolution 128-frame peak envelope for zoomed waveforms, zero-copy shared slice.
    pub fn deck_zoom_peaks(&self, deck: usize) -> Option<Arc<[f32]>> {
        self.engine.track_deck_zoom_peaks(deck)
    }

    /// Fixed-grid 3-band peak/RMS waveform cache for `deck`, built off the audio thread.
    pub(crate) fn deck_waveform_cache(
        &self,
        deck: usize,
    ) -> Option<Arc<slktr_core::waveform::WaveformCache>> {
        self.deck_waveform_cache[deck.min(1)].clone()
    }

    /// Schedules an off-UI-thread fixed-grid 3-band peak/RMS cache rebuild for `deck`.
    /// Never builds waveform columns synchronously on the UI thread; until the worker finishes,
    /// zoomed waveforms fall back to the already-decoded zero-copy `zoom_peaks` slice.
    fn rebuild_deck_waveform_cache(&mut self, deck: usize) {
        let deck = deck.min(1);
        self.deck_waveform_gen[deck] = self.deck_waveform_gen[deck].wrapping_add(1).max(1);
        let generation = self.deck_waveform_gen[deck];
        self.deck_waveform_cache[deck] = None;
        if let Some((samples, sample_rate)) = self.engine.track_deck_pcm(deck) {
            let tx = self.waveform_cache_tx.clone();
            let _ = std::thread::Builder::new()
                .name(format!("slktr-wave-{deck}"))
                .spawn(move || {
                    let started = Instant::now();
                    let cache = Arc::new(slktr_core::waveform::WaveformCache::from_stereo_pcm(
                        &samples,
                        sample_rate,
                    ));
                    let lr_cache_ms = started.elapsed().as_secs_f64() * 1000.0;
                    if lr_cache_ms > 16.0 {
                        eprintln!(
                            "slktr perf: deck {} waveform lr_cache_ms={lr_cache_ms:.1} (off-thread, gen={generation})",
                            if deck == 0 { "A" } else { "B" }
                        );
                    }
                    let _ = tx.send((deck, generation, cache));
                });
        }
    }

    /// Adopts completed background 3-band waveform caches whose generation still matches the deck.
    pub(crate) fn poll_deck_waveform_caches(&mut self) -> bool {
        let mut changed = false;
        while let Ok((deck, generation, cache)) = self.waveform_cache_rx.try_recv() {
            if deck < 2 && generation == self.deck_waveform_gen[deck] {
                self.deck_waveform_cache[deck] = Some(cache);
                self.live_zoom_wave_rev[deck].bump();
                changed = true;
            }
        }
        changed
    }

    /// Sets the deck waveform color mode, saves the ones the menu offers, and repaints both decks.
    pub fn set_waveform_mode(&mut self, mode: slktr_ui::waveform::WaveformMode) {
        use slktr_ui::waveform::WaveformMode as Mode;
        self.waveform_mode = mode;
        let view = match mode {
            Mode::Mono => Some(preset::WaveformView::Mono),
            Mode::Freq3Band => Some(preset::WaveformView::ThreeBand),
            Mode::StemComposite | Mode::StemSplit => None,
        };
        if let Some(view) = view {
            self.settings.waveform_view = view;
            let _ = preset::save_settings(&self.settings);
        }
        self.live_zoom_wave_rev[0].bump();
        self.live_zoom_wave_rev[1].bump();
    }

    /// Sets the deck waveform drawing style, saves it, and repaints both decks.
    pub fn set_waveform_style(&mut self, style: slktr_ui::waveform::WaveformStyle) {
        use slktr_ui::waveform::WaveformStyle as Style;
        self.waveform_style = style;
        self.settings.waveform_shape = match style {
            Style::Bars => preset::WaveformShape::Bars,
            Style::Continuous => preset::WaveformShape::Continuous,
        };
        let _ = preset::save_settings(&self.settings);
        self.live_zoom_wave_rev[0].bump();
        self.live_zoom_wave_rev[1].bump();
    }

    /// Sets the active skin-independent waveform color preset, persists settings, and repaints.
    pub fn set_waveform_color_preset(&mut self, preset: preset::WaveformColorPresetId) {
        self.settings.waveform_color_preset = preset;
        let _ = preset::save_settings(&self.settings);
        self.live_zoom_wave_rev[0].bump();
        self.live_zoom_wave_rev[1].bump();
    }

    pub fn active_waveform_color_preset(&self) -> slktr_ui::waveform::WaveformColorPreset {
        use preset::WaveformColorPresetId as Id;
        use slktr_ui::waveform::WaveformColorPreset as Preset;
        match self.settings.waveform_color_preset {
            Id::RgbClassic => Preset::RgbClassic,
            Id::Rekordbox3Band => Preset::Rekordbox3Band,
            Id::DubSoundSystem => Preset::DubSoundSystem,
            Id::CoolSpectrum => Preset::CoolSpectrum,
            Id::InfraredPop => Preset::InfraredPop,
        }
    }

    pub fn active_waveform_layer_colors(&self) -> [rune::Color; 4] {
        let key = self.settings.waveform_color_preset.key();
        if let Some(custom) = self.settings.waveform_custom_colors.get(key) {
            return custom.map(|[r, g, b]| rune::Color {
                r: srgb_channel_to_linear(r),
                g: srgb_channel_to_linear(g),
                b: srgb_channel_to_linear(b),
                a: 1.0,
            });
        }
        self.active_waveform_color_preset().colors()
    }

    pub fn waveform_ghost_alpha(&self) -> f32 {
        slktr_ui::waveform::clamp_ghost_alpha(
            f32::from(self.settings.waveform_ghost_opacity_pct) / 100.0,
        )
    }

    pub fn deck_wave_zoom(&self, deck: usize) -> f32 {
        self.deck_wave_zoom[deck.min(1)]
    }

    pub fn deck_wave_zoom_fraction(&self, deck: usize) -> f32 {
        let zoom = self.deck_wave_zoom[deck.min(1)].clamp(MIN_WAVE_ZOOM_SECS, MAX_WAVE_ZOOM_SECS);
        ((zoom / MIN_WAVE_ZOOM_SECS).ln() / (MAX_WAVE_ZOOM_SECS / MIN_WAVE_ZOOM_SECS).ln())
            .clamp(0.0, 1.0)
    }

    pub fn set_deck_wave_zoom(&mut self, deck: usize, seconds: f32) {
        let deck = deck.min(1);
        let clamped = if seconds.is_finite() {
            seconds.clamp(MIN_WAVE_ZOOM_SECS, MAX_WAVE_ZOOM_SECS)
        } else {
            DEFAULT_WAVE_ZOOM_SECS
        };
        if (self.deck_wave_zoom[deck] - clamped).abs() > 1.0e-4 {
            self.deck_wave_zoom[deck] = clamped;
            self.live_zoom_wave_rev[deck].bump();
        }
    }

    pub fn set_deck_wave_zoom_fraction(&mut self, deck: usize, fraction: f32) {
        let f = fraction.clamp(0.0, 1.0);
        let seconds = MIN_WAVE_ZOOM_SECS * (MAX_WAVE_ZOOM_SECS / MIN_WAVE_ZOOM_SECS).powf(f);
        self.set_deck_wave_zoom(deck, seconds);
    }

    pub fn reset_deck_wave_zoom(&mut self, deck: usize) {
        self.set_deck_wave_zoom(deck, DEFAULT_WAVE_ZOOM_SECS);
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.close_dropdown();
        self.settings.theme = theme;
        self.settings.skin_id = None;
        self.reload_active_palette();
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => say::MessageSkin {
                skin: theme.label(),
            }
            .say(),
            Err(error) => say::StatusSettingsSaveFailed {
                error: reason(&error),
            }
            .say(),
        };
    }

    pub(crate) fn set_tooltip_mode(&mut self, mode: TooltipMode) {
        self.settings.tooltip_mode = mode;
        if mode == TooltipMode::Off {
            self.tooltip.dismiss();
        }
        if let Err(error) = preset::save_settings(&self.settings) {
            self.status = say::StatusSettingsSaveFailed { error }.say();
        }
    }

    pub(crate) fn set_locale(&mut self, locale: Locale) {
        self.settings.locale = locale;
        self.tooltip.dismiss();
        if let Err(error) = preset::save_settings(&self.settings) {
            self.status = say::StatusSettingsSaveFailed { error }.say();
        }
    }

    pub fn cycle_theme(&mut self) {
        let index = self.settings.theme.index();
        self.set_theme(Theme::ALL[(index + 1) % Theme::ALL.len()]);
    }

    pub fn cycle_input_routing(&mut self) {
        let routing = (self.params.get_choice(ParamId::INPUT_ROUTING) + 1) % 3;
        self.set_param(ParamId::INPUT_ROUTING, routing as f32);
        self.status = say::MessageLiveInputRouting {
            routing: ParamId::INPUT_ROUTING.spec().variants[routing],
        }
        .say();
    }

    pub fn set_filter_mode(&mut self, mode: usize) {
        self.params.set(ParamId::FILTER_MODE, mode.min(2) as f32);
    }

    pub fn toggle_filter_mode(&mut self) {
        let mode = self.params.get_choice(ParamId::FILTER_MODE);
        self.set_filter_mode((mode + 1) % 3);
    }

    pub fn toggle_filter_routing(&mut self) {
        if self.arm_learn(ParamId::DUB_FILTER_ROUTING) {
            return;
        }
        let master = self.params.get_choice(ParamId::DUB_FILTER_ROUTING) == 1;
        self.params
            .set(ParamId::DUB_FILTER_ROUTING, if master { 0.0 } else { 1.0 });
        self.status = if master {
            TextKey::MessageDubFilterMusicOnlyFxReturns.into()
        } else {
            TextKey::MessageDubFilterMasterFxReturnsAre.into()
        };
    }

    pub fn cycle_filter_lfo_wave(&mut self) {
        if self.arm_learn(ParamId::FILTER_LFO_WAVE) {
            return;
        }
        let variants = ParamId::FILTER_LFO_WAVE.spec().variants;
        let wave = (self.params.get_choice(ParamId::FILTER_LFO_WAVE) + 1) % variants.len();
        self.sound_preset_active = None;
        self.params.set(ParamId::FILTER_LFO_WAVE, wave as f32);
        self.status = say::MessageFilterLfo {
            wave: variants[wave],
        }
        .say();
    }

    pub fn toggle_echo_sync(&mut self) {
        if self.arm_learn(ParamId::ECHO_SYNC) {
            return;
        }
        let was_sync = self.params.get_bool(ParamId::ECHO_SYNC);
        if was_sync {
            let milliseconds = division_seconds(
                self.params.get(ParamId::TEMPO_BPM),
                self.params.get_choice(ParamId::ECHO_DIVISION),
            ) * 1_000.0;
            self.params
                .set(ParamId::ECHO_TIME_MS, milliseconds.clamp(20.0, 2_000.0));
        }
        self.params.set_bool(ParamId::ECHO_SYNC, !was_sync);
        self.status = if was_sync {
            TextKey::MessageEchoTimeInMilliseconds.into()
        } else {
            TextKey::MessageEchoLockedToTempo.into()
        };
    }

    /// `CLK` selects the master-clock BPM source for Tape Echo. `ParamStore` keeps the invariant
    /// that enabling `CLK` also enables `ECHO_SYNC`, and disabling tempo sync clears `CLK`.
    pub fn toggle_echo_clock_sync(&mut self) {
        if self.arm_learn(ParamId::ECHO_CLOCK_SYNC) {
            return;
        }
        self.sound_preset_active = None;
        let enable = !self.params.get_bool(ParamId::ECHO_CLOCK_SYNC);
        self.params.set_bool(ParamId::ECHO_CLOCK_SYNC, enable);
        self.status = if enable {
            TextKey::MessageEchoClockLockOnTapeEcho.into()
        } else {
            TextKey::MessageEchoClockLockOffTempoSync.into()
        };
    }

    pub fn cycle_echo_division(&mut self) {
        if self.arm_learn(ParamId::ECHO_DIVISION) {
            return;
        }
        let division = (self.params.get_choice(ParamId::ECHO_DIVISION) + 1) % 3;
        self.params.set(ParamId::ECHO_DIVISION, division as f32);
        self.status = say::MessageEchoDivision {
            division: ParamId::ECHO_DIVISION.spec().variants[division],
        }
        .say();
    }

    pub fn toggle_reverb_type(&mut self) {
        if self.arm_learn(ParamId::REVERB_TYPE) {
            return;
        }
        let spring = self.params.get_choice(ParamId::REVERB_TYPE) == 0;
        self.params
            .set(ParamId::REVERB_TYPE, if spring { 1.0 } else { 0.0 });
        self.status = if spring {
            TextKey::MessageReverbRoomFreeverb.into()
        } else {
            TextKey::MessageReverbSpringTank.into()
        };
    }

    pub fn tap_tempo(&mut self) {
        let Some(bpm) = self.tap_tempo.tap() else {
            self.status = TextKey::StatusTempoAgain.into();
            return;
        };
        self.params.set(ParamId::TEMPO_BPM, bpm);
        let milliseconds = if self.params.get_bool(ParamId::ECHO_SYNC) {
            division_seconds(bpm, self.params.get_choice(ParamId::ECHO_DIVISION)) * 1_000.0
        } else {
            60_000.0 / bpm
        };
        self.params
            .set(ParamId::ECHO_TIME_MS, milliseconds.clamp(20.0, 2_000.0));
        self.status = say::MessageTempoBpm {
            bpm: format!("{:.1}", bpm),
        }
        .say();
    }

    pub fn toggle_siren_latch(&mut self) {
        if self.arm_learn(ParamId::SIREN_LATCH) {
            return;
        }
        let next = !self.params.get_bool(ParamId::SIREN_LATCH);
        self.params.set_bool(ParamId::SIREN_LATCH, next);
        if !next {
            self.params.set_bool(ParamId::SIREN_TRIGGER, false);
        }
        self.status = if next {
            TextKey::MessageSirenLatchEnabledFireTogglesThe.into()
        } else {
            TextKey::MessageSirenLatchDisabledHoldFireTo.into()
        };
    }

    pub fn cycle_siren_waveform(&mut self) {
        if self.arm_learn(ParamId::SIREN_WAVEFORM) {
            return;
        }
        let variants = ParamId::SIREN_WAVEFORM.spec().variants;
        let waveform = (self.params.get_choice(ParamId::SIREN_WAVEFORM) + 1) % variants.len();
        self.params.set(ParamId::SIREN_WAVEFORM, waveform as f32);
        self.status = say::MessageSirenWaveform {
            waveform: variants[waveform],
        }
        .say();
    }

    pub fn cycle_siren_lfo_shape(&mut self) {
        if self.arm_learn(ParamId::SIREN_LFO_SHAPE) {
            return;
        }
        let variants = ParamId::SIREN_LFO_SHAPE.spec().variants;
        let shape = (self.params.get_choice(ParamId::SIREN_LFO_SHAPE) + 1) % variants.len();
        self.params.set(ParamId::SIREN_LFO_SHAPE, shape as f32);
        self.status = say::MessageSirenLfo {
            shape: variants[shape],
        }
        .say();
    }

    pub fn toggle_sampler_through_kills(&mut self) {
        self.toggle_param(ParamId::SAMPLER_THROUGH_KILLS);
        self.status = if self.params.get_bool(ParamId::SAMPLER_THROUGH_KILLS) {
            TextKey::MessageSamplerRoutedThroughTheIsolatorBands.into()
        } else {
            TextKey::MessageSamplerDirectItBypassesTheIsolator.into()
        };
    }

    pub fn reset_clip(&mut self) {
        self.clip_hold = false;
        self.clip_hold_lr = [false; 2];
        self.clip_until = 0.0;
        self.clip_until_lr = [0.0; 2];
        self.engine.clear_clip();
    }

    pub fn reset_clip_channel(&mut self, channel: usize) {
        let ch = channel.min(1);
        self.clip_hold_lr[ch] = false;
        self.clip_until_lr[ch] = 0.0;
        self.clip_hold = self.clip_hold_lr[0] || self.clip_hold_lr[1];
        if !self.clip_hold {
            self.clip_until = 0.0;
        }
        self.engine.clear_clip_channel(ch);
    }

    fn cue_position(&self, deck: usize, position: f64) -> f64 {
        if self.deck_quantize[deck] {
            self.deck_analysis(deck)
                .and_then(|a| a.beat_grid.as_ref())
                .and_then(|g| g.nearest_beat_seconds(position))
                .filter(|t| (0.0..self.deck_durations[deck]).contains(t))
                .unwrap_or(position)
        } else {
            position
        }
    }

    /// True when Instant Double can mirror `source_deck` onto the opposite deck: 2-Deck FILE
    /// mode, both decks idle and stopped from loading, a loaded source, a non-playing target,
    /// and no active AutoDJ transition.
    pub fn deck_can_instant_double(&self, source_deck: usize) -> bool {
        if source_deck >= 2
            || self.settings.layout != LayoutMode::DualDeck
            || self.deck_source_live(0)
            || self.deck_source_live(1)
            || self.autodj.is_busy()
            || self.deck_loading(0)
            || self.deck_loading(1)
            || self.deck_durations[source_deck] <= 0.0
        {
            return false;
        }
        let target = 1 - source_deck;
        !self.engine.is_playing_deck(target) && !self.deck_playing[target]
    }

    /// Mirrors `source_deck`'s loaded FILE track, playback position and transport state onto the
    /// opposite deck without interrupting a playing target deck or an AutoDJ transition.
    pub fn instant_double(&mut self, source_deck: usize) -> bool {
        if source_deck >= 2 {
            return false;
        }
        let target = 1 - source_deck;
        let source_label = deck_text(source_deck);
        let target_label = deck_text(target);
        if self.settings.layout != LayoutMode::DualDeck {
            self.status = TextKey::StatusDoubleNeedsDecks.into();
            return false;
        }
        if self.deck_source_live(0) || self.deck_source_live(1) {
            self.status = TextKey::StatusDoubleFileOnly.into();
            return false;
        }
        if self.autodj.is_busy() {
            self.status = TextKey::StatusDoubleWaitAutoDj.into();
            return false;
        }
        if self.deck_loading(0) || self.deck_loading(1) {
            self.status = TextKey::StatusDoubleWaitLoading.into();
            return false;
        }
        if self.deck_durations[source_deck] <= 0.0 {
            self.status = say::StatusDoubleNeedsTrack { deck: source_label }.say();
            return false;
        }
        if self.engine.is_playing_deck(target) || self.deck_playing[target] {
            self.status = say::StatusDoubleNeedsPause { deck: target_label }.say();
            return false;
        }
        let summary = match self.engine.instant_double(source_deck) {
            Ok(summary) => summary,
            Err(error) => {
                self.status = say::MessageInstantDoubleFailed {
                    error: reason(&error),
                }
                .say();
                return false;
            }
        };
        self.instant_double_flash[source_deck] = 0.45;
        // A standby preload aimed at the target would otherwise overwrite the mirrored track.
        self.autodj.clear_preload_for_deck(target);
        self.autodj.invalidate_caches();
        self.deck_loaded_request[target] = 0;
        let path = self.deck_track_paths[source_deck].clone();
        self.deck_track_paths[target] = path.clone();
        let name = if self.deck_names[source_deck].is_empty()
            || self.deck_names[source_deck] == "No track loaded"
        {
            summary.name
        } else {
            self.deck_names[source_deck].clone()
        };
        self.deck_names[target] = name;
        let artist = self.deck_artists[source_deck].clone();
        self.deck_artists[target] = artist;
        self.deck_durations[target] = summary.duration;
        self.deck_generations[target] = self.engine.deck_load_generation(target);
        self.params.set_bool(ParamId::DECK_LOOP_ABS[target], false);
        self.params.set(ParamId::DECK_LOOP_STARTS[target], 0.0);
        self.params.set(ParamId::DECK_LOOP_ENDS[target], 0.0);
        let cue = self.params.get(ParamId::DECK_CUE_POINTS[source_deck]);
        self.params.set(ParamId::DECK_CUE_POINTS[target], cue);
        self.deck_positions[target] = self.deck_positions[source_deck];
        self.deck_visual_playhead[target].reset(self.deck_positions[target]);
        self.deck_waveform_gen[target] = self.deck_waveform_gen[target].wrapping_add(1).max(1);
        self.deck_waveform_cache[target] = self.deck_waveform_cache[source_deck].clone();
        self.live_playhead_seconds[target]
            .store(self.deck_positions[target].to_bits(), Ordering::Relaxed);
        self.last_zoom_position[target] = self.deck_positions[target];
        let snapshot = self.engine.deck_transport_snapshot(target);
        self.deck_playing[target] = snapshot.is_playing || self.deck_playing[source_deck];
        self.deck_backspinning[target] = self.engine.is_backspinning(target);
        self.deck_time_warning[target] = false;
        self.crate_for_mut(target).loaded = None;
        self.crate_for_mut(target).loaded_virtual = None;
        if let Some(path) = path.as_deref() {
            self.publish_deck_analysis(target, path);
        }
        self.live_zoom_wave_rev[target].bump();
        self.status = say::MessageInstantDoubleDeckDeck {
            source: &source_label,
            target: &target_label,
        }
        .say();
        true
    }

    /// True when Beat Jump can step `deck`: FILE mode with a loaded track and a known BPM.
    pub fn deck_can_beat_jump(&self, deck: usize) -> bool {
        if deck >= 2 || self.deck_source_live(deck) || self.deck_durations[deck] <= 0.0 {
            return false;
        }
        let analysis_bpm = self
            .deck_analysis(deck)
            .and_then(TrackAnalysis::effective_bpm);
        if analysis_bpm.is_some_and(|bpm| bpm.is_finite() && bpm > 0.0) {
            return true;
        }
        let clock_bpm = f64::from(self.clock_frame().deck_bpm[deck.min(1)]);
        clock_bpm.is_finite() && clock_bpm > 0.0
    }

    pub fn beat_jump(&mut self, deck: usize, beats: i32) {
        let _ = self.beat_jump_checked(deck, beats);
    }

    /// Cycles the armed beat-jump size on `deck` through 4, 8 and 16 beats.
    pub fn cycle_beat_jump_size(&mut self, deck: usize, forward: bool) {
        if deck >= 2 {
            return;
        }
        const SIZES: [i32; 3] = [4, 8, 16];
        let index = SIZES
            .iter()
            .position(|&size| size == self.beat_jump_size[deck])
            .unwrap_or(0);
        let next = if forward {
            (index + 1) % SIZES.len()
        } else {
            (index + SIZES.len() - 1) % SIZES.len()
        };
        self.beat_jump_size[deck] = SIZES[next];
    }

    fn beat_jump_checked(&mut self, deck: usize, beats: i32) -> bool {
        if deck >= 2 || self.deck_source_live(deck) {
            return false;
        }
        let fallback_bpm = self
            .deck_analysis(deck)
            .and_then(TrackAnalysis::effective_bpm);
        let jumped = self.engine.beat_jump_deck(deck, beats, fallback_bpm);
        if jumped {
            // So a cue set before the next poll captures the jump target.
            self.deck_positions[deck] = self.engine.position_deck_seconds(deck);
        } else {
            self.status = TextKey::StatusBeatJumpNeedsGrid.into();
        }
        jumped
    }

    /// `N` starts or stops the beat loop on Deck A and `Shift` + `N` on Deck B. With one deck on
    /// screen, both use that deck.
    fn auto_loop_key(&mut self, shift: bool) {
        let deck = if self.settings.layout == LayoutMode::SingleDeck {
            self.visible_single_deck.min(1)
        } else {
            usize::from(shift)
        };
        if self.deck_source_live(deck) {
            self.status = TextKey::StatusLoopNeedsTrack.into();
        } else {
            self.beat_loop(deck, 0);
        }
    }

    pub fn beat_loop(&mut self, deck: usize, resize: i8) {
        let id = ParamId::DECK_LOOP_ABS[deck];
        // MIDI Learn comes first, so learning a control never cancels AutoDJ.
        if self.learn.active() {
            if resize == 0 {
                self.arm_learn(id);
            } else {
                self.status = TextKey::StatusLoopMidiUnavailable.into();
            }
            return;
        }
        self.disengage_manual_override();
        let active = self.params.get_bool(id);
        let whole = ParamId::DECK_LOOPS[deck];
        let looping = self.params.get_bool(whole);
        if resize == 0 && (active || looping) {
            self.sound_preset_active = None;
            self.params.set_bool(id, false);
            self.params.set_bool(whole, false);
            return;
        }
        const LOOP_BEATS: [u8; 6] = [1, 2, 4, 8, 16, 32];
        let old = self.loop_beats[deck];
        let index = LOOP_BEATS
            .iter()
            .position(|&beats| beats == old)
            .unwrap_or(2);
        let count = if resize < 0 {
            LOOP_BEATS[index.saturating_sub(1)]
        } else if resize > 0 {
            LOOP_BEATS[(index + 1).min(LOOP_BEATS.len() - 1)]
        } else {
            old
        };
        let looping_now = active || looping;
        if resize != 0 && !looping_now {
            self.loop_beats[deck] = count;
            return;
        }
        let start_id = ParamId::DECK_LOOP_STARTS[deck];
        let start = if looping_now {
            f64::from(self.param(start_id))
        } else {
            self.cue_position(deck, self.deck_playhead_seconds(deck))
        };
        let Some(end) = self
            .deck_analysis(deck)
            .and_then(|a| a.beat_offset(start, i32::from(count)))
        else {
            self.status = TextKey::StatusLoopNeedsAnalysis.into();
            return;
        };
        if end <= start
            || end > self.deck_durations[deck]
            || end > f64::from(ParamId::DECK_LOOP_ENDS[deck].spec().max)
        {
            self.status = TextKey::StatusLoopPastEnd.into();
            return;
        }
        self.loop_beats[deck] = count;
        self.sound_preset_active = None;
        self.params.set(start_id, start as f32);
        self.params.set(ParamId::DECK_LOOP_ENDS[deck], end as f32);
        self.params.set_bool(id, true);
    }

    pub fn set_cue(&mut self, deck: usize) {
        let position = self.cue_position(deck, self.deck_positions[deck]);
        self.set_param(ParamId::DECK_CUE_POINTS[deck], position as f32);
        self.status = say::MessageCueSetAt {
            deck: deck_text(deck),
            time: format_time(position),
        }
        .say();
    }

    pub fn jump_to_cue(&mut self, deck: usize) {
        self.disengage_manual_override();
        let cue = f64::from(self.param(ParamId::DECK_CUE_POINTS[deck]));
        self.engine.seek_deck_seconds(deck, cue);
        self.deck_positions[deck] = cue;
        let d = deck.min(1);
        self.deck_visual_playhead[d].reset(cue);
        self.live_playhead_seconds[d].store(cue.to_bits(), Ordering::Relaxed);
        self.last_zoom_position[d] = cue;
        self.live_zoom_wave_rev[d].bump();
        self.status = say::MessageJumpedToCue {
            deck: deck_text(deck),
            time: format_time(cue),
        }
        .say();
    }

    pub fn set_loop_a(&mut self, deck: usize) {
        let position = self.deck_positions[deck];
        self.set_param(ParamId::DECK_LOOP_STARTS[deck], position as f32);
        self.status = say::MessageLoopAAt {
            deck: deck_text(deck),
            time: format_time(position),
        }
        .say();
    }

    pub fn set_loop_b(&mut self, deck: usize) {
        let position = self.deck_positions[deck];
        self.set_param(ParamId::DECK_LOOP_ENDS[deck], position as f32);
        self.status = say::MessageLoopBAt {
            deck: deck_text(deck),
            time: format_time(position),
        }
        .say();
    }

    pub fn toggle_loop_ab(&mut self, deck: usize) {
        if self.arm_learn(ParamId::DECK_LOOP_ABS[deck]) {
            return;
        }
        self.disengage_manual_override();
        self.toggle_param(ParamId::DECK_LOOP_ABS[deck]);
        self.status = if self.params.get_bool(ParamId::DECK_LOOP_ABS[deck]) {
            say::MessageABLoopEnabled {
                deck: deck_text(deck),
            }
            .say()
        } else {
            say::MessageABLoopDisabled {
                deck: deck_text(deck),
            }
            .say()
        };
    }

    pub fn toggle_deck_loop(&mut self, deck: usize) {
        self.disengage_manual_override();
        self.toggle_param(ParamId::DECK_LOOPS[deck]);
    }

    fn step_pitch(&mut self, deck: usize, direction: i8) {
        let id = ParamId::DECK_PITCHES[deck];
        let current = self.param(id);
        let limit = if self.wide_pitch[deck] || current.abs() > 8.0 {
            12.0
        } else {
            8.0
        };
        let next = ((current * 10.0).round() + f32::from(direction)) / 10.0;
        self.set_param(id, next.clamp(-limit, limit));
    }

    fn pitch_press(&mut self, deck: usize, direction: i8, down: bool) {
        self.pitch_repeat[deck] = None;
        if !down {
            self.release_pointer_nudge(deck);
        } else if self.shift_held {
            self.hold_with_pointer(HeldControl::Nudge { deck, direction }, true);
        } else if !self.arm_learn(ParamId::DECK_PITCHES[deck]) {
            self.step_pitch(deck, direction);
            self.pitch_repeat[deck] =
                Some((direction, Instant::now() + Duration::from_millis(400)));
        }
    }

    pub fn toggle_headphone_cue(&mut self, deck: usize) {
        self.toggle_param(ParamId::DECK_MONITOR_CUES[deck]);
    }

    pub fn toggle_cue_split(&mut self) {
        self.toggle_param(ParamId::CUE_SPLIT_MONO);
        self.status = if self.params.get_bool(ParamId::CUE_SPLIT_MONO) {
            TextKey::MessageHeadphoneSplitMonoMasterLeftCue.into()
        } else {
            TextKey::MessageHeadphoneSplitOffNormalStereoMaster.into()
        };
    }

    fn manual_control(id: ParamId) -> bool {
        id == ParamId::CROSSFADER
            || id == ParamId::CROSSFADER_CURVE
            || ParamId::DECK_GAINS.contains(&id)
            || ParamId::DECK_FADERS.contains(&id)
            || ParamId::DECK_ECHO_SENDS.contains(&id)
            || ParamId::DECK_PITCHES.contains(&id)
            || ParamId::DECK_NUDGES.contains(&id)
            || ParamId::DECK_CUE_POINTS.contains(&id)
            || ParamId::BAND_GAINS.iter().any(|bands| bands.contains(&id))
            || ParamId::BAND_KILLS.iter().any(|bands| bands.contains(&id))
            || ParamId::BAND_KILL_MOMENTARIES
                .iter()
                .any(|bands| bands.contains(&id))
    }

    fn apply_completed_autodj_target(&mut self) {
        if let Some(target_deck) = self.autodj.take_completed_target_deck()
            && self.settings.layout == LayoutMode::SingleDeck
            && self.visible_single_deck != target_deck
        {
            self.visible_single_deck = target_deck.min(1);
            self.crate_deck = self.visible_single_deck;
            self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
        }
        self.sync_single_deck_audio();
    }

    pub fn disengage_manual_override(&mut self) {
        self.auto_crossfade.cancel();
        self.autodj.disengage_manual_override_with(
            &self.params,
            &self.engine,
            &mut self.deck_playing,
        );
        self.apply_completed_autodj_target();
    }

    pub fn toggle_auto_dj(&mut self) {
        if self.autodj.config.auto_enabled {
            self.disengage_manual_override();
            self.status = TextKey::MessageAutodjOff.into();
        } else {
            self.auto_crossfade.cancel();
            let mut dj = std::mem::take(&mut self.autodj);
            self.autodj_clock = self.engine.rendered_seconds();
            dj.on_auto_enabled(self);
            self.autodj = dj;
            self.apply_completed_autodj_target();
            if let Some(reason) = self.autodj.block_reason(self) {
                self.status = reason.into();
            } else {
                let warning = self.autodj.incoming_fader_warning(&self.params);
                self.status = warning.unwrap_or_else(|| TextKey::MessageAutodjOn.into());
            }
        }
    }

    pub fn handle_manual_crossfader_touch(&mut self) {
        self.auto_crossfade.cancel();
        if self.autodj.handle_manual_crossfader_touch_with(
            &self.params,
            &self.engine,
            &mut self.deck_playing,
        ) {
            self.apply_completed_autodj_target();
            self.status = TextKey::MessageAutoManualTakeover.into();
        }
    }

    pub fn handoff_press(&mut self, deck: usize) {
        self.deck_next_press(deck);
    }

    pub fn swap_standby_press(&mut self, deck: usize) {
        let deck = deck.min(1);
        let target = if self.settings.layout == LayoutMode::SingleDeck {
            1 - self.visible_single_deck.min(1)
        } else {
            let playing = [
                self.engine.is_playing_deck(0) || self.deck_playing[0],
                self.engine.is_playing_deck(1) || self.deck_playing[1],
            ];
            match (playing[0], playing[1]) {
                (true, false) => 1,
                (false, true) => 0,
                (true, true) => return,
                (false, false) => deck,
            }
        };
        let mut dj = std::mem::take(&mut self.autodj);
        self.autodj_clock = self.engine.rendered_seconds();
        dj.swap_standby_preload(self, target);
        self.autodj = dj;
    }

    pub fn deck_next_press(&mut self, deck: usize) {
        let deck = deck.min(1);
        self.auto_crossfade.cancel();
        let mut dj = std::mem::take(&mut self.autodj);
        self.autodj_clock = self.engine.rendered_seconds();
        dj.trigger_handoff(self, deck);
        self.autodj = dj;
    }

    pub fn deck_next_swap(&mut self, deck: usize) {
        let deck = deck.min(1);
        let mut dj = std::mem::take(&mut self.autodj);
        self.autodj_clock = self.engine.rendered_seconds();
        dj.swap_standby_preload(self, deck);
        self.autodj = dj;
    }
    pub fn trigger_autodj_next(&mut self) {
        self.auto_crossfade.cancel();
        let mut dj = std::mem::take(&mut self.autodj);
        self.autodj_clock = self.engine.rendered_seconds();
        dj.trigger_next_now(self);
        self.autodj = dj;
    }

    pub fn reset_crossfader(&mut self) {
        if self.arm_learn(ParamId::CROSSFADER) {
            return;
        }
        let had_takeover = self.autodj.handle_manual_crossfader_touch_with(
            &self.params,
            &self.engine,
            &mut self.deck_playing,
        );
        self.auto_crossfade.cancel();
        if self.settings.layout == LayoutMode::SingleDeck {
            self.apply_completed_autodj_target();
            return;
        }
        self.params.set(ParamId::CROSSFADER, 0.0);
        self.status = if had_takeover {
            TextKey::MessageAutoManualTakeover.into()
        } else {
            TextKey::MessageCrossfaderCentred.into()
        };
    }

    /// Starts the smooth UI-thread auto-crossfade. `target` is -1.0 for Deck A or +1.0 for
    /// Deck B; the buttons pass those exact values.
    pub fn start_auto_crossfade(&mut self, target: f32) {
        if self.arm_learn(ParamId::CROSSFADER) {
            return;
        }
        let side = if target < 0.0 { -1.0 } else { 1.0 };
        if self.autodj.config.mix_armed {
            self.auto_crossfade.cancel();
            let mut dj = std::mem::take(&mut self.autodj);
            self.autodj_clock = self.engine.rendered_seconds();
            if let Err(reason) = dj.trigger(self, usize::from(side > 0.0)) {
                self.status = reason.into();
            }
            self.autodj = dj;
            return;
        }
        self.disengage_manual_override();
        self.auto_crossfade.start(side);
        self.sound_preset_active = None;
        self.status = say::MessageAutoCrossfadeToDeck {
            deck: if side < 0.0 { "A" } else { "B" },
        }
        .say();
    }

    /// Drives the A/B crossfader buttons: lit while ramping to that side or parked there.
    pub fn crossfader_button_active(&self, side: f32) -> bool {
        if let autodj::AutoDjPhase::Transitioning { target_deck, .. } = self.autodj.phase() {
            return target_deck == usize::from(side > 0.0);
        }
        if let Some(target) = self.auto_crossfade.target() {
            return (target - side).abs() < 0.5;
        }
        (self.params.get(ParamId::CROSSFADER) - side).abs() <= 0.01
    }

    pub fn toggle_crossfader_curve(&mut self) {
        if self.arm_learn(ParamId::CROSSFADER_CURVE) {
            return;
        }
        if self.autodj.is_busy() {
            self.disengage_manual_override();
        }
        let next = (self.params.get_choice(ParamId::CROSSFADER_CURVE) + 1) % 3;
        self.params.set(ParamId::CROSSFADER_CURVE, next as f32);
        self.status = match next {
            0 => TextKey::MessageCrossfaderCurveBlendEqualPower.into(),
            1 => TextKey::MessageCrossfaderCurveCutSharpDrop.into(),
            _ => TextKey::MessageCrossfaderCurveLinear.into(),
        };
    }

    pub fn crossfader_curve_label(&self, compact: bool) -> &'static str {
        match self.params.get_choice(ParamId::CROSSFADER_CURVE) {
            1 => "CUT",
            2 => {
                if compact {
                    "LIN"
                } else {
                    "LINEAR"
                }
            }
            _ => "BLEND",
        }
    }

    pub fn mix_button_press(&mut self) {
        if self.settings.layout == LayoutMode::SingleDeck {
            let deck = self.visible_single_deck.min(1);
            self.auto_crossfade.cancel();
            let mut dj = std::mem::take(&mut self.autodj);
            self.autodj_clock = self.engine.rendered_seconds();
            let fired = dj.trigger_handoff(self, deck);
            let busy = dj.is_busy();
            self.autodj = dj;
            if !fired {
                self.status = if busy {
                    TextKey::MessageMixTransitionAlreadyInProgress.into()
                } else if self.deck_source_live(0) || self.deck_source_live(1) {
                    TextKey::MessageMixUnavailableWhileADeckIs.into()
                } else {
                    TextKey::MessageMixUnavailableLoadOrQueueA.into()
                };
            }
        } else {
            self.toggle_mix_armed();
        }
    }

    pub fn set_automix_type(&mut self, kind: autodj::AutomixType) {
        self.autodj.config.automix_type = kind;
        self.autodj.invalidate_caches();
        self.status = say::MessageAutodjType { kind: kind.label() }.say();
    }

    pub fn set_trim_silence(&mut self, enabled: bool) {
        self.autodj.config.trim_silence = enabled;
        self.autodj.invalidate_caches();
        self.status = if enabled {
            TextKey::MessageTrimSilence48DbOn.into()
        } else {
            TextKey::MessageTrimSilence48DbOff.into()
        };
    }

    pub fn set_transition_style(&mut self, style: autodj::TransitionStyle) {
        self.autodj.config.style = style;
        self.autodj.invalidate_caches();
        self.status = say::MessageMixStyle {
            style: style.label(),
        }
        .say();
    }

    pub fn set_transition_length(&mut self, length: autodj::TransitionLength) {
        self.autodj.config.length = length;
        self.autodj.invalidate_caches();
        self.status = say::MessageMixLength {
            length: length.label(),
        }
        .say();
    }

    pub fn set_bpm_match(&mut self, mode: autodj::BpmMatchWindow) {
        self.autodj.config.bpm_window = mode;
        self.autodj.invalidate_caches();
        self.status = match mode {
            autodj::BpmMatchWindow::Off => say::MessageBpmMatch {
                state: TextKey::CommonSwitchOff,
            }
            .say(),
            _ => say::MessageBpmMatch {
                state: mode.label(),
            }
            .say(),
        };
    }

    pub fn toggle_mix_armed(&mut self) {
        self.autodj.config.mix_armed = !self.autodj.config.mix_armed;
        self.status = if self.autodj.config.mix_armed {
            say::MessageMixArmed {
                style: self.autodj.config.style.label(),
            }
            .say()
        } else {
            TextKey::MessageMixDisarmed.into()
        };
    }

    pub fn cycle_mix_style(&mut self) {
        self.autodj.config.style = self.autodj.config.style.next();
        self.status = say::MessageMixStyle {
            style: self.autodj.config.style.label(),
        }
        .say();
    }

    pub fn set_dropdown_anchor(&mut self, id: DropdownId, rect: [f32; 4]) {
        self.dropdowns.set_anchor(id, rect);
    }

    pub fn dropdown_anchor(&self, id: DropdownId) -> [f32; 4] {
        self.dropdowns.anchor(id)
    }

    pub fn set_window_rect(&mut self, rect: [f32; 4]) {
        if rect[3] >= ui::INLINE_SAMPLER_HEIGHT {
            self.sampler_drawer = false;
        }
        self.dropdowns.set_window(rect);
    }

    pub fn window_size(&self) -> [f32; 2] {
        self.dropdowns.window()
    }

    /// Records the laid-out Row 1 title clip width and restarts that deck's marquee on resize.
    pub(crate) fn set_deck_title_container_width(&mut self, deck: usize, width: f32) {
        let deck = deck.min(1);
        if self.deck_title_marquees[deck].set_container_width(width) {
            self.live_deck_title_offset[deck].snap([0.0, 0.0]);
        }
    }

    pub fn sound_preset_label(&self) -> String {
        match self.sound_preset_active {
            Some(SoundPresetChoice::Factory(index)) => sound_preset_labels()
                .get(index)
                .map_or(
                    TextKey::CommonPresetCaps.text(self.settings.locale),
                    String::as_str,
                )
                .to_owned(),
            Some(SoundPresetChoice::User) => self.user_preset_name.clone().unwrap_or_else(|| {
                TextKey::StatusUserCaps
                    .text(self.settings.locale)
                    .to_owned()
            }),
            Some(SoundPresetChoice::File) => self.preset_file_name.clone().unwrap_or_default(),
            None => TextKey::CommonPresetCaps
                .text(self.settings.locale)
                .to_owned(),
        }
    }

    pub fn select_dropdown(&mut self, action: DropdownAction, tx: &mut rune::Tx) {
        self.close_dropdown();
        match action {
            DropdownAction::SelectSampleKit(index) => {
                let status = sample_kit::KITS
                    .get(index)
                    .map_or_else(Text::default, |kit| {
                        say::MessageLoading { kit: kit.0 }.say()
                    });
                self.start_kit_load(|| sample_kit::load(index), status);
            }
            DropdownAction::SelectOutput(index) => {
                let name = if index == 0 {
                    None
                } else {
                    self.output_devices
                        .get(index - 1)
                        .map(|device| device.name.clone())
                };
                self.set_output_device(name);
            }
            DropdownAction::SelectPhonesOutput(choice) => {
                let phones = match choice {
                    PhonesMenuChoice::Off => Some(PhonesOutput::Off),
                    PhonesMenuChoice::MainCh34 => Some(PhonesOutput::MainCh34),
                    PhonesMenuChoice::Device(index) => self
                        .phones_output_devices
                        .get(index)
                        .map(|device| PhonesOutput::Device(device.name.clone())),
                };
                if let Some(phones) = phones {
                    self.set_phones_output(phones);
                }
            }
            DropdownAction::SelectDeckInput { deck, index } => {
                let name = if index == 0 {
                    None
                } else {
                    self.input_devices
                        .get(index - 1)
                        .map(|device| device.name().to_owned())
                };
                self.set_deck_input_device(deck, name);
            }
            DropdownAction::SelectMicInput(index) => {
                let name = if index == 0 {
                    None
                } else {
                    self.input_devices
                        .get(index - 1)
                        .map(|device| device.name().to_owned())
                };
                self.set_mic_input_device(name);
            }
            DropdownAction::SelectSkin(index) => {
                if let Some(theme) = Theme::ALL.get(index) {
                    self.set_theme(*theme);
                }
            }
            DropdownAction::Preset(command) => match command {
                PresetCommand::New => ui::actions::new_preset(self.settings.locale, tx),
                PresetCommand::Save => self.request_preset_save(),
                PresetCommand::Load => self.load_preset_from_config(),
                PresetCommand::Import => ui::actions::import_preset(self.settings.locale, tx),
                PresetCommand::Export => ui::actions::save_preset_as(self, tx),
                PresetCommand::Reset => self.reset_preset_to_default(),
            },
            DropdownAction::SelectSoundPreset(choice) => match choice {
                SoundPresetChoice::Factory(index) => self.apply_factory_preset(index),
                SoundPresetChoice::User => self.load_preset_from_config(),
                SoundPresetChoice::File => {}
            },
            DropdownAction::SelectModulePreset { module, index } => {
                self.apply_module_preset(module, index);
            }
            DropdownAction::SelectDvsMode { deck, mode } => {
                self.select_dvs_mode(deck, mode);
            }
            DropdownAction::SelectMidiPreset(index) => {
                if let Some(name) = ui::learn::midi_preset_names().get(index).cloned()
                    && let Err(error) = self.ipc_midi_preset_load(
                        slktr_ipc::protocol::MidiPresetLoadParams { name },
                        &mut false,
                    )
                {
                    self.status = say::MessageCouldNotLoadMidiPreset {
                        error: error.message,
                    }
                    .say();
                }
            }
            DropdownAction::SelectAudioMatrixDevice { slot, index } => {
                self.edit_audio_settings(|ui| ui.select_device_option(slot, index));
            }
            DropdownAction::SelectAudioRate(rate) => {
                self.edit_audio_settings(|ui| ui.draft.sample_rate = Some(rate));
            }
            DropdownAction::SelectAudioBuffer(frames) => {
                self.edit_audio_settings(|ui| ui.draft.buffer_frames = Some(frames));
            }
            DropdownAction::SelectAudioPair { slot, pair } => {
                self.edit_audio_settings(|ui| ui.set_pair(slot, pair));
            }
            DropdownAction::SelectDvsFormat { deck, format } => {
                let mut next = self.dvs_settings(deck);
                next.format = format;
                self.apply_dvs_settings(deck, next);
            }
        }
    }

    pub fn output_device_label(&self) -> String {
        self.settings.output_device.clone().unwrap_or_else(|| {
            TextKey::StatusSystemDefaultCaps
                .text(self.settings.locale)
                .to_owned()
        })
    }

    pub fn phones_output_label(&self) -> String {
        phones_text(&self.settings.phones_output)
            .get(self.settings.locale)
            .to_owned()
    }

    pub fn refresh_output_devices(&mut self) {
        let scanning = self.engine.request_device_scan();
        self.sync_cached_audio_devices();
        if scanning {
            self.device_rescan_pending = true;
            self.status = TextKey::MessageScanningAudioDevices.into();
        } else {
            self.device_rescan_pending = false;
            self.finish_device_scan_status();
        }
    }

    fn sync_cached_audio_devices(&mut self) {
        let (output_devices, phones_output_devices, main_ch34_available) =
            self.engine.cached_output_catalog();
        self.output_devices = output_devices;
        self.phones_output_devices = phones_output_devices;
        self.main_ch34_available = main_ch34_available;
        self.input_devices = self.engine.cached_live_input_devices();
        self.output_status = self.engine.output_status();
    }

    fn finish_device_scan_status(&mut self) {
        self.status = if self.output_devices.is_empty() {
            TextKey::MessageNoAudioOutputDevicesUsingSilent.into()
        } else {
            say::MessageFoundOutAndPhonesEndpointS {
                outputs: self.output_devices.len(),
                phones: self.phones_output_devices.len(),
            }
            .say()
        };
    }

    /// Applies a finished background device enumeration. Also refreshes the open Settings
    /// popup from the same cache without starting another scan.
    fn poll_device_scan(&mut self) -> bool {
        if !self.engine.poll_device_scan() {
            return false;
        }
        self.sync_cached_audio_devices();
        if self.device_rescan_pending {
            self.device_rescan_pending = false;
            self.finish_device_scan_status();
        }
        if self.settings_open() {
            self.engine.serve_cached_device_refresh();
            let mut routing = self.audio_routing_ui.clone();
            routing.refresh_devices(self);
            self.audio_routing_ui = routing;
        }
        true
    }

    /// Follows output devices as they come and go, and returns to the chosen one when it is
    /// connected again. True when something changed.
    fn follow_output_devices(&mut self) -> bool {
        let devices_changed = self.engine.take_audio_device_changed();
        let restored = self.engine.restore_output_if_needed(devices_changed);
        if !devices_changed && restored.is_none() {
            return false;
        }
        self.output_devices = self.engine.output_devices();
        self.phones_output_devices = self.engine.phones_output_devices();
        self.main_ch34_available = self.engine.main_supports_ch34();
        self.log_output_fallback();
        if let Some(selection) = restored {
            self.output_status = selection.note;
            self.status = if self.engine.audio_hotplug_state() == HotplugState::Ready {
                // Launching without the device set the older fields to the fallback.
                self.settings.mirror_routing_to_legacy_fields();
                say::MessageOutputReconnected {
                    status: reason(&self.output_status),
                }
                .say()
            } else {
                reason(&self.output_status)
            };
        }
        true
    }

    fn log_output_fallback(&self) {
        if self.engine.audio_hotplug_state() != HotplugState::Ready {
            self.diagnostics_log
                .warn(diagnostics::LogCategory::Audio, self.engine.output_status());
        }
    }

    pub fn cycle_output_device(&mut self) {
        self.output_devices = self.engine.output_devices();
        let mut options = vec![None];
        options.extend(
            self.output_devices
                .iter()
                .map(|device| Some(device.name.clone())),
        );
        let current = self.settings.output_device.clone();
        let index = options
            .iter()
            .position(|option| option == &current)
            .unwrap_or(0);
        let next = options[(index + 1) % options.len()].clone();
        self.set_output_device(next);
    }

    pub fn set_output_device(&mut self, device: Option<String>) {
        let selection = self.engine.switch_output_device(device.clone());
        self.settings.audio_routing.master.device =
            device.map(slktr_core::audio::routing::DeviceRef::from_name);
        self.settings.mirror_routing_to_legacy_fields();
        self.output_devices = self.engine.output_devices();
        self.phones_output_devices = self.engine.phones_output_devices();
        self.main_ch34_available = self.engine.main_supports_ch34();
        self.output_status = selection.note.clone();
        self.log_output_fallback();
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => reason(&selection.note),
            Err(error) => say::MessageCouldNotSaveSettings {
                note: reason(&selection.note),
                error: reason(&error),
            }
            .say(),
        };
        self.sync_audio_routing_ui();
    }

    pub fn set_phones_output(&mut self, phones: PhonesOutput) {
        let requested = phones.clone();
        let selection = self.engine.switch_phones_output(phones);
        let fell_back = selection.phones_output != requested;
        self.settings.audio_routing.cue = match &selection.phones_output {
            PhonesOutput::Off => None,
            PhonesOutput::MainCh34 => Some(slktr_core::audio::routing::OutputAssignment {
                device: None,
                pair: slktr_core::audio::routing::ChannelPair::CH_3_4,
            }),
            PhonesOutput::Device(name) => Some(slktr_core::audio::routing::OutputAssignment {
                device: Some(slktr_core::audio::routing::DeviceRef::from_name(name)),
                pair: slktr_core::audio::routing::ChannelPair::CH_1_2,
            }),
        };
        self.settings.mirror_routing_to_legacy_fields();
        self.output_status = selection.note.clone();
        self.phones_output_devices = self.engine.phones_output_devices();
        self.main_ch34_available = self.engine.main_supports_ch34();
        let changed = if fell_back {
            reason(&selection.phones_note)
        } else {
            say::MessagePhonesOut {
                output: phones_text(&selection.phones_output),
            }
            .say()
        };
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => changed,
            Err(error) => say::MessageCouldNotSaveSettings {
                note: &changed,
                error: reason(&error),
            }
            .say(),
        };
        self.sync_audio_routing_ui();
    }

    pub fn deck_input_device_name(&self, deck: usize) -> String {
        let saved = if deck == 0 {
            self.settings.deck_a_input_device.clone()
        } else {
            self.settings.deck_b_input_device.clone()
        };
        saved.unwrap_or_else(|| {
            TextKey::StatusSystemDefaultCaps
                .text(self.settings.locale)
                .to_owned()
        })
    }

    pub fn cycle_deck_input_device(&mut self, deck: usize) {
        self.input_devices = self.engine.live_input_devices();
        let mut options = vec![None];
        options.extend(
            self.input_devices
                .iter()
                .map(|device| Some(device.name().to_owned())),
        );
        let current = if deck == 0 {
            self.settings.deck_a_input_device.clone()
        } else {
            self.settings.deck_b_input_device.clone()
        };
        let index = options
            .iter()
            .position(|option| option == &current)
            .unwrap_or(0);
        let next = options[(index + 1) % options.len()].clone();
        self.set_deck_input_device(deck, next);
    }

    pub fn set_deck_input_device(&mut self, deck: usize, name: Option<String>) {
        match self.engine.set_deck_input_device(deck, name.clone()) {
            Ok(()) => {
                if deck < 2 {
                    self.settings.audio_routing.decks[deck].device =
                        name.map(slktr_core::audio::routing::DeviceRef::from_name);
                    self.settings.mirror_routing_to_legacy_fields();
                }
                self.status = match preset::save_settings(&self.settings) {
                    Ok(()) => say::MessageInput {
                        deck: deck_text(deck),
                        device: self.deck_input_device_name(deck),
                    }
                    .say(),
                    Err(error) => say::MessageInputChangedCouldNotSaveSettings {
                        error: reason(&error),
                    }
                    .say(),
                };
                self.deck_input_status[deck] = self.engine.deck_input_state(deck);
                self.sync_audio_routing_ui();
            }
            Err(failure) => {
                self.status = Text::from(failure.to_string());
                self.deck_input_status[deck] = failure;
            }
        }
    }

    /// The decoded peak envelope for the deck waveform, shared with zero audio-thread work.
    pub fn deck_overview(&self, deck: usize) -> Option<std::sync::Arc<[f32]>> {
        self.engine.track_deck_overview(deck)
    }

    /// Toggles a LIVE deck between active (`ON`) and standby (`OFF`). Distinct from `MUTE`,
    /// which only silences an active `ON` stream.
    pub fn toggle_live_enabled(&mut self, deck: usize) {
        let deck = deck.min(1);
        let DeckInput::Live { power, muted } = self.deck_input(deck) else {
            return;
        };
        let power = !power;
        self.set_deck_input(deck, DeckInput::Live { power, muted });
        if power {
            self.status = say::MessageLiveInputOn {
                deck: deck_text(deck),
            }
            .say();
        } else {
            self.live_input_waveform[deck].fill(0.0);
            if let Ok(mut shared) = self.live_input_waveform_shared[deck].lock() {
                shared.fill(0.0);
            }
            self.live_input_wave_rev[deck].bump();
            self.status = say::MessageLiveInputOffStandby {
                deck: deck_text(deck),
            }
            .say();
        }
    }

    pub fn request_deck_source(&mut self, deck: usize, live: bool) {
        let deck = deck.min(1);
        let current_live = self.deck_source_live(deck);
        if current_live == live {
            return;
        }
        let guard_needed = if live {
            self.engine.is_playing_deck(deck) || self.deck_playing[deck]
        } else {
            self.deck_live_is_on(deck)
        };
        if guard_needed {
            self.ask(PendingModal::SourceSwitch(PendingSourceSwitch {
                deck,
                target_live: live,
            }));
        } else {
            self.set_deck_source(deck, live);
        }
    }

    pub fn confirm_pending_source_switch(&mut self) {
        let asked = self.take_confirmation(|ask| matches!(ask, PendingModal::SourceSwitch(_)));
        if let Some(PendingModal::SourceSwitch(pending)) = asked {
            self.set_deck_source(pending.deck, pending.target_live);
        }
    }

    pub fn cancel_pending_source_switch(&mut self) {
        self.take_confirmation(|ask| matches!(ask, PendingModal::SourceSwitch(_)));
    }

    pub fn set_deck_source(&mut self, deck: usize, live: bool) {
        if deck < 2 {
            self.pitch_press(deck, 0, false);
        }
        self.disengage_manual_override();
        self.close_dropdown();
        self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
        let result = self.engine.set_deck_source(deck, live);
        // Always from the start: LIVE begins audible, and FILE keeps nothing of the closed input.
        if deck < 2 {
            let input = if self.deck_source_live(deck) {
                DeckInput::LIVE
            } else {
                DeckInput::File
            };
            self.set_deck_input(deck, input);
            self.deck_playing[deck] = self.engine.is_playing_deck(deck);
        }
        match result {
            Ok(()) => {
                self.deck_input_status[deck] = self.engine.deck_input_state(deck);
                self.status = say::MessageSource {
                    deck: deck_text(deck),
                    source: if live { "LIVE" } else { "FILE" },
                }
                .say();
            }
            Err(failure) => {
                self.status = Text::from(failure.to_string());
                self.deck_input_status[deck] = failure;
            }
        }
        if deck < 2 {
            if !self.deck_source_live(deck) {
                self.live_preset_save_armed[deck] = false;
                self.live_input_waveform[deck].fill(0.0);
            }
            self.refresh_live_input_info(deck);
        }
    }

    /// Silences or unmutes a LIVE deck's runtime input without closing its capture stream.
    /// FILE decks and standby (OFF) LIVE decks are left untouched.
    pub fn toggle_live_mute(&mut self, deck: usize) {
        let deck = deck.min(1);
        self.status = match self.deck_input(deck) {
            // FILE decks reject it, so playback is never confused with live-input silence.
            DeckInput::File => TextKey::MessageLiveInputOnly.into(),
            DeckInput::Live { power: false, .. } => say::MessageLiveInputIsOff {
                deck: deck_text(deck),
            }
            .say(),
            DeckInput::Live { power, muted } => {
                let muted = !muted;
                self.set_deck_input(deck, DeckInput::Live { power, muted });
                if muted {
                    say::MessageLiveInputSilencedStreamStaysWarm {
                        deck: deck_text(deck),
                    }
                    .say()
                } else {
                    say::MessageLiveInputUnmuted {
                        deck: deck_text(deck),
                    }
                    .say()
                }
            }
        };
    }

    /// Clears live input dropouts, overruns and the latched clip flag for one deck.
    pub fn reset_live_input_stats(&mut self, deck: usize) {
        let deck = deck.min(1);
        self.engine.reset_deck_input_stats(deck);
        reset_live_input_counters(
            &mut self.deck_input_underruns[deck],
            &mut self.deck_input_overruns[deck],
            &mut self.live_input_clip[deck],
        );
        self.live_input_stats[deck].set("UR 0 · OR 0");
        self.status = say::MessageInputHealthReset {
            deck: deck_text(deck),
        }
        .say();
    }

    /// Active LIVE device label for the deck header: "IN: <device>" or "IN: NO INPUT".
    pub fn live_input_identity(&self, deck: usize) -> String {
        let deck = deck.min(1);
        self.deck_input_status[deck].device().map_or_else(
            || {
                TextKey::StatusInNoInput
                    .text(self.settings.locale)
                    .to_owned()
            },
            |name| format!("IN: {name}"),
        )
    }

    /// Refreshes the live format readout from runtime settings and the open stream format.
    fn refresh_live_input_info(&mut self, deck: usize) {
        let deck = deck.min(1);
        if live_preview_enabled() && deck == 0 {
            let text = live_input_info_text(
                self.settings.locale,
                true,
                Some((48_000, 2)),
                self.live_buf_ms[deck],
                self.live_width_pct[deck],
            );
            self.live_input_info[deck].set(text);
            return;
        }
        let live = self.deck_source_live(deck);
        let text = live_input_info_text(
            self.settings.locale,
            live,
            if live {
                self.engine.deck_input_stream_info(deck)
            } else {
                None
            },
            self.live_buf_ms[deck],
            self.live_width_pct[deck],
        );
        self.live_input_info[deck].set(text);
    }

    /// Sets a deck's runtime LIVE jitter-buffer target (clamped to 15..=80 ms).
    pub fn set_live_buf_ms(&mut self, deck: usize, ms: f32) {
        let deck = deck.min(1);
        let ms = sanitize_live_buf_ms(ms);
        self.live_buf_ms[deck] = ms;
        self.engine.set_deck_live_buffer_ms(deck, ms);
        self.refresh_live_preset_match(deck);
        self.refresh_live_input_info(deck);
    }

    /// Sets a deck's runtime LIVE high-pass cutoff (0 = OFF, else 20..=150 Hz).
    pub fn set_live_hpf_hz(&mut self, deck: usize, hz: f32) {
        let deck = deck.min(1);
        let hz = sanitize_live_hpf_hz(hz);
        self.live_hpf_hz[deck] = hz;
        self.engine.set_deck_live_hpf_hz(deck, hz);
        self.refresh_live_preset_match(deck);
        self.refresh_live_input_info(deck);
    }

    /// Sets a deck's runtime LIVE stereo width (0 = mono .. 100 = stereo).
    pub fn set_live_width_pct(&mut self, deck: usize, pct: f32) {
        let deck = deck.min(1);
        let pct = sanitize_live_width_pct(pct);
        self.live_width_pct[deck] = pct;
        self.engine.set_deck_live_width_pct(deck, pct);
        self.refresh_live_preset_match(deck);
        self.refresh_live_input_info(deck);
    }

    /// Switches a LIVE deck's software phono correction, for a turntable without a preamp.
    pub fn set_live_riaa(&mut self, deck: usize, enabled: bool) {
        let deck = deck.min(1);
        self.live_riaa[deck] = enabled;
        self.engine.set_deck_live_riaa(deck, enabled);
        self.refresh_live_preset_match(deck);
    }

    /// Recomputes which quick preset slot (if any) matches the current live settings.
    pub fn refresh_live_preset_match(&mut self, deck: usize) {
        let deck = deck.min(1);
        self.live_preset_active[deck] = live_preset_match(
            &self.live_presets[deck],
            self.live_buf_ms[deck],
            self.live_hpf_hz[deck],
            self.live_width_pct[deck],
            self.live_riaa[deck],
        );
    }

    /// Arms or disarms quick-preset overwrite mode for one deck. FILE decks cannot arm.
    pub fn toggle_live_preset_save(&mut self, deck: usize) {
        let deck = deck.min(1);
        let live = self.deck_source_live(deck);
        let armed = toggle_live_save_armed(&mut self.live_preset_save_armed[deck], live);
        self.status = if !live {
            say::MessageIsInFileModeLivePresets {
                deck: deck_text(deck),
            }
            .say()
        } else if armed {
            say::MessageLivePresetSaveArmedClickA {
                deck: deck_text(deck),
            }
            .say()
        } else {
            say::MessageLivePresetSaveCancelled {
                deck: deck_text(deck),
            }
            .say()
        };
    }

    /// Recalls a quick Live Input Preset, or stores the current BUF/HPF/WIDTH into the slot
    /// while SAVE is armed. The slot label and color stay fixed on overwrite.
    pub fn press_live_preset(&mut self, deck: usize, slot: usize) {
        let deck = deck.min(1);
        let current = (
            self.live_buf_ms[deck],
            self.live_hpf_hz[deck],
            self.live_width_pct[deck],
            self.live_riaa[deck],
        );
        let Some(action) = press_live_preset_state(
            &mut self.live_presets[deck],
            &mut self.live_preset_active[deck],
            &mut self.live_preset_save_armed[deck],
            slot,
            current,
        ) else {
            return;
        };
        let (preset, recalled) = match action {
            LivePresetPress::Recalled(preset) => (preset, true),
            LivePresetPress::Stored(preset) => (preset, false),
        };
        if recalled {
            self.set_live_buf_ms(deck, preset.buf_ms);
            self.set_live_hpf_hz(deck, preset.hpf_hz);
            self.set_live_width_pct(deck, preset.width_pct);
            self.set_live_riaa(deck, preset.riaa);
            self.live_preset_active[deck] = Some(slot);
        }
        let verb = if recalled { "recalled" } else { "saved" };
        self.status = say::MessageLivePreset {
            deck: deck_text(deck),
            slot: slot + 1,
            action: &verb,
            preset: preset.label,
            percent: live_preset_values_text(
                preset.buf_ms,
                preset.hpf_hz,
                preset.width_pct,
                preset.riaa,
            ),
        }
        .say();
    }

    /// Whether RESET is available: any live control is off its flat default, or a preset slot
    /// is selected (so RESET can clear the selection).
    pub fn live_reset_available(&self, deck: usize) -> bool {
        let deck = deck.min(1);
        live_reset_available_state(
            self.param(ParamId::DECK_GAINS[deck]),
            self.live_buf_ms[deck],
            self.live_hpf_hz[deck],
            self.live_width_pct[deck],
            self.live_riaa[deck],
            self.live_preset_active[deck],
        )
    }

    /// Resets this deck's live knobs to flat defaults (GAIN +0.0 dB, HPF OFF, RIAA off,
    /// WIDTH 100%, BUF 25 ms) and clears the active preset selection. Stored preset slots are untouched.
    /// The active selection is not auto-matched again after RESET; all badges stay inactive
    /// until the user clicks a preset pad.
    pub fn reset_live_knobs(&mut self, deck: usize) {
        let deck = deck.min(1);
        let Some((gain, buf_ms, hpf_hz, width_pct, riaa, active)) = reset_live_controls_state(
            self.param(ParamId::DECK_GAINS[deck]),
            self.live_buf_ms[deck],
            self.live_hpf_hz[deck],
            self.live_width_pct[deck],
            self.live_riaa[deck],
            self.live_preset_active[deck],
        ) else {
            return;
        };
        self.sound_preset_active = None;
        self.params.set(ParamId::DECK_GAINS[deck], gain);
        self.live_buf_ms[deck] = buf_ms;
        self.live_hpf_hz[deck] = hpf_hz;
        self.live_width_pct[deck] = width_pct;
        self.engine.set_deck_live_buffer_ms(deck, buf_ms);
        self.engine.set_deck_live_hpf_hz(deck, hpf_hz);
        self.engine.set_deck_live_width_pct(deck, width_pct);
        self.live_riaa[deck] = riaa;
        self.engine.set_deck_live_riaa(deck, riaa);
        self.live_preset_active[deck] = active;
        self.refresh_live_input_info(deck);
        self.status = say::MessageLiveControlsResetToFlatDefaults {
            deck: deck_text(deck),
        }
        .say();
    }

    /// Re-applies each deck's source to the engine after a preset or snapshot restore: OFF and
    /// MUTE survive for LIVE decks, and nothing survives for the others.
    fn sync_live_input_mutes(&mut self) {
        for deck in 0..2 {
            let input = self.deck_input(deck);
            self.set_deck_input(deck, input);
            if input == DeckInput::File {
                self.live_preset_save_armed[deck] = false;
            }
        }
    }

    /// Follows source parameters that a preset has just written.
    fn sync_preset_sources(&mut self) {
        let failures = self.engine.sync_deck_sources();
        self.sync_live_input_mutes();
        for (deck, failure) in failures.into_iter().enumerate() {
            self.deck_input_status[deck] =
                failure.unwrap_or_else(|| self.engine.deck_input_state(deck));
        }
    }

    pub fn trigger_backspin(&mut self, deck: usize) {
        let action = if deck == 0 {
            MidiAction::DeckARewind
        } else {
            MidiAction::DeckBRewind
        };
        if self.learn.active() {
            self.learn.arm_action(action);
            self.status = say::MessageMidiLearnArmedSendANote {
                action: action_label(action),
            }
            .say();
            return;
        }
        self.disengage_manual_override();
        if self.deck_source_live(deck) {
            self.status = say::MessageIsInLiveModeBackspinIs {
                deck: deck_text(deck),
            }
            .say();
            return;
        }
        if self.engine.trigger_backspin(deck) {
            self.deck_backspinning[deck] = true;
            self.status = say::MessageBackspinPullUp {
                deck: deck_text(deck),
            }
            .say();
        } else if self.deck_durations[deck] <= 0.0 {
            self.status = say::MessageLoadATrackOnFirst {
                deck: deck_text(deck),
            }
            .say();
        }
    }

    pub fn seek_fraction(&mut self, deck: usize, fraction: f32) {
        self.disengage_manual_override();
        let fraction = fraction.clamp(0.0, 1.0);
        self.engine.seek_deck_fraction(deck, fraction);
        let duration = self.deck_durations[deck];
        self.deck_positions[deck] = f64::from(fraction) * duration;
        self.deck_time_warning[deck] = false;
        let d = deck.min(1);
        self.deck_visual_playhead[d].reset(self.deck_positions[d]);
        self.live_playhead_seconds[d].store(self.deck_positions[d].to_bits(), Ordering::Relaxed);
        self.last_zoom_position[d] = self.deck_positions[d];
        self.live_zoom_wave_rev[d].bump();
    }

    /// Waveform click/drag scrub. Both decks share the same clamped seek action as the
    /// progress bar, so a drag anywhere in the well lands on an exact fractional position.
    pub fn scrub_deck(&mut self, deck: usize, fraction: f32) {
        self.seek_fraction(deck, fraction);
    }

    pub fn seek_relative(&mut self, deck: usize, seconds: f64) {
        self.disengage_manual_override();
        let position = self.deck_positions[deck];
        let duration = self.deck_durations[deck].max(0.001);
        let fraction = ((position + seconds) / duration).clamp(0.0, 1.0) as f32;
        self.seek_fraction(deck, fraction);
    }

    pub fn selected_pad_name(&self) -> &str {
        self.sample_names
            .get(self.selected_pad)
            .map_or("", String::as_str)
    }

    pub fn select_pad(&mut self, slot: usize) {
        let next = slot.min(self.sample_names.len().saturating_sub(1));
        if self.selected_pad != next && self.pad_cue_active.is_some() {
            self.engine.stop_cue_sample();
        }
        self.selected_pad = next;
        self.engine.set_selected_pad_hint(next);
    }

    /// Selection without triggering the pad (pointer focus, keyboard navigation).
    pub fn select_pad_only(&mut self, slot: usize) {
        self.select_pad(slot);
    }

    pub fn toggle_pad_edit_mode(&mut self) {
        self.pad_edit_mode = !self.pad_edit_mode;
        self.status = if self.pad_edit_mode {
            TextKey::MessagePadEditArmedTouchAnyPad.into()
        } else {
            TextKey::MessagePadEditOffPadsReadyTo.into()
        };
    }

    pub fn stop_all_samples(&mut self) {
        self.engine.stop_all_samples();
        self.status = TextKey::StatusPadsStopped.into();
    }

    pub fn toggle_pad_cue(&mut self, slot: usize) {
        let slot = slot.min(PAD_COUNT - 1);
        if self.sample_names[slot].is_empty() {
            self.status = say::MessagePadIsEmptyLoadASound {
                slot: format!("{:02}", slot + 1),
            }
            .say();
            return;
        }
        let started = self.engine.toggle_cue_sample(slot);
        self.status = if started {
            say::MessageHeadphoneCuePadHeadphonesOnly {
                slot: format!("{:02}", slot + 1),
                name: &self.sample_names[slot],
            }
            .say()
        } else {
            say::MessageStoppedHeadphoneCuePad {
                slot: format!("{:02}", slot + 1),
            }
            .say()
        };
    }

    pub fn pad_loop_active(&self, slot: usize) -> bool {
        slot < PAD_COUNT && (self.pad_loop_mask & (1u16 << slot)) != 0
    }

    /// Handles a direct pad click:
    /// - When `EDIT PAD` is armed or `Shift` is held: selects the pad silently into the inspector.
    /// - When `EDIT PAD` is off and the pad is empty: opens the sample picker for that pad.
    /// - When `EDIT PAD` is off and loaded: fires the sample and highlights the hit pad.
    pub fn pad_pressed(&mut self, slot: usize, tx: &mut Tx) {
        let slot = slot.min(PAD_COUNT - 1);
        if self.pad_edit_mode || self.shift_held {
            self.select_pad(slot);
            self.status = say::StatusEditingPad {
                slot: format!("{:02}", slot + 1),
            }
            .say();
        } else if self.sample_names[slot].is_empty() {
            self.select_pad(slot);
            ui::actions::choose_sample(tx, slot);
        } else {
            self.trigger_sample(slot);
        }
    }

    pub fn select_and_trigger_sample(&mut self, slot: usize) {
        self.select_pad(slot);
        self.trigger_sample(slot);
    }

    /// The pad's live playback mode. Reads the same atomics the render thread snapshots.
    pub fn pad_play_mode(&self, slot: usize) -> PadPlayMode {
        let slot = slot.min(PAD_COUNT - 1);
        PadPlayMode::from_choice(self.params.get_choice(ParamId::SAMPLE_PLAY_MODE[slot]))
    }

    pub fn set_pad_play_mode(&mut self, slot: usize, mode: PadPlayMode) {
        let slot = slot.min(PAD_COUNT - 1);
        self.set_param(ParamId::SAMPLE_PLAY_MODE[slot], mode as usize as f32);
    }

    /// Normalized start position (`0..=1`) for the pad's next trigger or next loop wrap.
    pub fn pad_start_ratio(&self, slot: usize) -> f32 {
        let slot = slot.min(PAD_COUNT - 1);
        self.params.get(ParamId::SAMPLE_START[slot])
    }

    pub fn set_pad_start_ratio(&mut self, slot: usize, ratio: f32) {
        let slot = slot.min(PAD_COUNT - 1);
        self.set_param(ParamId::SAMPLE_START[slot], ratio.clamp(0.0, 1.0));
    }

    /// Length of the pad's sample in seconds, 0.0 when empty.
    pub fn sample_duration(&self, slot: usize) -> f32 {
        self.engine.sample_duration(slot.min(PAD_COUNT - 1))
    }

    /// Shared peak overview for the pad waveform, without copying PCM.
    pub fn sample_overview(&self, slot: usize) -> Option<std::sync::Arc<[f32]>> {
        self.engine.sample_overview(slot.min(PAD_COUNT - 1))
    }

    pub fn suggested_sample_kit_filename(&self) -> String {
        let base = if let Some(index) = self.sample_kit {
            sample_kit::KITS[index].0
        } else {
            self.custom_sample_kit_name
                .as_deref()
                .unwrap_or("sample-kit")
        };
        let mut slug = String::with_capacity(base.len() + 5);
        let mut dash = false;
        for ch in base.chars() {
            if ch.is_ascii_alphanumeric() {
                if dash && !slug.is_empty() {
                    slug.push('-');
                }
                slug.push(ch.to_ascii_lowercase());
                dash = false;
            } else {
                dash = true;
            }
        }
        if slug.is_empty() {
            slug.push_str("sample-kit");
        }
        slug.push_str(".json");
        slug
    }

    fn reset_pad_params_to_defaults(&mut self) {
        for slot in 0..PAD_COUNT {
            for id in [
                ParamId::SAMPLE_GAIN[slot],
                ParamId::SAMPLE_START[slot],
                ParamId::SAMPLE_ECHO_SEND[slot],
                ParamId::SAMPLE_REVERB_SEND[slot],
                ParamId::SAMPLE_PLAY_MODE[slot],
            ] {
                self.params.set(id, id.spec().default);
            }
        }
    }

    fn snapshot_sample_kit(&self, name: String) -> sample_kit::SampleKitFile {
        let pads = (0..PAD_COUNT)
            .map(|slot| sample_kit::SamplePadEntry {
                slot,
                name: self.sample_names[slot].clone(),
                path: self.sample_paths[slot].clone(),
                gain: self.params.get(ParamId::SAMPLE_GAIN[slot]),
                start: self.params.get(ParamId::SAMPLE_START[slot]),
                echo_send: self.params.get(ParamId::SAMPLE_ECHO_SEND[slot]),
                reverb_send: self.params.get(ParamId::SAMPLE_REVERB_SEND[slot]),
                loop_mode: self.pad_play_mode(slot) == PadPlayMode::Loop,
            })
            .collect();
        sample_kit::SampleKitFile {
            schema_version: sample_kit::KIT_SCHEMA_VERSION,
            name,
            pads,
        }
    }

    pub fn create_new_sample_kit_at(&mut self, path: &std::path::Path) {
        if self.refuse_while_sampler_loads() {
            return;
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("NEW KIT")
            .to_uppercase();
        self.engine.stop_all_samples();
        if let Err(error) = self.put_empty_sample_bank() {
            self.status = say::MessageCouldNotClearPads {
                error: reason(&error),
            }
            .say();
            return;
        }
        self.sample_kit = None;
        self.custom_sample_kit_name = Some(name.clone());
        self.last_hit_pad = None;
        self.reset_pad_params_to_defaults();
        let kit_file = self.snapshot_sample_kit(name.clone());
        self.status = match sample_kit::save_file(path, &kit_file) {
            Ok(()) => say::MessageCreatedBlankSamplePresetAt {
                name: &name,
                path: path.display().to_string(),
            }
            .say(),
            Err(error) => say::MessageBlankKitActiveCouldNotSave {
                error: reason(&error),
            }
            .say(),
        };
    }

    pub fn save_sample_kit_to(&mut self, path: &std::path::Path) {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("CUSTOM KIT")
            .to_uppercase();
        let kit_file = self.snapshot_sample_kit(name.clone());
        match sample_kit::save_file(path, &kit_file) {
            Ok(()) => {
                self.sample_kit = None;
                self.custom_sample_kit_name = Some(name.clone());
                self.status = say::MessageSamplePresetSavedTo {
                    name: &name,
                    path: path.display().to_string(),
                }
                .say();
            }
            Err(error) => {
                self.status = say::MessageCouldNotSaveSamplePreset {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn load_sample_kit_from(&mut self, path: PathBuf) {
        self.start_kit_load(
            || sample_kit::load_file(path),
            TextKey::MessageLoadingSamplePreset.into(),
        );
    }

    pub fn reset_sample_kit(&mut self) {
        if self.refuse_while_sampler_loads() {
            return;
        }
        self.engine.stop_all_samples();
        self.reset_pad_params_to_defaults();
        if let Some(index) = self.sample_kit {
            let status = say::MessageResetting {
                name: sample_kit::KITS[index].0,
            }
            .say();
            self.start_kit_load(|| sample_kit::load(index), status);
        } else if let Err(error) = self.put_empty_sample_bank() {
            self.status = say::MessageCouldNotClearPads {
                error: reason(&error),
            }
            .say();
        } else {
            self.custom_sample_kit_name = None;
            self.last_hit_pad = None;
            self.status = TextKey::StatusPadsReset.into();
        }
    }

    pub fn trigger_sample(&mut self, slot: usize) {
        let slot = slot.min(PAD_COUNT - 1);
        let was_looping = self.pad_loop_active(slot);
        self.engine.trigger_sample(slot);
        let name = &self.sample_names[slot];
        if !name.is_empty() {
            self.last_hit_pad = Some(slot);
        }
        self.status = if name.is_empty() {
            say::MessageSampleIsEmptyLoadASound {
                slot: format!("{:02}", slot + 1),
            }
            .say()
        } else if self.pad_play_mode(slot) == PadPlayMode::Loop {
            if was_looping {
                say::MessageStoppedLoop {
                    slot: format!("{:02}", slot + 1),
                    name: &name,
                }
                .say()
            } else {
                say::MessageLoopingSample {
                    slot: format!("{:02}", slot + 1),
                    name: &name,
                }
                .say()
            }
        } else {
            say::MessageFiredSample {
                slot: format!("{:02}", slot + 1),
                name: &name,
            }
            .say()
        };
    }

    /// The active module preset's display name, with a tweak marker when its parameters drifted.
    pub fn module_preset_label(&self, module: ModuleKind) -> String {
        let Some(index) = self.module_presets[module.index()] else {
            return TextKey::CommonPresetCaps
                .text(self.settings.locale)
                .to_owned();
        };
        let Some(preset) = module.presets().get(index) else {
            return TextKey::CommonPresetCaps
                .text(self.settings.locale)
                .to_owned();
        };
        if self.module_preset_tweaked(module) {
            format!("{} *", preset.name)
        } else {
            preset.name.to_owned()
        }
    }

    pub fn module_preset_tweaked(&self, module: ModuleKind) -> bool {
        let Some(index) = self.module_presets[module.index()] else {
            return false;
        };
        module.presets().get(index).is_some_and(|preset| {
            preset
                .values
                .iter()
                .any(|&(id, value)| (self.params.get(id) - id.spec().clamp(value)).abs() > 1.0e-6)
        })
    }

    pub fn apply_module_preset(&mut self, module: ModuleKind, index: usize) {
        let Some(name) = apply_module_preset_to_store(&self.params, module, index) else {
            return;
        };
        self.sound_preset_active = None;
        self.module_presets[module.index()] = Some(index);
        let module = match module {
            ModuleKind::Mic => TextKey::MessagePresetMicrophone.say(),
            module => module.label().into(),
        };
        self.status = say::MessagePreset {
            module,
            name: &name,
        }
        .say();
    }

    pub fn cycle_module_preset(&mut self, module: ModuleKind, forward: bool) {
        let count = module.presets().len();
        if count == 0 {
            return;
        }
        let next = match self.module_presets[module.index()] {
            Some(index) if forward => (index + 1) % count,
            Some(index) => (index + count - 1) % count,
            None if forward => 0,
            None => count - 1,
        };
        self.apply_module_preset(module, next);
    }

    pub fn fx_preset_favorites(&self, module: ModuleKind) -> Vec<usize> {
        self.settings.fx_favorite_indices(module)
    }

    pub fn is_fx_preset_favorite(&self, module: ModuleKind, index: usize) -> bool {
        self.settings.is_fx_favorite(module, index)
    }

    pub fn toggle_fx_preset_favorite(&mut self, module: ModuleKind, index: usize) {
        self.settings.toggle_fx_favorite(module, index);
        if let Err(error) = preset::save_settings(&self.settings) {
            self.status = say::StatusSettingsSaveFailed { error }.say();
        }
    }

    #[cfg(any(debug_assertions, test))]
    fn save_dev_state(&self) -> Vec<u8> {
        #[derive(serde::Serialize)]
        struct Snapshot {
            settings: AppSettings,
            selected_pad: usize,
            sampler_drawer: bool,
            library_visible: bool,
            crate_deck: usize,
            sample_kit: Option<usize>,
            preset: SoundPreset,
        }
        let snapshot = Snapshot {
            settings: self.settings.clone(),
            selected_pad: self.selected_pad,
            sampler_drawer: self.sampler_drawer,
            library_visible: self.library_visible,
            crate_deck: self.crate_deck,
            sample_kit: self.sample_kit,
            preset: SoundPreset::from_store(&self.params, "DevState"),
        };
        serde_json::to_vec(&snapshot).unwrap_or_default()
    }

    #[cfg(any(debug_assertions, test))]
    fn restore_dev_state(&mut self, bytes: Vec<u8>) {
        #[derive(serde::Deserialize)]
        struct Snapshot {
            settings: AppSettings,
            selected_pad: usize,
            sampler_drawer: bool,
            library_visible: bool,
            crate_deck: usize,
            sample_kit: Option<usize>,
            preset: SoundPreset,
        }
        let Ok(snapshot) = serde_json::from_slice::<Snapshot>(&bytes) else {
            return;
        };
        self.settings = snapshot.settings;
        self.apply_learn_options();
        self.reload_active_palette();
        self.selected_pad = snapshot.selected_pad.min(PAD_COUNT - 1);
        self.sampler_drawer = snapshot.sampler_drawer;
        self.library_visible = snapshot.library_visible;
        self.crate_deck = snapshot.crate_deck.min(1);
        match restore_dev_preset(&self.params, &snapshot.preset) {
            Ok(()) => {
                self.module_presets = [None; ModuleKind::COUNT];
                // The persisted layout owns the unseen-crossfader override.
                self.sync_single_deck_audio();
                self.sync_preset_sources();
                self.status = say::MessagePresetLoaded {
                    preset: snapshot.preset.name,
                }
                .say();
            }
            Err(error) => {
                self.status = say::MessageCouldNotApplyPreset {
                    error: reason(&error),
                }
                .say()
            }
        }
        if let Some(kit_index) = snapshot.sample_kit {
            let status = self.status.clone();
            self.start_kit_load(|| sample_kit::load(kit_index), status);
        }
    }

    fn apply_preset(&mut self, preset: &SoundPreset) {
        self.release_mic_ptt_holds();
        match preset.apply(&self.params) {
            Ok(()) => {
                self.module_presets = [None; ModuleKind::COUNT];
                // The persisted layout owns the unseen-crossfader override.
                self.sync_single_deck_audio();
                self.sync_preset_sources();
                let _ = self.engine.sync_mic_source();
                self.mic_input_status = self.engine.mic_input_state();
                self.status = say::MessagePresetLoaded {
                    preset: &preset.name,
                }
                .say();
            }
            Err(error) => {
                self.status = say::MessageCouldNotApplyPreset {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn apply_factory_preset(&mut self, index: usize) {
        if let Some(preset) = factory_presets().into_iter().nth(index) {
            // Sound preset recall is FX-scoped, so monitoring and deck controls stay untouched.
            self.apply_preset(&preset);
            self.sound_preset_active = Some(SoundPresetChoice::Factory(index));
        }
    }

    /// SAVE in the preset menu. Asks before it replaces a preset saved earlier.
    pub fn request_preset_save(&mut self) {
        if preset::preset_path().exists() {
            self.ask(PendingModal::ReplaceUserPreset);
        } else {
            self.save_preset_to_config();
        }
    }

    pub fn resolve_preset_save(&mut self, replace: bool) {
        let asked = self.take_confirmation(|ask| *ask == PendingModal::ReplaceUserPreset);
        if asked.is_some() && replace {
            self.save_preset_to_config();
        }
    }

    fn save_preset_to_config(&mut self) {
        let preset = SoundPreset::from_store(&self.params, "User");
        match preset::save_default_preset(&preset) {
            Ok(()) => {
                self.user_preset_name = Some(preset.name.clone());
                self.sound_preset_active = Some(SoundPresetChoice::User);
                self.status = say::MessagePresetSavedTo7 {
                    path: preset::preset_path().display().to_string(),
                }
                .say();
            }
            Err(error) => {
                self.status = say::MessageCouldNotSavePreset {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn load_preset_from_config(&mut self) {
        match preset::load_default_preset() {
            Ok(Some(preset)) => {
                self.apply_preset(&preset);
                self.user_preset_name = Some(preset.name);
                self.sound_preset_active = Some(SoundPresetChoice::User);
            }
            Ok(None) => self.status = TextKey::StatusNoSavedPreset.into(),
            Err(error) => {
                self.status = say::MessageCouldNotLoadPreset {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn suggested_preset_filename(&self) -> String {
        let base = match self.sound_preset_active {
            Some(SoundPresetChoice::User) => {
                self.user_preset_name.as_deref().unwrap_or("slktr-preset")
            }
            Some(SoundPresetChoice::File) => {
                self.preset_file_name.as_deref().unwrap_or("slktr-preset")
            }
            Some(SoundPresetChoice::Factory(index)) => sound_preset_labels()
                .get(index)
                .map_or("slktr-preset", String::as_str),
            None => "slktr-preset",
        };
        let mut slug = String::with_capacity(base.len() + 5);
        let mut dash = false;
        for ch in base.chars() {
            if ch.is_ascii_alphanumeric() {
                if dash && !slug.is_empty() {
                    slug.push('-');
                }
                slug.push(ch.to_ascii_lowercase());
                dash = false;
            } else {
                dash = true;
            }
        }
        if slug.is_empty() {
            slug.push_str("slktr-preset");
        }
        slug.push_str(".json");
        slug
    }

    pub fn create_new_preset_at(&mut self, path: &std::path::Path) {
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::trim)
            .filter(|stem| !stem.is_empty())
            .unwrap_or("New Preset")
            .to_owned();
        if let Some(default_preset) = factory_presets().into_iter().next() {
            self.apply_preset(&default_preset);
        }
        let preset = SoundPreset::from_store(&self.params, &name);
        match preset::export_preset(path, &preset) {
            Ok(()) => {
                self.preset_file_name = Some(name.clone());
                self.sound_preset_active = Some(SoundPresetChoice::File);
                self.status = say::MessageCreatedNewPresetAt {
                    name: &name,
                    path: path.display().to_string(),
                }
                .say();
            }
            Err(error) => {
                self.status = say::MessageCouldNotCreatePreset {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn reset_preset_to_default(&mut self) {
        self.apply_factory_preset(0);
        self.status = TextKey::StatusPresetReset.into();
    }

    pub fn export_preset_to(&mut self, path: &std::path::Path) {
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::trim)
            .filter(|stem| !stem.is_empty())
            .unwrap_or("User")
            .to_owned();
        let preset = SoundPreset::from_store(&self.params, &name);
        match preset::export_preset(path, &preset) {
            Ok(()) => {
                self.preset_file_name = Some(name.clone());
                self.sound_preset_active = Some(SoundPresetChoice::File);
                self.status = say::MessagePresetSavedTo {
                    name: &name,
                    path: path.display().to_string(),
                }
                .say();
            }
            Err(error) => {
                self.status = say::MessageCouldNotSavePreset {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn import_preset_from(&mut self, path: &std::path::Path) {
        match preset::import_preset(path) {
            Ok(mut preset) => {
                if (preset.name.trim().is_empty() || preset.name == "User")
                    && let Some(stem) = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .map(str::trim)
                        .filter(|stem| !stem.is_empty())
                {
                    preset.name = stem.to_owned();
                }
                self.preset_file_name = Some(preset.name.clone());
                self.apply_preset(&preset);
                self.sound_preset_active = Some(SoundPresetChoice::File);
            }
            Err(error) => {
                self.status = say::MessageCouldNotLoadPreset {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn reset_mapping_to_builtin(&mut self) {
        self.learn.clear_armed();
        self.mapping = MappingTable::builtin();
        self.on_mapping_changed(Some("8-Fader Console".to_owned()));
        match preset::save_default_mapping(&self.mapping) {
            Ok(()) => self.status = TextKey::MessageBuiltInAkaiMappingRestored.into(),
            Err(error) => {
                self.status = say::MessageBuiltInMappingRestoredCouldNot {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn save_mapping_to_config(&mut self) {
        self.learn.clear_armed();
        match preset::save_default_mapping(&self.mapping) {
            Ok(()) => {
                self.status = say::MessageMappingSavedTo {
                    path: preset::mapping_path().display().to_string(),
                }
                .say()
            }
            Err(error) => {
                self.status = say::MessageCouldNotSaveMapping {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn load_mapping_from_config(&mut self) {
        self.learn.clear_armed();
        match preset::load_default_mapping() {
            Ok(Some(mapping)) => {
                self.mapping = mapping;
                let name = mapping_preset_name(&self.mapping, None);
                self.on_mapping_changed(Some(name));
                self.status = TextKey::StatusMidiMappingLoaded.into();
            }
            Ok(None) => self.status = TextKey::StatusNoMidiProfile.into(),
            Err(error) => {
                self.status = say::MessageCouldNotLoadMapping {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn export_mapping_to(&mut self, path: &std::path::Path) {
        self.learn.clear_armed();
        match preset::export_mapping(path, &self.mapping) {
            Ok(()) => {
                self.status = say::MessageMappingExportedTo {
                    path: path.display().to_string(),
                }
                .say()
            }
            Err(error) => {
                self.status = say::MessageCouldNotExportMapping {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    pub fn import_mapping_from(&mut self, path: &std::path::Path) {
        self.learn.clear_armed();
        match preset::import_mapping(path) {
            Ok(mapping) => {
                self.mapping = mapping;
                let name = mapping_preset_name(&self.mapping, Some(path));
                self.on_mapping_changed(Some(name));
                let _ = preset::save_default_mapping(&self.mapping);
                self.status = TextKey::MessageMappingProfileImported.into();
            }
            Err(error) => {
                self.status = say::MessageCouldNotImportMapping {
                    error: reason(&error),
                }
                .say()
            }
        }
    }

    /// One deck's independent crate. Deck A and Deck B keep separate lists, folders,
    /// selections, loaded indices and auto-next state.
    pub fn crate_for(&self, deck: usize) -> &CrateList {
        if deck == 0 {
            &self.crate_a
        } else {
            &self.crate_b
        }
    }

    pub fn crate_for_mut(&mut self, deck: usize) -> &mut CrateList {
        if deck == 0 {
            &mut self.crate_a
        } else {
            &mut self.crate_b
        }
    }

    /// The deck that `Enter` and the MIDI load button use, and that the library shows as their
    /// target. In 1 DECK mode it is the visible deck.
    pub fn active_crate_deck(&self) -> usize {
        if self.settings.layout == LayoutMode::SingleDeck {
            self.visible_single_deck.min(1)
        } else {
            self.crate_deck.min(1)
        }
    }

    pub fn active_crate(&self) -> &CrateList {
        self.crate_for(self.active_crate_deck())
    }

    pub fn active_crate_mut(&mut self) -> &mut CrateList {
        let deck = self.active_crate_deck();
        self.crate_for_mut(deck)
    }

    /// Master-relative reference for one crate drawer.
    ///
    /// An elected master deck wins. With no master elected, 2-deck mode uses the deck opposite
    /// the crate being browsed; 1-deck mode falls back to Deck A, the only visible deck.
    pub fn crate_reference_for(&self, deck: usize) -> CrateReference {
        let deck = self.crate_deck_target(deck);
        let reference_deck =
            crate_reference_deck(self.settings.layout, self.clock_frame().active_master, deck);
        CrateReference::from_analysis(self.deck_analysis(reference_deck))
    }

    /// Active query rows for a crate drawer. Pure in-memory; safe during view rendering.
    pub fn crate_rows_for(&self, deck: usize) -> Vec<CrateRow> {
        let deck = self.crate_deck_target(deck);
        let reference = self.crate_reference_for(deck);
        self.crate_for(deck)
            .visible_rows_with(&self.analysis_cache, reference)
    }

    /// `(matched, total)` track counts for the active query.
    pub fn crate_match_counts(&self, deck: usize) -> (usize, usize) {
        let deck = self.crate_deck_target(deck);
        let reference = self.crate_reference_for(deck);
        self.crate_for(deck)
            .match_counts_with(&self.analysis_cache, reference)
    }

    /// Reconciles the visible row cursor after a query or reference change.
    pub fn sync_crate_query_selection(&mut self, deck: usize) {
        let deck = self.crate_deck_target(deck);
        let reference = self.crate_reference_for(deck);
        let Self {
            crate_a,
            crate_b,
            analysis_cache,
            ..
        } = self;
        let list = if deck == 0 { crate_a } else { crate_b };
        list.sync_selection_with(analysis_cache, reference);
    }

    pub fn set_crate_search_text(&mut self, deck: usize, text: String) {
        let deck = self.crate_deck_target(deck);
        if self.crate_for(deck).query.text != text {
            self.crate_for_mut(deck).query.text = text;
            self.sync_crate_query_selection(deck);
        }
    }

    pub fn clear_crate_search(&mut self, deck: usize) {
        let deck = self.crate_deck_target(deck);
        self.crate_search_edits[deck] = TextEdit::default();
        if !self.crate_for(deck).query.text.is_empty() {
            self.crate_for_mut(deck).query.text.clear();
            self.sync_crate_query_selection(deck);
        }
    }

    pub fn toggle_crate_key_match(&mut self, deck: usize) {
        let deck = self.crate_deck_target(deck);
        let enabled = {
            let query = &mut self.crate_for_mut(deck).query;
            query.key_match_only = !query.key_match_only;
            query.key_match_only
        };
        self.sync_crate_query_selection(deck);
        let reference = self.crate_reference_for(deck);
        self.status = match (enabled, reference.key) {
            (true, Some(key)) => say::MessageKeyMatchFilterOnRelativeCompatible {
                notation: key.notation(self.settings.key_notation),
            }
            .say(),
            (true, None) => TextKey::MessageKeyMatchFilterOnLoadA.into(),
            (false, _) => TextKey::MessageKeyMatchFilterOff.into(),
        };
    }

    pub fn toggle_crate_bpm_window(&mut self, deck: usize) {
        let deck = self.crate_deck_target(deck);
        let enabled = {
            let query = &mut self.crate_for_mut(deck).query;
            query.bpm_window_pct = match query.bpm_window_pct {
                Some(_) => None,
                None => Some(DEFAULT_BPM_WINDOW_PCT),
            };
            query.bpm_window_pct.is_some()
        };
        self.sync_crate_query_selection(deck);
        let reference = self.crate_reference_for(deck);
        self.status = match (enabled, reference.bpm) {
            (true, Some(bpm)) => say::MessageBpmWindowOnAroundBpmHalf {
                percent: format!("{:.0}", DEFAULT_BPM_WINDOW_PCT),
                bpm: format!("{:.1}", bpm),
            }
            .say(),
            (true, None) => TextKey::MessageBpmWindowOnLoadAReference.into(),
            (false, _) => TextKey::MessageBpmWindowOff.into(),
        };
    }

    pub fn cycle_crate_sort(&mut self, deck: usize) {
        let deck = self.crate_deck_target(deck);
        let sort = {
            let query = &mut self.crate_for_mut(deck).query;
            query.sort = query.sort.next();
            query.sort
        };
        self.sync_crate_query_selection(deck);
        self.status = say::MessageCrateSort {
            sort: crate_sort_description(sort),
        }
        .say();
    }

    pub fn crate_scanning_deck(&self, deck: usize) -> bool {
        self.crate_scanning[deck.min(1)]
    }

    /// The flat entry index currently decoding for this deck, so the crate row can show a
    /// LOADING state without waiting for the completion poll.
    pub fn crate_loading_index(&self, deck: usize) -> Option<usize> {
        self.engine
            .with_loading_deck(deck.min(1), |load| match load.source {
                DeckLoadSource::CrateEntry(index) => Some(index),
                _ => None,
            })
            .flatten()
    }

    // ── Shared analysis cache and virtual metadata ───────────────────────────────────────

    /// Pure in-memory analysis lookup. Never stats the file; fingerprint validation happens at
    /// scan, import and track-load boundaries.
    pub fn analysis_for_path(&self, path: &Path) -> Option<&TrackAnalysis> {
        self.analysis_cache.get(path)
    }

    /// Latest master-clock snapshot for the deck readouts.
    pub fn clock_frame(&self) -> ClockFrame {
        self.staged_clock.unwrap_or_else(|| self.engine.clock())
    }

    /// Tells the engine's clock which analysis belongs to a deck. Pure cache read + Arc clone.
    pub(crate) fn publish_deck_analysis(&self, deck: usize, path: &Path) {
        // The deck already plays a newer track; adopting it publishes the right analysis.
        if self.engine.deck_load_landed(deck) {
            return;
        }
        let analysis = self.analysis_cache.get(path).cloned().map(Arc::new);
        self.engine.set_deck_analysis(deck, analysis);
        self.live_zoom_wave_rev[deck.min(1)].bump();
    }

    fn republish_analysis_for_path(&self, path: &Path) {
        for (deck, loaded) in self.deck_track_paths.iter().enumerate() {
            if loaded.as_deref() == Some(path) {
                self.publish_deck_analysis(deck, path);
            }
        }
    }

    /// Pure analysis lookup for the loaded file track. LIVE decks and empty decks return `None`.
    pub fn deck_analysis(&self, deck: usize) -> Option<&TrackAnalysis> {
        let deck = deck.min(1);
        if self.deck_source_live(deck) {
            return None;
        }
        let path = self.deck_track_paths[deck].as_deref()?;
        self.analysis_cache.get(path)
    }

    /// Hot cue shown in one of the four compact deck pads. Pure; safe during view rendering.
    pub fn deck_hot_cue(&self, deck: usize, slot: usize) -> Option<&HotCue> {
        if slot >= HOT_CUE_SLOTS as usize {
            return None;
        }
        self.deck_analysis(deck)?.hot_cue_for_slot(slot as u8)
    }

    /// True when the deck has a loaded file track whose analysis can be edited.
    pub fn deck_controls_available(&self, deck: usize) -> bool {
        let deck = deck.min(1);
        file_controls_available(
            self.deck_source_live(deck),
            self.deck_loading(deck),
            self.deck_durations[deck],
            self.deck_track_paths[deck].is_some(),
        )
    }

    /// True when the loaded file track has a non-empty beat grid to nudge.
    pub fn deck_grid_available(&self, deck: usize) -> bool {
        self.deck_controls_available(deck)
            && self
                .deck_analysis(deck)
                .and_then(|analysis| analysis.beat_grid.as_ref())
                .is_some_and(|grid| !grid.is_empty())
    }

    fn editable_deck_path(&self, deck: usize) -> Result<PathBuf, Text> {
        let deck = deck.min(1);
        let label = deck_text(deck);
        if self.deck_source_live(deck) {
            return Err(say::StatusDeckLiveNoEdits { deck: label }.say());
        }
        if self.deck_loading(deck) {
            return Err(say::StatusDeckStillLoading { deck: label }.say());
        }
        if self.engine.duration_deck_seconds(deck) <= 0.0 {
            return Err(say::StatusLoadFileTrackFirst { deck: label }.say());
        }
        self.deck_track_paths[deck]
            .clone()
            .ok_or_else(|| say::StatusDeckNoFileTrack { deck: label }.say())
    }

    /// Returns the loaded deck's cache path, creating an analysis entry from the file
    /// fingerprint at this user-action boundary when none exists yet.
    fn ensure_deck_analysis_entry(&mut self, deck: usize) -> Result<PathBuf, Text> {
        let path = self.editable_deck_path(deck)?;
        if self.analysis_cache.get(&path).is_none() {
            let fingerprint = FileFingerprint::from_path(&path).ok_or_else(|| {
                say::StatusCouldNotReadForAnalysis {
                    path: path.display().to_string(),
                }
                .say()
            })?;
            self.manual_analysis_edits.remove(&path_cache_key(&path));
            self.analysis_cache
                .insert(path.clone(), fingerprint, TrackAnalysis::new(fingerprint));
        }
        Ok(path)
    }

    fn deck_playhead_seconds(&self, deck: usize) -> f64 {
        let deck = deck.min(1);
        let duration = self.engine.duration_deck_seconds(deck);
        if duration <= 0.0 {
            return 0.0;
        }
        self.engine.position_deck_seconds(deck).clamp(0.0, duration)
    }

    fn mark_manual_analysis_edit(
        &mut self,
        path: &Path,
        edits: ManualAnalysisEdits,
        message: impl Into<Text>,
    ) {
        let entry = self
            .manual_analysis_edits
            .entry(path_cache_key(path))
            .or_default();
        entry.grid |= edits.grid;
        entry.downbeat |= edits.downbeat;
        entry.hot_cues |= edits.hot_cues;
        self.republish_analysis_for_path(path);
        self.status = message.into();
        self.save_crate();
    }

    /// Moves the downbeat / bar anchor to the current playhead ("SET 1").
    pub fn set_deck_downbeat(&mut self, deck: usize) {
        let deck = deck.min(1);
        let path = match self.ensure_deck_analysis_entry(deck) {
            Ok(path) => path,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let playhead = self.deck_playhead_seconds(deck);
        let mut had_grid = false;
        let changed = self.analysis_cache.get_mut(&path).is_some_and(|analysis| {
            had_grid = analysis
                .beat_grid
                .as_ref()
                .is_some_and(|grid| !grid.is_empty());
            analysis.set_downbeat(playhead)
        });
        if !changed {
            self.status = say::MessageCouldNotSetDownbeat {
                deck: deck_text(deck),
            }
            .say();
            return;
        }
        self.mark_manual_analysis_edit(
            &path,
            ManualAnalysisEdits {
                grid: had_grid,
                downbeat: true,
                hot_cues: false,
            },
            say::StatusDownbeatSet {
                deck: deck_text(deck),
                time: format_time(playhead),
            }
            .say(),
        );
    }

    /// Nudges the loaded deck's beat grid by 10 ms (`direction < 0` earlier, `> 0` later).
    pub fn nudge_deck_grid(&mut self, deck: usize, direction: i8) {
        let deck = deck.min(1);
        if direction == 0 {
            return;
        }
        let path = match self.editable_deck_path(deck) {
            Ok(path) => path,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let has_grid = self
            .analysis_cache
            .get(&path)
            .and_then(|analysis| analysis.beat_grid.as_ref())
            .is_some_and(|grid| !grid.is_empty());
        if !has_grid {
            self.status = say::MessageNoBeatGridIsAvailableOn {
                deck: deck_text(deck),
            }
            .say();
            return;
        }
        let path = match self.ensure_deck_analysis_entry(deck) {
            Ok(path) => path,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let delta = if direction < 0 {
            -GRID_NUDGE_SECONDS
        } else {
            GRID_NUDGE_SECONDS
        };
        let applied = self
            .analysis_cache
            .get_mut(&path)
            .and_then(|analysis| analysis.nudge_beat_grid(delta));
        let Some(applied) = applied else {
            self.status = say::MessageNoBeatGridIsAvailableOn {
                deck: deck_text(deck),
            }
            .say();
            return;
        };
        let message = if applied.abs() < 1.0e-9 {
            say::MessageBeatGridIsAlreadyAt0 {
                deck: deck_text(deck),
            }
            .say()
        } else {
            say::MessageBeatGridNudgedMs {
                deck: deck_text(deck),
                ms: format!("{:+.0}", applied * 1_000.0),
            }
            .say()
        };
        self.mark_manual_analysis_edit(
            &path,
            ManualAnalysisEdits {
                grid: true,
                downbeat: true,
                hot_cues: false,
            },
            message,
        );
    }

    /// Left-click on a hot-cue pad: trigger a populated slot or store the playhead in an empty
    /// slot. Clearing is a separate action for right-click / Shift-click.
    pub fn press_hot_cue(&mut self, deck: usize, slot: usize) {
        let deck = deck.min(1);
        if slot >= HOT_CUE_SLOTS as usize {
            return;
        }
        let occupied = self
            .deck_analysis(deck)
            .and_then(|analysis| analysis.hot_cue_for_slot(slot as u8))
            .is_some();
        if occupied {
            self.trigger_hot_cue(deck, slot);
        } else {
            self.place_hot_cue(deck, slot);
        }
    }

    /// Triggers a populated hot cue. Play/pause is preserved by the engine: playing decks use
    /// `Deck::seek_smoothed`, paused decks land directly and stay paused.
    pub fn trigger_hot_cue(&mut self, deck: usize, slot: usize) {
        self.disengage_manual_override();
        let deck = deck.min(1);
        if slot >= HOT_CUE_SLOTS as usize {
            self.status = say::MessageHotCueSlotsAre1 {
                count: &HOT_CUE_SLOTS,
            }
            .say();
            return;
        }
        if let Err(error) = self.editable_deck_path(deck) {
            self.status = error;
            return;
        }
        let Some(position) = self
            .deck_analysis(deck)
            .and_then(|analysis| analysis.hot_cue_for_slot(slot as u8))
            .map(|cue| cue.position_seconds)
        else {
            self.status = say::MessageHotCueIsEmpty {
                deck: deck_text(deck),
                slot: slot + 1,
            }
            .say();
            return;
        };
        let duration = self.engine.duration_deck_seconds(deck).max(0.0);
        let target = position.clamp(0.0, duration);
        if self.engine.seek_deck_smoothed(deck, target) {
            self.deck_positions[deck] = target;
            let d = deck.min(1);
            self.deck_visual_playhead[d].reset(target);
            self.live_playhead_seconds[d].store(target.to_bits(), Ordering::Relaxed);
            self.last_zoom_position[d] = target;
            self.live_zoom_wave_rev[d].bump();
            let (slot, time) = (slot + 1, format_time(target));
            self.status = if self.engine.is_playing_deck(deck) {
                say::StatusHotCueAt {
                    deck: deck_text(deck),
                    slot,
                    time,
                }
                .say()
            } else {
                say::StatusHotCueAtPaused {
                    deck: deck_text(deck),
                    slot,
                    time,
                }
                .say()
            };
        } else {
            self.status = say::MessageCouldNotJumpToHotCue {
                deck: deck_text(deck),
                slot: slot + 1,
            }
            .say();
        }
    }

    /// Stores the current playhead as a new hot cue in an empty slot and persists it.
    pub fn place_hot_cue(&mut self, deck: usize, slot: usize) {
        let deck = deck.min(1);
        if slot >= HOT_CUE_SLOTS as usize {
            self.status = say::MessageHotCueSlotsAre1 {
                count: &HOT_CUE_SLOTS,
            }
            .say();
            return;
        }
        let path = match self.ensure_deck_analysis_entry(deck) {
            Ok(path) => path,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let playhead = self.cue_position(deck, self.deck_playhead_seconds(deck));
        let placed = self
            .analysis_cache
            .get_mut(&path)
            .is_some_and(|analysis| analysis.place_hot_cue(slot as u8, playhead));
        if !placed {
            self.status = say::MessageHotCueAlreadyHasACue {
                deck: deck_text(deck),
                slot: slot + 1,
            }
            .say();
            return;
        }
        self.mark_manual_analysis_edit(
            &path,
            ManualAnalysisEdits {
                grid: false,
                downbeat: false,
                hot_cues: true,
            },
            say::StatusHotCueSet {
                deck: deck_text(deck),
                slot: slot + 1,
                time: format_time(playhead),
            }
            .say(),
        );
    }

    /// Clears one populated hot-cue slot and persists. Empty slots and live decks are no-ops.
    pub fn clear_hot_cue(&mut self, deck: usize, slot: usize) {
        let deck = deck.min(1);
        if slot >= HOT_CUE_SLOTS as usize {
            return;
        }
        let Ok(path) = self.editable_deck_path(deck) else {
            return;
        };
        let cleared = self
            .analysis_cache
            .get_mut(&path)
            .is_some_and(|analysis| analysis.clear_hot_cue(slot as u8));
        if !cleared {
            return;
        }
        self.mark_manual_analysis_edit(
            &path,
            ManualAnalysisEdits {
                grid: false,
                downbeat: false,
                hot_cues: true,
            },
            say::StatusHotCueCleared {
                deck: deck_text(deck),
                slot: slot + 1,
            }
            .say(),
        );
    }

    /// Pure virtual-track analysis lookup: the shared cache wins, imported metadata is the
    /// fallback for missing files or not-yet-analyzed imports.
    pub fn analysis_for_virtual<'a>(
        &'a self,
        crate_list: &'a CrateList,
        id: &VirtualTrackId,
    ) -> Option<&'a TrackAnalysis> {
        let track = crate_list.virtual_track(id)?;
        self.analysis_cache
            .get(&track.path)
            .or(Some(&track.analysis))
    }

    /// Pure row lookup used by the Rune crate drawer.
    pub fn analysis_for_row<'a>(
        &'a self,
        crate_list: &'a CrateList,
        row: &CrateRow,
    ) -> Option<&'a TrackAnalysis> {
        crate_list.analysis_for_row_with(&self.analysis_cache, row)
    }

    /// The half/double choice of a library track, or `None` while its BPM is unknown.
    pub fn library_bpm_multiplier(&self, path: &Path) -> Option<BpmMultiplier> {
        self.analysis_cache
            .get(path)
            .or_else(|| self.library.imported_analysis(path))
            .filter(|analysis| analysis.bpm.is_some())
            .map(|analysis| analysis.bpm_multiplier)
    }

    /// Halves, doubles or restores the BPM of library tracks. Tracks without a BPM are left out.
    /// This is a user action, so reading a fingerprint here is allowed.
    pub fn library_set_bpm_multiplier(&mut self, paths: &[PathBuf], multiplier: BpmMultiplier) {
        let mut changed = 0;
        for path in paths {
            if self.library_bpm_multiplier(path).is_none() {
                continue;
            }
            if self.analysis_cache.get(path).is_none() {
                // Only the imported crate knows this BPM so far.
                let imported = self.library.imported_analysis(path).cloned();
                let Some((analysis, fingerprint)) = imported.zip(FileFingerprint::from_path(path))
                else {
                    continue;
                };
                self.analysis_cache
                    .insert(path.clone(), fingerprint, analysis);
            }
            if let Some(analysis) = self.analysis_cache.get_mut(path) {
                analysis.bpm_multiplier = multiplier;
                self.republish_analysis_for_path(path);
                changed += 1;
            }
        }
        if changed == 0 {
            self.status = TextKey::MessageAnalyzeTheTrackBeforeChangingIts.into();
            return;
        }
        self.library.invalidate_indexes();
        self.save_crate();
        self.status = say::MessageBpmOnTrackS {
            multiplier: multiplier.label(),
            count: &changed,
        }
        .say();
    }

    pub fn set_key_notation(&mut self, notation: KeyNotation) {
        self.settings.key_notation = notation;
        let label = notation.label();
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => say::MessageKeyNotation { notation: &label }.say(),
            Err(error) => say::MessageKeyNotationCouldNotSaveSettings {
                notation: &label,
                error: reason(&error),
            }
            .say(),
        };
    }

    pub fn played_count(&self) -> usize {
        self.library.played_tracks.len()
    }

    /// Lets AutoDJ pick every track again. A track that is playing now stays marked.
    pub fn clear_played(&mut self) {
        self.library.clear_played();
        self.played_on_deck = [None, None];
        self.mark_playing_tracks();
        self.rebuild_library_cache();
        self.status = TextKey::MessagePlayedClearedAutodjCanPickThose.into();
    }

    /// Marks a file as PLAYED once its deck plays it. Loading alone does not count.
    fn mark_playing_tracks(&mut self) -> bool {
        let mut changed = false;
        for deck in 0..2 {
            if self.deck_source_live(deck)
                || !self.engine.is_playing_deck(deck)
                || self.engine.deck_load_landed(deck)
                || self.played_on_deck[deck] == self.deck_track_paths[deck]
            {
                continue;
            }
            self.played_on_deck[deck] = self.deck_track_paths[deck].clone();
            if let Some(path) = &self.played_on_deck[deck] {
                self.library.mark_played(path);
                self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
                changed = true;
            }
        }
        changed
    }

    /// Drawer status line: bulk-analysis progress and queue/worker state.
    pub fn analysis_status_text(&self) -> String {
        format_analysis_status(
            self.settings.locale,
            self.bulk_analysis.as_ref(),
            self.analysis_seen.len(),
            self.analysis_worker.pending(),
            self.analysis_worker.busy(),
        )
    }

    pub fn relink_busy(&self) -> bool {
        self.relink_job.is_some()
    }

    pub fn bulk_analysis_active(&self) -> bool {
        self.bulk_analysis.is_some()
    }

    /// True from sending moved tracks to the database until memory has them too. A save in between
    /// would write the old paths back.
    pub(crate) fn relink_saving(&self) -> bool {
        matches!(self.relink_job, Some(RelinkJob::Saving(_)))
    }

    /// RELINK: looks below `root` for every missing track, from folders and from imported crates.
    pub fn relink_missing(&mut self, root: PathBuf) {
        if self.library_job_busy() || self.library_writes_paused() {
            self.status = TextKey::MessageWaitForTheLibraryJobTo.into();
            return;
        }
        if self.relink_job.is_some() {
            self.status = TextKey::MessageWaitForTheCurrentRelinkTo.into();
            return;
        }
        let missing: Vec<_> = self
            .library
            .entries
            .iter()
            .filter(|entry| self.library.is_file_missing(&entry.path))
            .map(|entry| importers::MissingTrack {
                path: entry.path.clone(),
                size: self
                    .analysis_cache
                    .fingerprint(&entry.path)
                    .filter(|stored| !stored.is_empty())
                    .map(|stored| stored.size),
                duration: entry.duration,
            })
            .collect();
        let lists = [&self.crate_a, &self.crate_b];
        if missing.is_empty() && !lists.iter().any(|list| list.has_missing_virtual_tracks()) {
            self.status = TextKey::MessageNoTracksAreMissing.into();
            return;
        }
        let mut crates = lists.map(CrateList::virtual_relink_snapshots);
        let (sender, receiver) = mpsc::channel();
        self.status = say::MessageLookingForMissingTracksIn {
            folder: root.display().to_string(),
        }
        .say();
        let spawned = std::thread::Builder::new()
            .name("slktr-relink".to_owned())
            .spawn(move || {
                let files = importers::FileIndex::below(&root);
                // The drive may be back since the last check.
                let mut missing = missing;
                missing.retain(|track: &importers::MissingTrack| !track.path.exists());
                let local = importers::find_moved_tracks(&missing, &files);
                let mut fingerprints = HashMap::new();
                for (_, imported) in crates.iter_mut().flatten() {
                    let missing: Vec<_> = imported.all_tracks().iter().map(|t| t.missing).collect();
                    importers::relink_from_index(imported, &files);
                    for (was_missing, track) in missing.into_iter().zip(imported.all_tracks()) {
                        if was_missing
                            && !track.missing
                            && let Some(fp) = FileFingerprint::from_path(&track.path)
                        {
                            fingerprints.insert(track.path.clone(), fp);
                        }
                    }
                }
                let _ = sender.send(RelinkResult {
                    crates,
                    fingerprints,
                    local,
                });
            });
        match spawned {
            Ok(_) => self.relink_job = Some(RelinkJob::Searching(receiver)),
            Err(_) => self.status = TextKey::MessageCouldNotStartTheSearchFor.into(),
        }
    }

    fn poll_relink(&mut self) -> bool {
        let Some(RelinkJob::Searching(receiver)) = &self.relink_job else {
            return false;
        };
        // A reload brings its own copy of the library. Relink that one.
        if self.ipc_reload_in_flight() {
            return false;
        }
        let found = match receiver.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                self.relink_job = None;
                self.status = TextKey::MessageTheSearchForMissingTracksStopped.into();
                return true;
            }
        };
        self.relink_job = None;
        let mut report = RelinkReport {
            not_found: found.local.not_found,
            ambiguous: found.local.ambiguous,
            incomplete: found.local.incomplete,
            ..RelinkReport::default()
        };
        for (deck, crates) in found.crates.into_iter().enumerate() {
            let resolved = self
                .crate_for_mut(deck)
                .apply_relinked_virtual_crates(crates);
            report.relinked += resolved.len();
            report.not_found += self.crate_for(deck).missing_virtual_track_count();
            for path in &resolved {
                if let Some(&fingerprint) = found.fingerprints.get(path) {
                    self.queue_analysis(path.clone(), fingerprint, None);
                }
                self.republish_analysis_for_path(path);
            }
        }
        if report.relinked > 0 {
            self.save_crate();
        }
        let mut moves = found.local.moves;
        let all = moves.len();
        let with_work = self.tracks_with_user_work();
        moves.retain(|found| !with_work.contains(&path_cache_key(&found.new)));
        report.occupied = all - moves.len();
        if moves.is_empty() {
            self.status = report.text();
            return true;
        }
        match self.persistence.send(LibraryJob::MoveTracks(moves)) {
            Ok(()) => {
                self.status = TextKey::MessageSavingTheRelinkedTracks.into();
                self.relink_job = Some(RelinkJob::Saving(report));
            }
            Err(error) => {
                self.status = say::MessageCouldNotRelink {
                    error: reason(&error),
                }
                .say()
            }
        }
        true
    }

    /// Keys of tracks that cannot be replaced without losing something the DJ made.
    fn tracks_with_user_work(&self) -> std::collections::HashSet<String> {
        let edited = self.analysis_cache.entries().filter(|entry| {
            let analysis = &entry.analysis;
            !analysis.hot_cues.is_empty()
                || !analysis.tags.is_empty()
                || analysis.riddim.is_some()
                || analysis.bpm_multiplier != BpmMultiplier::Normal
        });
        let crates = self.library.custom_crates.iter();
        edited
            .map(|entry| &entry.path)
            .chain(crates.flat_map(|custom| &custom.tracks))
            .chain(&self.library.prepare)
            .chain(self.deck_track_paths.iter().flatten())
            .map(|path| path_cache_key(path))
            .collect()
    }

    /// The database has the new paths, or refused them all.
    pub(crate) fn finish_relink(&mut self, saved: Result<Vec<importers::TrackMove>, String>) {
        if !self.relink_saving() {
            return;
        }
        let Some(RelinkJob::Saving(mut report)) = self.relink_job.take() else {
            return;
        };
        let moves = match saved {
            Ok(moves) => moves,
            Err(error) => {
                self.status = say::MessageCouldNotRelinkNothingChanged {
                    error: reason(&error),
                }
                .say();
                return;
            }
        };
        self.library.move_tracks(&moves);
        self.crate_a.move_tracks(&moves);
        self.crate_b.move_tracks(&moves);
        self.analysis_cache.move_tracks(&moves);
        for moved in &moves {
            let old = path_cache_key(&moved.old);
            for path in self
                .deck_track_paths
                .iter_mut()
                .chain(&mut self.played_on_deck)
                .flatten()
            {
                if path_cache_key(path) == old {
                    path.clone_from(&moved.new);
                }
            }
            if self.library_selected_paths.remove(&moved.old) {
                self.library_selected_paths.insert(moved.new.clone());
            }
            self.republish_analysis_for_path(&moved.new);
        }
        self.save_crate();
        report.relinked += moves.len();
        self.status = report.text();
    }

    /// Looks for library files that are gone. A slow or unplugged drive only delays the answer.
    pub(crate) fn start_file_check(&mut self) {
        // Pictures are staged with tracks that never existed.
        if rune::is_headless() && !cfg!(test) {
            return;
        }
        if self.file_check.is_some() {
            self.file_check_again = true;
            return;
        }
        let paths: Vec<_> = self
            .library
            .entries
            .iter()
            .map(|e| e.path.clone())
            .collect();
        if !paths.is_empty() {
            self.file_check = library_io::check_files(paths).ok();
        }
    }

    fn poll_file_check(&mut self) -> bool {
        let Some(receiver) = &self.file_check else {
            return false;
        };
        let missing = match receiver.try_recv() {
            Err(TryRecvError::Empty) => return false,
            result => result.ok(),
        };
        self.file_check = None;
        if std::mem::take(&mut self.file_check_again) {
            self.start_file_check();
            return false;
        }
        let changed = missing.is_some_and(|paths| self.library.set_missing_files(&paths));
        if changed {
            self.rebuild_library_cache();
        }
        changed
    }

    fn cancel_bulk_analysis(&mut self) {
        if self.bulk_analysis.take().is_none() {
            return;
        }
        self.analysis_worker.cancel_bulk();
        self.status = TextKey::MessageLibraryAnalysisCancelled.into();
    }

    fn start_library_analysis(&mut self, paths: Vec<PathBuf>) {
        self.cancel_bulk_analysis();
        let total_hint = paths.len();
        if paths.is_empty() {
            self.status = TextKey::MessageNoTracksToAnalyze.into();
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let submit = self.analysis_worker.bulk_sender();
        let cache = self.analysis_cache.clone();
        let regular = self.analysis_seen.clone();
        let spawned = std::thread::Builder::new()
            .name("slktr-analyze-scan".into())
            .spawn(move || {
                let mut seen = HashSet::new();
                let mut total = 0;
                for (i, path) in paths.into_iter().enumerate() {
                    if i % 64 == 0 && sender.send(total).is_err() {
                        return;
                    }
                    let key = path_cache_key(&path);
                    if regular.contains_key(&key) || !seen.insert(key) {
                        continue;
                    }
                    if let Some(fingerprint) = FileFingerprint::from_path(&path)
                        && candidate_needs_analysis(&cache, &path, fingerprint)
                    {
                        if !submit(AnalysisRequest {
                            path,
                            fingerprint,
                            pcm: None,
                            pcm_sample_rate: audio::track::ENGINE_RATE,
                        }) {
                            return;
                        }
                        total += 1;
                    }
                }
                let _ = sender.send(total);
            });
        if spawned.is_err() {
            self.status = TextKey::MessageCouldNotStartTheBulkAnalysis.into();
            return;
        }
        self.bulk_analysis = Some(BulkAnalysisJob {
            receiver: Some(receiver),
            total_hint,
            total: 0,
            completed: 0,
            collector_done: false,
        });
        self.status = say::MessageCheckingTracksForAnalysis { count: &total_hint }.say();
    }

    fn poll_bulk_analysis(&mut self) -> bool {
        let Some(mut job) = self.bulk_analysis.take() else {
            return false;
        };
        if let Some(rx) = &job.receiver {
            loop {
                match rx.try_recv() {
                    Ok(total) => job.total = total,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        job.collector_done = true;
                        job.receiver = None;
                        break;
                    }
                }
            }
        }
        if job.collector_done && job.completed >= job.total {
            self.status = if job.total == 0 {
                TextKey::MessageNoTracksNeedAnalysis.into()
            } else {
                say::MessageLibraryAnalysisFinishedForTracks {
                    count: job.completed,
                }
                .say()
            };
            self.rebuild_library_view_cache();
            return true;
        }
        self.bulk_analysis = Some(job);
        false
    }

    /// Queues one path for background analysis. Returns true when this call added a new
    /// outstanding request; duplicates and already-complete cache entries return false.
    fn queue_analysis(
        &mut self,
        path: PathBuf,
        fingerprint: FileFingerprint,
        pcm: Option<(Arc<[f32]>, u32)>,
    ) -> bool {
        if fingerprint.is_empty() {
            return false;
        }
        let key = path_cache_key(&path);
        if self.analysis_cache.is_current(&path, fingerprint)
            && self
                .analysis_cache
                .get(&path)
                .is_some_and(|analysis| !analysis.needs_analysis())
        {
            return false;
        }
        if let Some(expected) = self.analysis_seen.get(&key) {
            if *expected == fingerprint {
                return false;
            }
            // A file changed while an older job was queued. Keep the newer fingerprint as the
            // only accepted result and drop any not-yet-submitted older backlog entry.

            self.analysis_backlog
                .retain(|request| path_cache_key(&request.path) != key);
        }
        self.analysis_seen.insert(key, fingerprint);
        let (pcm, pcm_sample_rate) = match pcm {
            Some((samples, rate)) => (Some(samples), rate),
            None => (None, audio::track::ENGINE_RATE),
        };
        let request = AnalysisRequest {
            path,
            fingerprint,
            pcm,
            pcm_sample_rate,
        };
        if let Err(request) = self.analysis_worker.submit(request) {
            self.analysis_backlog.push_back(request);
        }
        true
    }

    fn drain_analysis_backlog(&mut self) {
        for _ in 0..AnalysisWorker::queue_capacity() {
            let Some(request) = self.analysis_backlog.pop_front() else {
                break;
            };
            if let Err(request) = self.analysis_worker.submit(request) {
                self.analysis_backlog.push_front(request);
                break;
            }
        }
    }

    fn poll_analysis(&mut self, now: Instant) -> bool {
        let mut changed = false;
        let mut unsaved = false;
        for _ in 0..AnalysisWorker::queue_capacity() {
            let Some(outcome) = self.analysis_worker.try_recv() else {
                break;
            };
            for warning in &outcome.warnings {
                eprintln!("slktr analysis: {}: {warning}", outcome.path.display());
            }
            let key = path_cache_key(&outcome.path);
            if outcome.bulk {
                let Some(job) = self.bulk_analysis.as_mut() else {
                    continue;
                };
                job.completed += 1;
                if self.analysis_seen.contains_key(&key) {
                    continue;
                }
            } else {
                if self.analysis_seen.get(&key) != Some(&outcome.fingerprint) {
                    continue;
                }
                self.analysis_seen.remove(&key);
            }
            // A loaded deck's decoded length beats the file header's.
            if let Some(seconds) = self.loaded_duration(&outcome.path).or(outcome.duration)
                && self.store_duration(&outcome.path, seconds)
            {
                unsaved = true;
            }
            // Both arms below redraw.
            match outcome.result {
                Ok(analysis) => {
                    let path = outcome.path.clone();
                    let edits = self.manual_analysis_edits.get(&key).copied();
                    merge_analysis_preserving_manual_edits(
                        &mut self.analysis_cache,
                        outcome.path,
                        outcome.fingerprint,
                        analysis,
                        edits,
                    );
                    self.republish_analysis_for_path(&path);
                    self.library.invalidate_analysis();
                    self.mark_smart_crate_counts_stale(now);
                    unsaved = true;
                    changed = true;
                }
                Err(error) => {
                    self.status = say::MessageAnalysisFailedFor {
                        path: outcome.path.display().to_string(),
                        error: reason(&error),
                    }
                    .say();
                    changed = true;
                }
            }
        }
        self.drain_analysis_backlog();
        if self.poll_bulk_analysis() {
            changed = true;
        }
        if unsaved {
            self.schedule_analysis_save();
        }
        changed
    }

    /// The decoded length of `path`, when a deck has finished loading it.
    fn loaded_duration(&self, path: &Path) -> Option<f64> {
        (0..2)
            .find(|&deck| {
                self.deck_track_paths[deck].as_deref() == Some(path)
                    && !self.deck_loading(deck)
                    && self.deck_generations[deck] == self.engine.deck_load_generation(deck)
            })
            .map(|deck| self.deck_durations[deck])
            .filter(|&seconds| seconds > 0.0)
    }

    /// Stores a track's length wherever it is listed. Returns true when something changed; the
    /// caller persists and redraws.
    fn store_duration(&mut self, path: &Path, seconds: f64) -> bool {
        // `|`, not `||`: every list takes the length.
        self.library.set_duration(path, seconds)
            | self.crate_a.set_duration(path, seconds)
            | self.crate_b.set_duration(path, seconds)
    }

    /// Queues lazy embedded-art extraction for one track path. Runs on the UI thread only as a
    /// non-blocking queue send after cheap in-memory checks; never called from `view()`, folder
    /// scans, or the real-time audio thread.
    fn request_art_for_path(&mut self, path: &Path) {
        let key = path_cache_key(path);
        if self.art_pending.contains(&key) || self.art_negative.contains(&key) {
            return;
        }
        if self.library.thumb_hash_for_path(path).is_some() {
            return;
        }
        if self
            .art_worker
            .get_or_insert_with(ArtWorker::new)
            .submit(ArtRequest {
                path: path.to_path_buf(),
                thumb_hash: None,
            })
            .is_ok()
        {
            self.art_pending.insert(key);
        }
    }

    /// Drains completed background art extractions on the UI thread, storing the resolved
    /// content hash on the in-memory library and deck entries. Persists once per poll when a
    /// hash changed.
    fn poll_art(&mut self) -> bool {
        let mut changed = false;
        let mut hashes_updated = false;
        for _ in 0..ART_WORKER_QUEUE_CAPACITY {
            let Some(outcome) = self.art_worker.as_mut().and_then(ArtWorker::try_recv) else {
                break;
            };
            let key = path_cache_key(&outcome.path);
            self.art_pending.remove(&key);
            match outcome.thumb_hash {
                Some(hash) => {
                    let library_updated = self
                        .library
                        .set_thumb_hash(&outcome.path, Some(hash.clone()));
                    let deck_a_updated = self
                        .crate_a
                        .set_thumb_hash(&outcome.path, Some(hash.clone()));
                    let deck_b_updated = self.crate_b.set_thumb_hash(&outcome.path, Some(hash));
                    if library_updated || deck_a_updated || deck_b_updated {
                        hashes_updated = true;
                        changed = true;
                    }
                }
                None => {
                    self.art_negative.insert(key);
                }
            }
        }
        if hashes_updated {
            self.schedule_library_save();
        }
        changed
    }

    /// Explicit fingerprint validation for cached tracks inside a scanned folder. Only cached
    /// paths are stat-ed, not every scanned file.
    fn validate_analysis_cache_under(&mut self, folder: &Path) {
        let paths: ValidationBatch = self
            .analysis_cache
            .entries()
            .filter(|entry| entry.path.starts_with(folder) && !entry.fingerprint.is_empty())
            .map(|entry| (entry.path.clone(), entry.fingerprint))
            .collect();
        if !paths.is_empty()
            && let Err(error) = self.persistence.send(LibraryJob::Validate(paths))
        {
            self.status = Text::from(error);
        }
    }

    fn apply_library_result(&mut self, result: LibraryResult) -> bool {
        match result {
            LibraryResult::Loaded(deck, id, path, fingerprint) => {
                if self.deck_loaded_request[deck] != id
                    || self.deck_track_paths[deck].as_ref() != Some(&path)
                {
                    return false;
                }
                let mut invalidated = false;
                // An entry holding only tags has an empty fingerprint: nothing to invalidate.
                if self
                    .analysis_cache
                    .fingerprint(&path)
                    .zip(fingerprint)
                    .is_some_and(|(stored, now)| !stored.is_empty() && stored != now)
                {
                    self.analysis_cache.invalidate(&path);
                    self.manual_analysis_edits.remove(&path_cache_key(&path));
                    self.library.invalidate_indexes();
                    self.schedule_analysis_save();
                    invalidated = true;
                }
                self.publish_deck_analysis(deck, &path);
                if let Some(fingerprint) = fingerprint {
                    // Checked after the read, so the samples cannot be a newer track's.
                    let pcm = self
                        .engine
                        .track_deck_pcm(deck)
                        .filter(|_| !self.engine.deck_load_landed(deck));
                    self.queue_analysis(path, fingerprint, pcm);
                }
                if invalidated {
                    self.refresh_smart_crate_counts();
                    self.rebuild_library_cache();
                }
                true
            }
            LibraryResult::Invalid(paths) => {
                let mut changed = false;
                for (path, expected) in paths {
                    if !expected.is_empty() && self.analysis_cache.is_current(&path, expected) {
                        self.analysis_cache.invalidate(&path);
                        self.republish_analysis_for_path(&path);
                        self.manual_analysis_edits.remove(&path_cache_key(&path));
                        changed = true;
                    }
                }
                if changed {
                    self.library.invalidate_indexes();
                    self.rebuild_library_cache();
                    self.schedule_analysis_save();
                }
                changed
            }
            LibraryResult::Moved(result) => {
                self.finish_relink(result);
                true
            }
            LibraryResult::DurationFailed(error) => {
                self.schedule_library_save();
                self.status = say::MessageCouldNotSaveTrackDuration {
                    error: reason(&error),
                }
                .say();
                true
            }
            LibraryResult::PlaysFailed(plays, error) => {
                self.persistence.retry_plays(plays, &error);
                false
            }
            LibraryResult::Saved(version, result) => {
                self.library_save_finished(version, result.as_ref().copied().map_err(|e| &**e))
            }
            LibraryResult::Reloaded {
                version,
                token,
                result,
            } => {
                // A reload saves first, and counts as a save.
                let saved = result.as_ref().map(|_| ()).map_err(|error| &**error);
                self.library_save_finished(version, saved) | self.ipc_reload_finished(token, result)
            }
            LibraryResult::Barrier => false,
            LibraryResult::MaintenanceReady => {
                self.dispatch_library_maintenance();
                true
            }
            LibraryResult::Maintenance(result) => {
                self.finish_library_maintenance(result);
                true
            }
        }
    }

    fn load_virtual_track_for(
        &mut self,
        deck: usize,
        id: VirtualTrackId,
        path: PathBuf,
        title: String,
    ) {
        self.disengage_manual_override();
        let deck = deck.min(1);
        let reference = self.crate_reference_for(deck);
        {
            let Self {
                crate_a,
                crate_b,
                analysis_cache,
                ..
            } = self;
            let list = if deck == 0 { crate_a } else { crate_b };
            list.reveal_virtual_track_with(&id, analysis_cache, reference);
        }
        let artist = self
            .crate_for(deck)
            .virtual_track(&id)
            .map(|track| track.artist.trim().to_owned())
            .filter(|artist| !artist.is_empty())
            .unwrap_or_else(|| self.resolve_artist_for_path(deck, &path));
        let load = DeckLoad {
            artist,
            source: DeckLoadSource::Imported(id),
            ..DeckLoad::skip(path)
        };
        self.status = match self.request_deck_load(deck, load) {
            Ok(_) => say::MessageLoadingImportedTrackOn {
                deck: deck_text(deck),
                title: &title,
            }
            .say(),
            Err(error) => say::MessageCouldNotLoadImportedTrack {
                error: reason(&error),
            }
            .say(),
        };
    }

    /// The only way a file reaches a deck. Until the load lands, and if it is refused or fails,
    /// the deck keeps the track and identity it has.
    fn request_deck_load(&mut self, deck: usize, load: DeckLoad) -> Result<u64, String> {
        let path = load.path.clone();
        let request = self.engine.request_deck_load(deck, load)?;
        self.request_art_for_path(&path);
        Ok(request)
    }

    /// Loads a virtual track selected by its stable id. Returns false when the id no longer
    /// resolves or the file is missing.
    fn load_virtual_neighbor_for(&mut self, deck: usize, id: VirtualTrackId) -> bool {
        let deck = deck.min(1);
        let (path, title, missing) = {
            let Some(track) = self.crate_for(deck).virtual_track(&id) else {
                return false;
            };
            let title = if track.title.is_empty() {
                track.path.file_stem().map_or_else(
                    || track.path.to_string_lossy().into_owned(),
                    |stem| stem.to_string_lossy().into_owned(),
                )
            } else {
                track.title.clone()
            };
            (track.path.clone(), title, track.missing)
        };
        if missing {
            self.status = say::MessageMissingImportedFileUseRelinkIn {
                path: path.display().to_string(),
            }
            .say();
            return false;
        }
        self.load_virtual_track_for(deck, id, path, title);
        true
    }

    pub fn toggle_crate(&mut self, deck: usize) {
        self.crate_deck = self.crate_deck_target(deck);
        self.toggle_dj_library();
    }

    pub fn open_crate(&mut self, deck: usize) {
        self.close_dropdown();
        self.close_header_popover();
        self.library_visible = true;
        self.library_focus_pending = true;
        self.crate_deck = self.crate_deck_target(deck);
        self.close_library_menu();
    }

    /// Set the destination deck for keyboard and MIDI loads.
    pub fn select_crate_deck(&mut self, deck: usize) {
        self.close_dropdown();
        self.crate_deck = self.crate_deck_target(deck);
        self.library_visible = true;
        self.sync_crate_query_selection(self.crate_deck);
        self.status = say::MessageEnterLoadsOn {
            deck: deck_text(self.active_crate_deck()),
        }
        .say();
    }

    fn crate_deck_target(&self, deck: usize) -> usize {
        if self.settings.layout == LayoutMode::SingleDeck {
            0
        } else {
            deck.min(1)
        }
    }

    pub fn select_crate(&mut self, index: usize) {
        self.active_crate_mut().select(index);
    }

    /// Selects a visible row (folder or track) in the open deck crate.
    pub fn select_crate_row(&mut self, row: usize) {
        let deck = self.active_crate_deck();
        let reference = self.crate_reference_for(deck);
        let Self {
            crate_a,
            crate_b,
            analysis_cache,
            ..
        } = self;
        let list = if deck == 0 { crate_a } else { crate_b };
        list.select_visible_with(row, analysis_cache, reference);
    }

    pub fn crate_step(&mut self, delta: i8, tx: &mut Tx) {
        self.library_visible = true;
        let count = self.library_view_cache.rows.len();
        if count == 0 {
            return;
        }
        let index = match self.library_selected_row {
            Some(i) => (i as isize + isize::from(delta)).rem_euclid(count as isize) as usize,
            None if delta < 0 => count - 1,
            None => 0,
        };
        self.select_library_row(index, false, false);
        tx.scroll_into_view(self.library_row_key(index));
    }

    pub fn load_crate_selected(&mut self) {
        if let Some(index) = self.library_selected_row {
            self.library_load_row_to_deck(index, self.active_crate_deck());
        }
    }

    /// Non-blocking Next Track request for `deck`. Supersedes any in-flight load via the
    /// monotonic per-deck `load_gen` request id and returns that id when accepted.
    pub fn request_next_track(&mut self, deck: usize) -> Option<u64> {
        self.step_crate_playback_request(deck, 1)
    }

    /// Non-blocking Previous Track request for `deck`. Supersedes any in-flight load via the
    /// monotonic per-deck `load_gen` request id and returns that id when accepted.
    pub fn request_prev_track(&mut self, deck: usize) -> Option<u64> {
        self.step_crate_playback_request(deck, -1)
    }

    /// Step from the loaded (or currently loading) crate track, wrapping at either end. With no
    /// track loaded from the crate, start playback from its selection.
    pub fn step_crate_playback(&mut self, deck: usize, delta: i8) {
        let _ = self.step_crate_playback_request(deck, delta);
    }

    fn step_crate_playback_request(&mut self, deck: usize, delta: i8) -> Option<u64> {
        let started = Instant::now();
        let deck = deck.min(1);
        if self.deck_source_live(deck) {
            self.status = say::MessageIsInLiveModeTrackStepping {
                deck: deck_text(deck),
            }
            .say();
            return None;
        }
        // Derive the stepping base from any in-flight load so rapid Next/Prev clicks advance
        // sequentially and supersede the old decode instead of stalling or getting refused.
        let inflight_source = self
            .engine
            .with_loading_deck(deck, |load| load.source.clone());
        let virtual_active = matches!(inflight_source, Some(DeckLoadSource::Imported(_)))
            || self.crate_for(deck).loaded_virtual.is_some()
            || self.crate_for(deck).selected_virtual.is_some();
        if virtual_active {
            if let Some(DeckLoadSource::Imported(inflight_id)) = inflight_source {
                self.crate_for_mut(deck).selected_virtual = Some(inflight_id);
            }
            let next = self.crate_for(deck).active_virtual_neighbor(delta);
            let db_lookup_ms = started.elapsed().as_secs_f64() * 1000.0;
            if db_lookup_ms > 16.0 {
                eprintln!(
                    "slktr perf: step_crate_playback(deck={deck}, delta={delta}) db_lookup_ms={db_lookup_ms:.1}"
                );
            }
            if let Some(id) = next {
                if self.load_virtual_neighbor_for(deck, id) {
                    return self.engine.unsettled_deck_load(deck);
                }
            } else {
                self.status = say::MessageNoPlayableImportedTrackNextTo {
                    deck: deck_text(deck),
                }
                .say();
            }
            return None;
        }
        let crate_list = self.crate_for(deck);
        let len = crate_list.entries.len();
        if len == 0 {
            self.status = say::MessageCrateIsEmpty {
                crate_name: if deck == 0 { "A" } else { "B" },
            }
            .say();
            return None;
        }
        let base = match inflight_source {
            Some(DeckLoadSource::CrateEntry(idx)) if idx < len => Some(idx),
            _ => crate_list.loaded,
        };
        let target = base.map_or(crate_list.selected, |loaded| {
            if delta < 0 {
                (loaded + len - 1) % len
            } else {
                (loaded + 1) % len
            }
        });
        let db_lookup_ms = started.elapsed().as_secs_f64() * 1000.0;
        let req_started = Instant::now();
        let request = self.load_crate_index_for_request(deck, target);
        let request_load_ms = req_started.elapsed().as_secs_f64() * 1000.0;
        let total_ms = started.elapsed().as_secs_f64() * 1000.0;
        if total_ms > 16.0 {
            eprintln!(
                "slktr perf: step_crate_playback(deck={deck}, delta={delta}) db_lookup_ms={db_lookup_ms:.1} request_load_ms={request_load_ms:.1} total_ms={total_ms:.1}"
            );
        }
        request
    }

    pub fn load_crate_index_for(&mut self, deck: usize, index: usize) {
        let _ = self.load_crate_index_for_request(deck, index);
    }

    fn load_crate_index_for_request(&mut self, deck: usize, index: usize) -> Option<u64> {
        self.disengage_manual_override();
        let deck = deck.min(1);
        let Some(entry) = self.crate_for(deck).entries.get(index).cloned() else {
            self.status = say::MessageCrateIsEmpty {
                crate_name: if deck == 0 { "A" } else { "B" },
            }
            .say();
            return None;
        };
        // Select the crate entry and expand its ancestor folders in O(depth) without rebuilding
        // the full 15k+ `visible_rows()` tree on the UI thread; readers resolve lazily.
        self.crate_for_mut(deck).select_entry_fast(index);
        let artist = entry
            .artist
            .as_deref()
            .map(str::trim)
            .filter(|artist| !artist.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| self.resolve_artist_for_path(deck, &entry.path));
        let load = DeckLoad {
            artist,
            source: DeckLoadSource::CrateEntry(index),
            ..DeckLoad::skip(entry.path)
        };
        match self.request_deck_load(deck, load) {
            Ok(request) => {
                self.status = say::MessageLoadingCrateTrackOn {
                    crate_name: if deck == 0 { "A" } else { "B" },
                    deck: deck_text(deck),
                    title: entry.title,
                }
                .say();
                Some(request)
            }
            Err(error) => {
                self.status = say::MessageCouldNotLoadCrateTrack {
                    error: reason(&error),
                }
                .say();
                None
            }
        }
    }

    pub fn add_crate_folder(&mut self, path: std::path::PathBuf) {
        let deck = self.active_crate_deck();
        self.queue_crate_folder(deck, path);
    }

    pub fn add_crate_files(&mut self, paths: Vec<std::path::PathBuf>) {
        let deck = self.active_crate_deck();
        self.add_crate_files_for(deck, paths);
    }

    pub fn add_crate_files_for(&mut self, deck: usize, paths: Vec<std::path::PathBuf>) -> usize {
        let deck = deck.min(1);
        let added = self.crate_for_mut(deck).add_paths(paths.clone());
        if let Some(index) = paths.iter().find_map(|path| {
            self.crate_for(deck)
                .entries
                .iter()
                .position(|e| &e.path == path)
        }) {
            self.crate_for_mut(deck).reveal_entry(index);
        }
        self.save_crate();
        self.status = if added == 0 {
            TextKey::MessageNoNewSupportedAudioFilesWere.into()
        } else {
            say::MessageAddedTrackSToCrate {
                count: &added,
                crate_name: if deck == 0 { "A" } else { "B" },
            }
            .say()
        };
        added
    }

    // ── Desktop drag and drop ──────────────────────────────────────────────────────────────

    pub fn drag_hover_target(&self, target: DropTarget) -> bool {
        match target.normalized() {
            DropTarget::Deck(deck) => self.drag_hover.deck(deck),
            DropTarget::Crate(_) => self.drag_hover.library(),
            DropTarget::LibraryTable => self.drag_hover.library_table(),
            DropTarget::UserCrate(name) => self.drag_hover.user_crate(&name),
            DropTarget::Queue => self.drag_hover.queue(),
            DropTarget::SamplePad(pad) => self.drag_hover.pad(pad),
        }
    }

    pub fn set_drag_hover(&mut self, target: DropTarget, over: bool) {
        self.drag_hover.set(target, over);
    }

    /// Clears the highlights of both desktop file drags and in-app track drags.
    pub fn clear_all_drag_hovers(&mut self) {
        self.drag_hover.clear();
        self.track_drag_hover = None;
    }

    /// The window lost focus: no more key-ups or drag-leaves can be relied on.
    fn window_focus_lost(&mut self) {
        self.release_window_holds();
        // Shift's release goes to whichever window has focus now.
        self.shift_held = false;
        self.clear_all_drag_hovers();
        self.tooltip.dismiss();
    }

    pub fn is_deck_any_drag_hovered(&self, deck: usize) -> bool {
        self.drag_hover.deck(deck) || self.is_deck_track_drag_hovered(deck)
    }

    pub fn is_library_table_drag_hovered(&self) -> bool {
        self.drag_hover.library_table()
    }

    pub fn is_user_crate_drag_hovered(&self, name: &str) -> bool {
        self.drag_hover.user_crate(name) || self.is_user_crate_track_drag_hovered(name)
    }

    pub fn is_user_crate_track_drag_hovered(&self, name: &str) -> bool {
        matches!(&self.track_drag_hover, Some(TrackDropTarget::UserCrate(n)) if n == name)
    }

    pub fn is_queue_any_drag_hovered(&self) -> bool {
        self.drag_hover.queue() || self.queue_drop_insert_index().is_some()
    }

    pub fn handle_file_drop(&mut self, target: DropTarget, paths: &[PathBuf]) {
        self.clear_all_drag_hovers();
        if paths.is_empty() {
            self.status = say::MessageNothingWasDroppedOn {
                target: reason(&target_label(target)),
            }
            .say();
            return;
        }
        let accepts = match target {
            DropTarget::SamplePad(_) => accepts_audio_file,
            _ => accepts_folder_or_audio,
        };
        if !paths.iter().any(|path| accepts(path)) {
            self.handle_rejected_drop(target, paths);
            return;
        }
        let action = match plan_drop(target, paths) {
            DropAction::LibraryTable { batch } => match &self.library_selection {
                track_meta::LibrarySidebarSelection::CustomCrate(name) => DropAction::UserCrate {
                    name: name.clone(),
                    batch,
                },
                _ => DropAction::LibraryTable { batch },
            },
            DropAction::Crate { deck, batch } => DropAction::Crate {
                deck: self.crate_deck_target(deck),
                batch,
            },
            action => action,
        };
        let active_deck = self.active_crate_deck();
        let batch = match &action {
            DropAction::Deck { batch, .. }
            | DropAction::Crate { batch, .. }
            | DropAction::LibraryTable { batch }
            | DropAction::UserCrate { batch, .. }
            | DropAction::Queue { batch }
            | DropAction::Pad { batch, .. } => batch,
        };
        if self.library_writes_paused() {
            self.status = TextKey::MessageWaitForTheLibraryJobTo.into();
            return;
        }
        if batch.audio.len() > 1 {
            let started = self.snapshot_before_library_change(
                TextKey::JobBeforeImport,
                move |state, result| match result {
                    Ok(()) => state.apply_file_drop(action, active_deck),
                    Err(error) => {
                        state.status = say::MessageTrackImportCancelled {
                            error: reason(&error),
                        }
                        .say()
                    }
                },
            );
            if let Err(error) = started {
                self.status = say::MessageTrackImportCancelled {
                    error: reason(&error),
                }
                .say();
            }
        } else {
            self.apply_file_drop(action, active_deck);
        }
    }

    fn apply_file_drop(&mut self, action: DropAction, active_deck: usize) {
        match action {
            DropAction::Deck { deck, batch } => self.drop_batch_on_deck(deck, batch),
            DropAction::Crate { deck, batch } => self.drop_batch_on_crate(deck, batch),
            DropAction::LibraryTable { batch } => self.import_batch_to_library(active_deck, batch),
            DropAction::UserCrate { name, batch } => {
                self.drop_batch_on_user_crate(active_deck, name, batch)
            }
            DropAction::Queue { batch } => self.drop_batch_on_queue(active_deck, batch),
            DropAction::Pad { pad, batch } => self.drop_batch_on_pad(pad, active_deck, batch),
        }
    }

    /// A drag with no supported files is claimed by the target so the footer can explain why
    /// it landed nowhere. Nothing is loaded and no target stays highlighted.
    pub fn handle_rejected_drop(&mut self, target: DropTarget, paths: &[PathBuf]) {
        self.clear_all_drag_hovers();
        let names = summarize_paths(paths);
        let accepted = match target {
            DropTarget::SamplePad(_) => TextKey::StatusOneAudioFile,
            _ => TextKey::StatusAudioFilesOrFolder,
        };
        self.status = say::MessageCantDropOnExpected {
            names: &names,
            target: reason(&target_label(target)),
            accepted,
            extensions: &SUPPORTED_AUDIO_LABEL,
        }
        .say();
    }

    /// Adds dropped files to `deck`'s list, which `save_crate` mirrors into the Unified Library.
    /// Returns how many the library did not have yet. The caller must call `save_crate`.
    fn register_dropped_audio(&mut self, deck: usize, files: &[PathBuf]) -> usize {
        let new = files
            .iter()
            .filter(|path| {
                self.library
                    .entry_meta_by_key(&path_cache_key(path))
                    .is_none()
            })
            .count();
        self.crate_for_mut(deck).add_paths(files.iter().cloned());
        new
    }

    fn analyze_dropped_audio(&mut self, files: &[PathBuf]) {
        for path in files {
            if let Some(fingerprint) = FileFingerprint::from_path(path) {
                self.queue_analysis(path.clone(), fingerprint, None);
            }
        }
    }

    /// Reveals the first dropped file in the deck's own list.
    fn reveal_in_crate(&mut self, deck: usize, files: &[PathBuf]) {
        if let Some(index) = files.iter().find_map(|path| {
            self.crate_for(deck)
                .entries
                .iter()
                .position(|entry| &entry.path == path)
        }) {
            self.crate_for_mut(deck).reveal_entry(index);
        }
    }

    /// Selects the dropped files in the library table when the current view shows them.
    fn select_dropped_rows(&mut self, files: &[PathBuf]) {
        let keys: HashSet<String> = files.iter().map(|path| path_cache_key(path)).collect();
        let rows: Vec<(usize, PathBuf)> = (0..self.library_view_cache.rows.len())
            .filter_map(|index| Some((index, self.library_path(index)?)))
            .filter(|(_, path)| keys.contains(&path_cache_key(path)))
            .collect();
        let Some((first, anchor)) = rows.first().cloned() else {
            return;
        };
        self.clear_library_selection();
        self.library_selected_row = Some(first);
        self.library_anchor = Some(anchor);
        self.library_selected_paths
            .extend(rows.into_iter().map(|(_, path)| path));
        self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
    }

    /// Queues dropped folders for scanning and notes everything in the batch that was not a
    /// usable audio file.
    fn finish_drop_batch(
        &mut self,
        deck: usize,
        folders: Vec<PathBuf>,
        user_crate: Option<&str>,
        missing: usize,
        unsupported: usize,
        notes: &mut Vec<Text>,
    ) {
        if !folders.is_empty() {
            notes.push(
                say::StatusNoteIndexing {
                    count: folders.len(),
                }
                .say(),
            );
        }
        for folder in folders {
            self.queue_folder_scan(deck, folder, user_crate.map(str::to_owned));
        }
        if missing > 0 {
            notes.push(say::StatusNoteNotFound { count: missing }.say());
        }
        if unsupported > 0 {
            notes.push(say::StatusNoteUnsupported { count: unsupported }.say());
        }
    }

    fn drop_batch_on_deck(&mut self, deck: usize, batch: DropBatch) {
        let deck = deck.min(1);
        let (files, missing) = present_files(batch.audio);
        let mut notes = Vec::new();
        if !batch.folders.is_empty() {
            self.library_visible = true;
            self.crate_deck = deck;
        }

        if let Some((first, extra)) = files.split_first() {
            // Registered before the load, so the library knows its title.
            self.register_dropped_audio(deck, std::slice::from_ref(first));
            let new_extra = self.register_dropped_audio(deck, extra);
            self.reveal_in_crate(deck, std::slice::from_ref(first));
            self.save_crate();
            if new_extra > 0 {
                notes.push(say::StatusNoteMoreAdded { count: new_extra }.say());
            }
            if extra.len() > new_extra {
                notes.push(
                    say::StatusNoteMoreThere {
                        count: extra.len() - new_extra,
                    }
                    .say(),
                );
            }
        }
        self.finish_drop_batch(
            deck,
            batch.folders,
            None,
            missing,
            batch.unsupported.len(),
            &mut notes,
        );

        // Last, because scan messages must not replace the load's own status.
        self.status.clear();
        if let Some((first, extra)) = files.split_first() {
            self.load_track(deck, first.clone());
            let waiting = self
                .pending_deck_drop()
                .is_some_and(|pending| pending.deck == deck && &pending.path == first);
            if waiting {
                self.status = say::MessageConfirmToLoadOn {
                    title: self.library.title_for_path(first),
                    deck: deck_text(deck),
                }
                .say();
            }
            // A load that lands queues its own analysis and reuses the decoded samples.
            if waiting || !self.deck_loading(deck) {
                self.analyze_dropped_audio(std::slice::from_ref(first));
            }
            self.analyze_dropped_audio(extra);
        }
        if self.status.is_empty() {
            self.status = say::MessageNothingWasLoadedOn {
                deck: deck_text(deck),
            }
            .say();
        }
        if !notes.is_empty() {
            {
                self.status.push(" · ");
                self.status.push(Text::join(&notes, " · "));
            };
        }
    }

    fn drop_batch_on_crate(&mut self, deck: usize, batch: DropBatch) {
        self.library_visible = true;
        self.crate_deck = deck;
        self.import_batch_to_library(deck, batch);
    }

    fn import_batch_to_library(&mut self, deck: usize, batch: DropBatch) {
        let (files, missing) = present_files(batch.audio);
        let mut notes = Vec::new();
        if !files.is_empty() {
            let new = self.register_dropped_audio(deck, &files);
            self.reveal_in_crate(deck, &files);
            self.save_crate();
            self.analyze_dropped_audio(&files);
            self.select_dropped_rows(&files);
            notes.push(say::StatusNoteAdded { count: new }.say());
            if files.len() > new {
                notes.push(
                    say::StatusNoteThere {
                        count: files.len() - new,
                    }
                    .say(),
                );
            }
        }
        self.finish_drop_batch(
            deck,
            batch.folders,
            None,
            missing,
            batch.unsupported.len(),
            &mut notes,
        );
        self.status = say::MessageLibrary {
            notes: Text::join(&notes, " · "),
        }
        .say();
    }

    fn drop_batch_on_user_crate(&mut self, deck: usize, name: String, batch: DropBatch) {
        let (files, missing) = present_files(batch.audio);
        let mut notes = Vec::new();
        if !files.is_empty() {
            let new = self.register_dropped_audio(deck, &files);
            match self.add_to_user_crate(&name, files.clone()) {
                Some(added) => {
                    notes.push(say::StatusNoteAdded { count: added }.say());
                    if files.len() > added {
                        notes.push(
                            say::StatusNoteThere {
                                count: files.len() - added,
                            }
                            .say(),
                        );
                    }
                }
                None => notes.push(say::StatusNoteCrateGone { count: new }.say()),
            }
            self.save_crate();
            self.analyze_dropped_audio(&files);
            self.select_dropped_rows(&files);
        }
        self.finish_drop_batch(
            deck,
            batch.folders,
            Some(&name),
            missing,
            batch.unsupported.len(),
            &mut notes,
        );
        self.status = say::MessageCrate {
            crate_name: &name,
            notes: Text::join(&notes, " · "),
        }
        .say();
    }

    /// Folders are indexed into the library but not queued: a whole folder could bury the set.
    fn drop_batch_on_queue(&mut self, deck: usize, batch: DropBatch) {
        let (files, missing) = present_files(batch.audio);
        let mut notes = Vec::new();
        if !files.is_empty() {
            self.register_dropped_audio(deck, &files);
            let before = self.library.prepare.len();
            self.library.add_to_prepare(files.clone());
            let queued = self.library.prepare.len() - before;
            self.save_crate();
            self.analyze_dropped_audio(&files);
            notes.push(say::StatusNoteAdded { count: queued }.say());
            if files.len() > queued {
                notes.push(
                    say::StatusNoteQueued {
                        count: files.len() - queued,
                    }
                    .say(),
                );
            }
        }
        if !batch.folders.is_empty() {
            notes.push(TextKey::StatusNoteFoldersLibrary.into());
        }
        self.finish_drop_batch(
            deck,
            batch.folders,
            None,
            missing,
            batch.unsupported.len(),
            &mut notes,
        );
        self.status = say::MessageQueue {
            notes: Text::join(&notes, " · "),
        }
        .say();
    }

    fn drop_batch_on_pad(&mut self, pad: usize, deck: usize, batch: DropBatch) {
        let pad = pad.min(PAD_COUNT - 1);
        let (files, missing) = present_files(batch.audio);
        let mut notes = Vec::new();
        self.status.clear();
        if let Some(first) = files.first().cloned() {
            let new = self.register_dropped_audio(deck, &files);
            self.save_crate();
            self.analyze_dropped_audio(&files);
            self.load_sample_async(pad, first);
            if files.len() > 1 {
                notes.push(
                    say::StatusNoteExtraFiles {
                        count: files.len() - 1,
                    }
                    .say(),
                );
            }
            if new > 0 {
                notes.push(say::StatusNoteAddedLibrary { count: new }.say());
            }
        }
        if !batch.folders.is_empty() {
            notes.push(TextKey::StatusNoteFoldersPad.into());
        }
        self.finish_drop_batch(
            deck,
            Vec::new(),
            None,
            missing,
            batch.unsupported.len(),
            &mut notes,
        );
        if self.status.is_empty() {
            self.status = say::MessageNothingWasLoadedOnSamplePad {
                pad: format!("{:02}", pad + 1),
            }
            .say();
        }
        if !notes.is_empty() {
            {
                self.status.push(" · ");
                self.status.push(Text::join(&notes, " · "));
            };
        }
    }

    fn queue_crate_folder(&mut self, deck: usize, path: PathBuf) {
        self.queue_folder_scan(deck, path, None);
    }

    /// Queues a folder scan on the deck's worker. One scan runs per deck; extra dropped
    /// folders wait their turn so a multi-folder drop is not silently discarded.
    fn queue_folder_scan(&mut self, deck: usize, path: PathBuf, user_crate: Option<String>) {
        let deck = deck.min(1);
        self.crate_scan_queue[deck].push_back(FolderScan {
            path: path.clone(),
            user_crate,
        });
        if let Some(started) = self.begin_next_crate_scan(deck) {
            self.status = say::MessageScanningCrateFolder {
                crate_name: if deck == 0 { "A" } else { "B" },
                folder: started.display().to_string(),
            }
            .say();
        } else {
            self.status = say::MessageQueuedCrateFolder {
                crate_name: if deck == 0 { "A" } else { "B" },
                folder: path.display().to_string(),
            }
            .say();
        }
    }

    fn begin_next_crate_scan(&mut self, deck: usize) -> Option<PathBuf> {
        let deck = deck.min(1);
        if self.crate_scan[deck].is_some() || self.scanning_root[deck].is_some() {
            return None;
        }
        let scan = self.crate_scan_queue[deck].pop_front()?;
        let path = scan.path.clone();
        let (sender, receiver) = mpsc::channel();
        self.scanning_root[deck] = Some(scan);
        self.crate_scan[deck] = Some(receiver);
        self.crate_scanning[deck] = true;
        let scan_path = path.clone();
        std::thread::spawn(move || {
            let result = Ok(scan_folder(&scan_path));
            let _ = sender.send(result);
        });
        Some(path)
    }

    fn poll_folder_import(&mut self) -> bool {
        if self.library_worker_busy() {
            return false;
        }
        for deck in 0..2 {
            let event =
                self.crate_scan[deck]
                    .as_ref()
                    .and_then(|receiver| match receiver.try_recv() {
                        Ok(result) => Some(result),
                        Err(TryRecvError::Empty) => None,
                        Err(TryRecvError::Disconnected) => {
                            Some(Err("crate scan worker stopped unexpectedly".to_owned()))
                        }
                    });
            let Some(result) = event else {
                continue;
            };
            self.crate_scan[deck] = None;
            match result {
                Ok(scan) if scan.root_error.is_none() && !scan.entries.is_empty() => {
                    let started = self.snapshot_before_library_change(
                        TextKey::JobBeforeFolder,
                        move |state, backed_up| {
                            match backed_up {
                                Ok(()) => state.apply_folder_import(deck, scan),
                                Err(error) => {
                                    state.status = say::MessageFolderImportCancelled {
                                        error: reason(&error),
                                    }
                                    .say()
                                }
                            }
                            state.advance_folder_import(deck);
                        },
                    );
                    if let Err(error) = started {
                        self.status = say::MessageFolderImportCancelled {
                            error: reason(&error),
                        }
                        .say();
                        self.advance_folder_import(deck);
                    }
                }
                Ok(scan) => {
                    self.apply_folder_import(deck, scan);
                    self.advance_folder_import(deck);
                }
                Err(error) => {
                    self.status = say::MessageCrateScanFailed {
                        crate_name: if deck == 0 { "A" } else { "B" },
                        error: reason(&error),
                    }
                    .say();
                    self.advance_folder_import(deck);
                }
            }
            return true;
        }
        false
    }

    fn apply_folder_import(&mut self, deck: usize, scan: CrateScanResult) {
        let user_crate = self.scanning_root[deck]
            .take()
            .and_then(|scan| scan.user_crate);
        let crate_name = if deck == 0 { "A" } else { "B" };
        let folder = scan.folder.clone();
        let had_tracks = !scan.entries.is_empty();
        let truncated = scan.truncated;
        let skipped = scan.skipped;
        let root_error = scan.root_error.clone();
        if let Some(error) = root_error {
            self.status = say::MessageCrateScanCouldNotRead {
                crate_name: &crate_name,
                folder: folder.display().to_string(),
                error: reason(&error),
            }
            .say();
        } else {
            self.validate_analysis_cache_under(&folder);
            if had_tracks {
                self.library.restore_folder(&folder);
            }
            let into_crate = user_crate.filter(|_| had_tracks).map(|name| {
                let paths = scan.entries.iter().map(|e| e.path.clone()).collect();
                let count = self.add_to_user_crate(&name, paths);
                (name, count)
            });
            let added = self.crate_for_mut(deck).add_scan(scan);
            self.save_crate();
            self.start_file_check();
            let mut status = if had_tracks {
                say::MessageCrateScanCompleteNewTrackS {
                    crate_name: &crate_name,
                    count: &added,
                }
                .say()
            } else {
                // An explicitly dropped empty folder must not add a dead
                // `0 TRK` root; explain why the library stayed unchanged.
                say::MessageCrateNoSupportedAudioInNothing {
                    crate_name: &crate_name,
                    folder: folder.display().to_string(),
                    extensions: &SUPPORTED_AUDIO_LABEL,
                }
                .say()
            };
            match into_crate {
                Some((name, Some(count))) => {
                    status.push(
                        say::StatusAddedToCrate {
                            count,
                            crate_name: name,
                        }
                        .say(),
                    );
                }
                Some((name, None)) => {
                    status.push(say::StatusCrateGone { crate_name: name }.say());
                }
                None => {}
            }
            if had_tracks && truncated {
                status.push(TextKey::StatusScanCapped);
            }
            if skipped > 0 {
                status.push(if skipped == 1 {
                    TextKey::StatusSkippedOne.into()
                } else {
                    say::StatusSkippedMany { count: skipped }.say()
                });
            }
            self.status = status;
        }
    }

    fn advance_folder_import(&mut self, deck: usize) {
        self.scanning_root[deck] = None;
        if let Some(next) = self.begin_next_crate_scan(deck) {
            let next = next.file_name().map_or_else(
                || next.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            self.status.push(say::MessageNext { title: &next }.say());
        }
        self.crate_scanning[deck] =
            self.crate_scan[deck].is_some() || !self.crate_scan_queue[deck].is_empty();
    }

    pub fn toggle_crate_auto_next(&mut self) {
        if self.library_writes_paused() {
            return;
        }
        let deck = self.active_crate_deck();
        let list = self.crate_for_mut(deck);
        list.auto_next = !list.auto_next;
        let on = list.auto_next;
        self.schedule_library_save();
        self.status = if on {
            say::MessageCrateAutoNextOnItsNext {
                crate_name: if deck == 0 { "A" } else { "B" },
                deck: deck_text(deck),
            }
            .say()
        } else {
            say::MessageCrateAutoNextOff {
                crate_name: if deck == 0 { "A" } else { "B" },
            }
            .say()
        };
    }

    fn save_crate(&mut self) {
        self.sync_crates_into_library();
        self.rebuild_library_cache();
        self.schedule_library_save();
    }

    // Preloads must publish paused, even if the UI is delayed by a slow frame.
    fn load_track_internal(&mut self, deck: usize, path: PathBuf) -> Option<u64> {
        self.request_external_track(deck, DeckLoad::background(path))
    }

    /// Returns the accepted load's id, or `None` with the reason in the status line.
    fn request_external_track(&mut self, deck: usize, mut load: DeckLoad) -> Option<u64> {
        let deck = deck.min(1);
        let label = load.path.display().to_string();
        load.artist = self.resolve_artist_for_path(deck, &load.path);
        match self.request_deck_load(deck, load) {
            Ok(request) => {
                self.status = say::MessageLoadingOn {
                    name: &label,
                    deck: deck_text(deck),
                }
                .say();
                Some(request)
            }
            Err(error) => {
                self.status = say::MessageCouldNotLoadThatFile {
                    error: reason(&error),
                }
                .say();
                None
            }
        }
    }

    pub fn rescan_midi(&mut self) {
        self.midi.rescan();
        self.status = Text::from(self.midi.status().to_owned());
        self.log_missing_midi_input();
    }

    fn perform_midi_action(&mut self, action: MidiAction, tx: &mut Tx) {
        match action {
            MidiAction::PlayPause => self.toggle_play(0),
            MidiAction::DeckPlayPause(deck) => self.toggle_play(deck.min(1)),
            MidiAction::DeckCue(deck) => self.jump_to_cue(deck.min(1)),
            MidiAction::DeckARewind => self.trigger_backspin(0),
            MidiAction::DeckBRewind => self.trigger_backspin(1),
            MidiAction::ToggleRecord => self.toggle_recording(),
            MidiAction::AddMarker => self.add_recording_marker(),
            MidiAction::TapTempo => self.tap_tempo(),
            MidiAction::TriggerPad(slot) if slot < PAD_COUNT => self.trigger_sample(slot),
            MidiAction::TriggerPad(_) => {}
            MidiAction::CycleFilterMode => self.toggle_filter_mode(),
            MidiAction::CratePrev => self.crate_step(-1, tx),
            MidiAction::CrateNext => self.crate_step(1, tx),
            MidiAction::CrateLoadSelected => self.load_crate_selected(),
            MidiAction::CrateToggle => self.toggle_crate(self.active_crate_deck()),
            MidiAction::GlobalStop => self.global_stop(),
            // Momentary: always arrives as `Dispatch::ActionHold`.
            MidiAction::DeckFxHold(_) | MidiAction::MicPtt => {}
            MidiAction::HotCue { deck, slot } if deck < 2 && slot < HOT_CUE_SLOTS as usize => {
                self.trigger_hot_cue(deck, slot);
            }
            MidiAction::HotCue { .. } => {}
            MidiAction::DeckDvsMode { deck, mode } => self.midi_dvs_mode(deck.min(1), mode),
        }
    }

    /// Stops AutoDJ for an accepted MIDI movement, before its new value is applied. `mapped` is
    /// the parameter the binding targets, if any.
    fn apply_midi_override_for_param(&mut self, mapped: ParamId) {
        if mapped == ParamId::CROSSFADER {
            self.handle_manual_crossfader_touch();
        } else if (self.autodj.config.auto_enabled
            || self.autodj.is_transitioning()
            || self.auto_crossfade.target().is_some())
            && Self::manual_control(mapped)
        {
            self.disengage_manual_override();
        }
    }

    fn handle_midi(&mut self, event: MidiEvent, tx: &mut Tx) -> bool {
        let curve = self.params.get_choice(ParamId::CROSSFADER_CURVE);
        let split = self.params.get_bool(ParamId::CUE_SPLIT_MONO);
        let handled = self.handle_midi_event(event, tx);
        // A mapped control writes these two directly, so save them as the on-screen buttons do.
        if self.params.get_choice(ParamId::CROSSFADER_CURVE) != curve {
            self.remember_crossfader_curve();
        }
        let split_now = self.params.get_bool(ParamId::CUE_SPLIT_MONO);
        if split_now != split {
            self.settings.deck_mixer.split_mono_cue = split_now;
            if let Err(error) = self.save_mixer_choice() {
                self.status = say::StatusSettingsSaveFailed { error }.say();
            }
        }
        handled
    }

    /// Gives each deck the identity of a track that landed on it and reports failed loads, which
    /// leave the deck as it was. Returns true when anything changed.
    pub(crate) fn adopt_deck_loads(&mut self) -> bool {
        let mut changed = false;
        for deck in 0..2 {
            let landed = self.engine.take_landed_deck_load(deck);
            let generation = self.engine.deck_load_generation(deck);
            if landed.is_some() || generation != self.deck_generations[deck] {
                self.deck_generations[deck] = generation;
                self.deck_last_load_error[deck] = None;
                self.params.set_bool(ParamId::DECK_LOOP_ABS[deck], false);
                self.params.set(ParamId::DECK_LOOP_STARTS[deck], 0.0);
                self.params.set(ParamId::DECK_LOOP_ENDS[deck], 0.0);
                self.deck_positions[deck] = self.engine.position_deck_seconds(deck);
                self.deck_visual_playhead[deck].reset(self.deck_positions[deck]);
                self.rebuild_deck_waveform_cache(deck);
                self.live_playhead_seconds[deck]
                    .store(self.deck_positions[deck].to_bits(), Ordering::Relaxed);
                self.last_zoom_position[deck] = self.deck_positions[deck];
                self.live_zoom_wave_rev[deck].bump();
                match landed {
                    Some(landed) => {
                        let request = landed.load.request;
                        // An imported track can have a title that its file does not have.
                        let path = &landed.load.path;
                        let title = self.library.title_for_path(path);
                        let known = path.file_stem().is_some_and(|stem| *stem != *title);
                        self.deck_names[deck] = if known { title } else { landed.summary.name };
                        self.deck_durations[deck] = landed.summary.duration;
                        self.adopt_identity(deck, landed.load);
                        self.ipc_deck_load_landed(deck, request);
                    }
                    // Put on the deck directly rather than loaded from a file.
                    None => {
                        self.deck_names[deck] = self.engine.track_deck_name(deck);
                        self.deck_durations[deck] = self.engine.duration_deck_seconds(deck);
                        if self.deck_names[deck].eq_ignore_ascii_case("SLKTR demo riddim") {
                            self.deck_artists[deck] = "SLKTR".to_owned();
                        }
                        if let Some(path) = self.deck_track_paths[deck].as_deref() {
                            self.publish_deck_analysis(deck, path);
                        }
                    }
                }
                let name = &self.deck_names[deck];
                if !name.is_empty() && name != "No track loaded" {
                    self.status = say::MessageLoaded {
                        deck: deck_text(deck),
                        name,
                        time: format_time(self.deck_durations[deck]),
                    }
                    .say();
                }
                changed = true;
            }
            if let Some((request, error)) = self.engine.take_deck_load_failure(deck) {
                let message = say::MessageCouldNotLoadThatFileOn {
                    deck: deck_text(deck),
                    error: reason(&error),
                }
                .say();
                self.status = message.clone();
                self.deck_last_load_error[deck] = Some(error);
                // The file may be gone. The check runs on its own thread.
                self.start_file_check();
                self.ipc_deck_load_failed(deck, request, message.en());
                changed = true;
            }
            self.ipc_settle_superseded_deck_load(deck);
        }
        changed
    }

    fn adopt_identity(&mut self, deck: usize, load: DeckLoad) {
        let swap_started = Instant::now();
        let DeckLoad {
            request,
            path,
            artist,
            source,
            ..
        } = load;
        self.deck_loaded_request[deck] = request;
        self.deck_track_paths[deck] = Some(path.clone());
        self.deck_artists[deck] = artist;
        self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);

        // The crate may have changed since the request: the path decides, the index is a hint.
        let duration = self.deck_durations[deck];
        let mut crate_marked = false;
        let list = self.crate_for_mut(deck);
        list.loaded = None;
        list.loaded_virtual = None;
        match source {
            DeckLoadSource::File => {}
            DeckLoadSource::CrateEntry(index) => {
                let index = if list.entries.get(index).is_some_and(|e| e.path == path) {
                    Some(index)
                } else {
                    list.entries.iter().position(|entry| entry.path == path)
                };
                if let Some(index) = index {
                    list.selected = index;
                    list.mark_loaded(index, Some(duration));
                    crate_marked = true;
                }
            }
            DeckLoadSource::Imported(id) => {
                if list.virtual_track(&id).is_some_and(|t| t.path == path) {
                    list.mark_loaded_virtual(id);
                    crate_marked = true;
                }
            }
        }
        let duration_changed = self.store_duration(&path, duration);
        // Persist a changed duration on the background library worker without cloning the
        // 52 MB library snapshot on the UI thread, and only move the changed row when sorting by
        // TIME. If the in-place move is not possible, defer the rebuild to the next poll.
        if duration_changed {
            if self
                .persistence
                .send(LibraryJob::SetDuration(path.clone(), duration))
                .is_err()
            {
                self.schedule_library_save();
            }
            if self.library_sort_column == crate::track_meta::LibrarySortColumn::Time
                && !self.update_library_view_after_duration()
            {
                self.library_search_pending = true;
            }
        }
        let _ = crate_marked;
        let job = LibraryJob::Loaded(deck, request, path);
        if let Err(error) = self.persistence.send(job) {
            self.status = Text::from(error);
        }
        let swap_ms = swap_started.elapsed().as_secs_f64() * 1000.0;
        if swap_ms > 16.0 {
            eprintln!(
                "slktr perf: adopt_identity(deck={deck}, req={request}) swap_ms={swap_ms:.1}"
            );
        }
    }

    /// Advances the UI-only CDJ-style title marquees on the poll clock and publishes their
    /// horizontal scroll offset through `Live` bindings. Returns true when the view must be
    /// rebuilt: a title was reset, or it switched between resting (ellipsis) and scrolling.
    fn poll_title_marquees(&mut self, elapsed: f32) -> bool {
        let window_width = self.window_size()[0];
        let headless = rune::is_headless();
        let mut rebuild = false;
        for deck in 0..2 {
            let was_scrolling = self.deck_title_marquees[deck].offset(headless) > 0.0;
            let title = ui::dj_deck::deck_header_title(self, deck);
            let text_width = if self.deck_title_marquees[deck].title() == title.as_str() {
                self.deck_title_marquees[deck].text_width()
            } else {
                ui::dj_deck::measure_title_width(&title)
            };
            let reset = self.deck_title_marquees[deck].sync(
                &title,
                self.deck_generations[deck],
                window_width,
                text_width,
            );
            if reset {
                self.live_deck_title_offset[deck].snap([0.0, 0.0]);
                rebuild = true;
            } else {
                self.deck_title_marquees[deck].advance(elapsed, headless);
            }
            let offset = self.deck_title_marquees[deck].offset(headless);
            rebuild |= was_scrolling != (offset > 0.0);
            let x = if offset > 0.0 { -offset } else { 0.0 };
            self.live_deck_title_offset[deck].set([x, 0.0]);
        }
        rebuild
    }

    /// Everything that reaches the sound or a controller. It runs at [`CONTROL_STEP`] whatever
    /// the frame cap or the window state, so neither adds latency. Returns true when the view has
    /// to be rebuilt.
    fn poll_controls(&mut self, time: f64, tx: &mut Tx) -> bool {
        let elapsed = if self.last_control < 0.0 {
            0.0
        } else {
            (time - self.last_control).max(0.0) as f32
        };
        self.last_control = time;

        let mut changed = self.poll_midi_host();
        self.engine.poll_dvs_bus(&self.settings.dvs);
        let crossfader_before_midi = self.params.get(ParamId::CROSSFADER);
        self.midi.drain_into(&mut self.midi_batch);
        for index in 0..self.midi_batch.len() {
            let event = self.midi_batch[index];
            changed |= self.handle_midi(event, tx);
        }
        let now = Instant::now();
        for deck in 0..2 {
            if let Some((direction, deadline)) = self.pitch_repeat[deck]
                && now >= deadline
            {
                let before = self.param(ParamId::DECK_PITCHES[deck]);
                self.step_pitch(deck, direction);
                changed |= before != self.param(ParamId::DECK_PITCHES[deck]);
                self.pitch_repeat[deck] = Some((direction, now + Duration::from_millis(90)));
            }
        }
        changed |= self
            .auto_crossfade
            .after_midi(&self.params, crossfader_before_midi, elapsed);

        let ended = [
            self.engine.take_deck_ended(0),
            self.engine.take_deck_ended(1),
        ];
        changed |= ended[0] || ended[1];
        for (deck, &deck_ended) in ended.iter().enumerate() {
            if self.autodj.config.auto_enabled
                || self.autodj.is_transitioning()
                || !deck_ended
                || !self.crate_for(deck).auto_next
                || self.params.get_bool(ParamId::DECK_LOOPS[deck])
                || self.params.get_bool(ParamId::DECK_LOOP_ABS[deck])
            {
                continue;
            }
            if self.crate_for(deck).loaded_virtual.is_some() {
                match self.crate_for(deck).active_virtual_neighbor(1) {
                    Some(id) => {
                        self.load_virtual_neighbor_for(deck, id);
                    }
                    None => {
                        self.status = say::MessageAutoNextNoPlayableImportedTrack {
                            deck: deck_text(deck),
                        }
                        .say();
                    }
                }
                changed = true;
                continue;
            }
            if self.crate_for(deck).entries.is_empty() {
                self.status = say::MessageAutoNextCrateIsEmpty {
                    crate_name: if deck == 0 { "A" } else { "B" },
                }
                .say();
            } else {
                let (base, len) = {
                    let list = self.crate_for(deck);
                    (list.loaded.unwrap_or(list.selected), list.entries.len())
                };
                let next = (base + 1) % len;
                self.crate_for_mut(deck).selected = next;
                self.load_crate_index_for(deck, next);
            }
            changed = true;
        }

        changed |= self.adopt_deck_loads();
        changed |= self.mark_playing_tracks();
        self.count_plays();
        for deck in 0..2 {
            let playing = self.engine.is_playing_deck(deck);
            changed |= playing != self.deck_playing[deck];
            self.deck_playing[deck] = playing;
        }
        // Dispatch only after MIDI, load completions and both decks' play states are current.
        let clock = self.engine.rendered_seconds();
        let audio_elapsed = (clock - self.autodj_clock).max(0.0) as f32;
        self.autodj_clock = clock;
        changed |= self.step_autodj(audio_elapsed, ended);
        changed |= self.follow_fading_volume_knob();
        changed
    }

    fn poll(&mut self, time: f64, tx: &mut Tx) -> bool {
        use std::fmt::Write as _;
        // The view step follows the Performance settings. Controls keep their own cadence.
        let reduced = self.settings.performance.reduce_when_minimized && !tx.window_visible();
        let view_ms = if reduced {
            250
        } else {
            match self.settings.performance.waveform_fps_cap.target_fps() {
                Some(30) => 33,
                Some(60) => 16,
                Some(fps) => (1000 / u64::from(fps.max(1))).max(8),
                None => 8,
            }
        };
        tx.wake_after(CONTROL_STEP);
        let library_changed = self.poll_library_io() | self.poll_transfer();
        if self.library_writes_paused() {
            // The audio engine keeps running while the worker owns the on-disk library.
            return library_changed || std::mem::take(&mut self.view_dirty);
        }
        // Before the gate so a wake from an IPC client is answered at once.
        let ipc_changed = self.drain_ipc();
        let controls_changed = self.poll_controls(time, tx);
        self.view_dirty |= controls_changed;
        let view_step = view_ms as f64 / 1000.0;
        let since_view = time - self.last_poll;
        if since_view < view_step - 1.0e-6 {
            tx.wake_after(Duration::from_secs_f64(
                (view_step - since_view).clamp(0.0, view_step),
            ));
            return ipc_changed || library_changed;
        }
        let elapsed = if self.last_poll < 0.0 {
            0.0
        } else {
            since_view as f32
        };
        self.last_poll = time;

        let dvs_changed = self.poll_dvs();
        // The platter marker repaints through its own live revision, so it does not rebuild the view.
        if !(self.settings.performance.pause_hidden_previews && self.settings_open()) {
            self.poll_dvs_platter(elapsed);
        }
        let mut changed =
            std::mem::take(&mut self.view_dirty) || ipc_changed || dvs_changed || library_changed;
        if time - self.last_skin_check >= SKIN_CHECK_SECONDS
            && self.settings_showing(ui::settings::SettingsTab::Appearance)
        {
            self.last_skin_check = time;
            self.report_broken_skins(&config_io::skins_dir());
        }
        changed |= self.poll_assisted_test();
        for flash in &mut self.instant_double_flash {
            if *flash > 0.0 {
                *flash = (*flash - elapsed).max(0.0);
                changed = true;
            }
        }
        let now = Instant::now();
        changed |= self.tooltip.tick(now);
        // MIDI Learn can also be armed from a controller or the CLI, and Settings from anywhere.
        if self.key_mode && (self.learn.active() || self.settings_open()) {
            self.exit_key_mode();
            changed = true;
        }
        // Leaving the tab or closing Settings abandons a half-made key change.
        if !self.key_mode
            && (self.keybind_capture.is_some()
                || self.keybind_conflict.is_some()
                || self.keybind_reset_armed)
            && !self.settings_showing(ui::settings::SettingsTab::Keybinds)
        {
            self.cancel_keybind_capture();
            changed = true;
        }
        if std::mem::take(&mut self.library_focus_pending)
            && self.library_visible
            && !self.library_creating_crate
            && self.modal.is_none()
            && !self.settings_ui.open
        {
            tx.focus("library-search-input", true);
            changed = true;
        }
        if self.library_search_pending {
            self.rebuild_library_cache();
            changed = true;
        }
        changed |= self.poll_recording();
        let recording_shown = self.export_window_open()
            || (self.settings_ui.open
                && self.settings_ui.tab == ui::settings::SettingsTab::Recording);
        changed |= self.poll_mp3_encoder(recording_shown);
        if recording_shown {
            changed |= self.poll_recording_space();
        }

        changed |= self.poll_update_checker();
        let analysis_now = Instant::now();
        // Backups and scans only read, so new tracks are still analyzed while one runs.
        let library_idle = !self.ipc_reload_in_flight();
        let analysis_changed = library_idle && self.poll_analysis(analysis_now);
        changed |= analysis_changed;
        if analysis_changed {
            for deck in 0..2 {
                if self.crate_for(deck).query.is_active() {
                    self.sync_crate_query_selection(deck);
                }
            }
            self.rebuild_library_view_cache();
        }
        // poll() re-arms its 33 ms wake each time, so a pending recount runs once due.
        changed |= self.poll_smart_crate_counts(analysis_now);
        if library_idle {
            changed |= !self.library_worker_busy() && self.poll_relink();
            changed |= self.poll_file_check();
            changed |= self.poll_art();
        }

        changed |= self.poll_folder_import();

        changed |= self.poll_deck_waveform_caches();
        changed |= self.poll_asio_probe();
        changed |= self.poll_asio_checks();
        self.engine.settle_asio_start();

        self.engine.drain_retired_pcm();
        changed |= self.poll_sample_loads();
        changed |= self.poll_device_scan();

        if let Some((failure, selection)) = self.engine.poll_output() {
            // Preserve the user's wanted audio routing in `self.settings` so hot-plug
            // fallback never overwrites their saved device choice.
            if failure.pauses_transport() {
                self.disengage_manual_override();
                self.output_devices = self.engine.output_devices();
            }
            self.phones_output_devices = self.engine.phones_output_devices();
            self.main_ch34_available = self.engine.main_supports_ch34();
            self.output_status = selection.note;
            self.status = if failure.pauses_transport() {
                say::StatusOutputLost {
                    message: failure.message(),
                    status: &self.output_status,
                }
                .say()
            } else {
                failure.message().into()
            };
            changed = true;
        } else {
            changed |= self.follow_output_devices();
        }

        let latest_mic_state = self.engine.mic_input_state();
        if latest_mic_state != self.mic_input_status && !mic_stage_enabled() {
            self.mic_input_status = latest_mic_state;
            changed = true;
        }
        let preview_deck0 = live_preview_enabled();
        let lost_inputs = if self.source_override {
            [None, None]
        } else {
            self.engine.poll_live_inputs()
        };
        for (deck, failure) in lost_inputs.into_iter().enumerate() {
            if !(preview_deck0 && deck == 0) {
                if let Some(failure) = failure {
                    let deck_name = deck_text(deck);
                    let awaits_return =
                        self.deck_source_live(deck) || self.settings.dvs[deck].mode != DvsMode::Int;
                    self.status = if awaits_return {
                        say::MessageItComesBackWhenYouPlug {
                            deck: &deck_name,
                            failure: reason(&failure),
                        }
                        .say()
                    } else {
                        say::MessageSwitchedToFile {
                            deck: &deck_name,
                            failure: reason(&failure),
                        }
                        .say()
                    };
                    self.deck_input_status[deck] = failure;
                    changed = true;
                } else {
                    let was_down = self.deck_input_status[deck].is_failure();
                    changed |= self
                        .engine
                        .refresh_input_state(deck, &mut self.deck_input_status[deck]);
                    let awaits_return =
                        self.deck_source_live(deck) || self.settings.dvs[deck].mode != DvsMode::Int;
                    if was_down
                        && awaits_return
                        && let Some(device) = self.deck_input_status[deck].device()
                    {
                        self.status = say::MessageInputIsBack {
                            deck: deck_text(deck),
                            device: &device,
                        }
                        .say();
                    }
                }
                changed |= self.follow_deck_source(deck);
                let live = self.deck_source_live(deck);
                let live_on = self.deck_live_is_on(deck);
                let (underruns, overruns) = self.engine.deck_input_stats(deck);
                if underruns != self.deck_input_underruns[deck]
                    || overruns != self.deck_input_overruns[deck]
                {
                    self.deck_input_underruns[deck] = underruns;
                    self.deck_input_overruns[deck] = overruns;
                    let text = &mut self.live_text_buffer;
                    text.clear();
                    write!(text, "UR {underruns} · OR {overruns}").ok();
                    self.live_input_stats[deck].set(text.as_str());
                    changed = true;
                }
                let (peak_l, peak_r, clipped) = self.engine.deck_input_meter(deck);
                let (peak_l, peak_r) = if live_on {
                    (peak_l, peak_r)
                } else {
                    (0.0, 0.0)
                };
                for (channel, peak) in [peak_l, peak_r].into_iter().enumerate() {
                    let held = live_input_meter_decay(
                        self.live_input_meter_hold[deck][channel],
                        peak,
                        elapsed,
                    );
                    self.live_input_meter_hold[deck][channel] = held;
                    self.live_input_meters[deck][channel].set(held);
                    let peak_in = if peak.is_finite() {
                        peak.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let peak_held = decay_meter_dt(
                        self.live_input_peak_hold[deck][channel],
                        peak_in,
                        0.90,
                        elapsed,
                    )
                    .clamp(0.0, 1.0);
                    self.live_input_peak_hold[deck][channel] = peak_held;
                    self.live_input_segments[deck][channel].update(held, peak_held);
                }
                let clipped = live_on && clipped;
                if clipped != self.live_input_clip[deck] {
                    self.live_input_clip[deck] = clipped;
                    changed = true;
                }
                if live_on {
                    self.engine
                        .deck_input_waveform(deck, &mut self.live_input_waveform[deck]);
                    if let Ok(mut shared) = self.live_input_waveform_shared[deck].lock() {
                        *shared = self.live_input_waveform[deck];
                    }
                    self.live_input_wave_rev[deck].bump();
                } else {
                    if self.live_preset_save_armed[deck] {
                        self.live_preset_save_armed[deck] = false;
                        changed = true;
                    }
                    if self.live_input_waveform[deck]
                        .iter()
                        .any(|&peak| peak != 0.0)
                    {
                        self.live_input_waveform[deck].fill(0.0);
                        if let Ok(mut shared) = self.live_input_waveform_shared[deck].lock() {
                            shared.fill(0.0);
                        }
                        self.live_input_wave_rev[deck].bump();
                    }
                }
                let info_text = live_input_info_text(
                    self.settings.locale,
                    live,
                    if live {
                        self.engine.deck_input_stream_info(deck)
                    } else {
                        None
                    },
                    self.live_buf_ms[deck],
                    self.live_width_pct[deck],
                );
                if self.live_input_info[deck].set(info_text) {
                    changed = true;
                }
            }
            let backspinning = self.engine.is_backspinning(deck);
            if backspinning != self.deck_backspinning[deck] {
                self.deck_backspinning[deck] = backspinning;
                changed = true;
            }
        }

        let clock = self.clock_frame();
        for (deck, bpm) in clock.deck_bpm.into_iter().enumerate() {
            let text = &mut self.live_text_buffer;
            text.clear();
            if bpm.is_finite() && bpm > 0.0 {
                write!(text, "{bpm:.1} BPM").ok();
            } else {
                text.push_str("— BPM");
            }
            let label = &self.live_clock_bpm[deck];
            if label.get().as_ref() != text.as_str() {
                label.set(text.as_str());
            }
        }
        self.live_beat_phase.set(if clock.available {
            clock.master_beat_phase.clamp(0.0, 1.0)
        } else {
            0.0
        });
        self.live_downbeat_pulse.set(downbeat_pulse_opacity(
            clock.available,
            clock.master_bar_phase,
        ));
        for deck in 0..2 {
            self.live_deck_beat_phase[deck].set(if clock.deck_phase_available[deck] {
                clock.deck_beat_phase[deck].clamp(0.0, 1.0)
            } else {
                0.0
            });
            self.live_deck_downbeat_pulse[deck].set(deck_pulse_opacity(
                clock.deck_phase_available[deck],
                clock.deck_beat_phase[deck],
                clock.deck_bar_phase[deck],
            ));
        }
        let autodj_pulse = {
            let source = if self.engine.is_playing_deck(0) && !self.engine.is_playing_deck(1) {
                0
            } else if self.engine.is_playing_deck(1) && !self.engine.is_playing_deck(0) {
                1
            } else {
                usize::from(self.params.get(ParamId::CROSSFADER) >= 0.0)
            };
            if clock.deck_phase_available[source] {
                let phase = clock.deck_beat_phase[source].clamp(0.0, 1.0);
                0.38 + 0.62 * (1.0 - phase).powf(1.6)
            } else {
                (0.42 + 0.58 * (time * std::f64::consts::TAU * 1.5).sin().abs()) as f32
            }
        };
        self.live_autodj_pulse.set(autodj_pulse);
        let live_pulse =
            ui::dvs_transport::play_pulse_opacity_for(time as f32, rune::is_headless());
        self.live_pulse.set(live_pulse);
        if clock.phase_locked != self.last_phase_locked {
            self.last_phase_locked = clock.phase_locked;
            changed = true;
        }
        if clock.active_master != self.last_active_master {
            self.last_active_master = clock.active_master;
            changed = true;
        }
        for deck in 0..2 {
            let reference = self.crate_reference_for(deck);
            if reference != self.last_crate_references[deck] {
                self.last_crate_references[deck] = reference;
                if self.crate_for(deck).query.is_active() {
                    self.sync_crate_query_selection(deck);
                }
                changed = true;
            }
        }

        let mut block = self.staged_meters.unwrap_or_else(|| self.engine.meters());
        if self.params.isolator_mode() == IsolatorMode::Standard {
            // LOW is one band on screen, so its meter shows bands 0 and 1 together.
            block.bands[1] = block.low[0];
            block.bands_b[1] = block.low[1];
        }
        for (index, value) in block.bands.into_iter().enumerate() {
            self.meter_hold[index] = decay_meter_dt(self.meter_hold[index], value, 0.82, elapsed);
            self.live_meters[index].set(self.meter_hold[index] * 200.0);
            let level = meter_px(self.meter_hold[index]) / 96.0;
            self.live_band_segments[0][index].update(level, level);
        }
        for (index, value) in block.bands_b.into_iter().enumerate() {
            self.meter_hold_b[index] =
                decay_meter_dt(self.meter_hold_b[index], value, 0.82, elapsed);
            self.live_meters_b[index].set(self.meter_hold_b[index] * 200.0);
            let level = meter_px(self.meter_hold_b[index]) / 96.0;
            self.live_band_segments[1][index].update(level, level);
        }
        for (index, value) in block.pads.into_iter().enumerate() {
            self.pad_meter_hold[index] =
                decay_meter_dt(self.pad_meter_hold[index], value, 0.85, elapsed);
            self.live_pad_meters[index].set(self.pad_meter_hold[index].clamp(0.0, 1.0));
        }
        let cue_active = self.engine.sampler_cue_active();
        if cue_active != self.pad_cue_active {
            self.pad_cue_active = cue_active;
            changed = true;
        }
        let loop_mask = self.engine.sampler_loop_mask();
        if loop_mask != self.pad_loop_mask {
            self.pad_loop_mask = loop_mask;
            changed = true;
        }
        if let Some(playhead) = self.engine.sampler_playhead() {
            self.live_pad_playhead.set(playhead);
            if !self.pad_playhead_visible {
                self.pad_playhead_visible = true;
                changed = true;
            }
        } else if self.pad_playhead_visible {
            self.pad_playhead_visible = false;
            changed = true;
        }
        self.siren_meter_hold = decay_meter_dt(self.siren_meter_hold, block.siren, 0.85, elapsed);
        let siren_level = meter_px(self.siren_meter_hold) / 96.0;
        self.live_siren.update(siren_level, siren_level);

        self.peak_hold_l = decay_meter_dt(self.peak_hold_l, block.peak_l, 0.82, elapsed);
        self.peak_hold_r = decay_meter_dt(self.peak_hold_r, block.peak_r, 0.82, elapsed);
        self.rms_hold_l = decay_meter_dt(self.rms_hold_l, block.rms_l, 0.9, elapsed);
        self.rms_hold_r = decay_meter_dt(self.rms_hold_r, block.rms_r, 0.9, elapsed);
        self.live_peak_l.set(meter_px(self.peak_hold_l));
        self.live_peak_r.set(meter_px(self.peak_hold_r));
        self.live_rms_l.set(meter_px(self.rms_hold_l));
        self.live_rms_r.set(meter_px(self.rms_hold_r));
        let master_l = meter_px(self.rms_hold_l) / 96.0;
        let master_r = meter_px(self.rms_hold_r) / 96.0;
        self.live_record_level[0].set(master_l);
        self.live_record_level[1].set(master_r);
        self.live_master_segments[0].update(master_l, meter_px(self.peak_hold_l) / 96.0);
        self.live_master_segments[1].update(master_r, meter_px(self.peak_hold_r) / 96.0);

        self.echo_return_hold =
            decay_meter_dt(self.echo_return_hold, block.echo_return, 0.82, elapsed);
        self.reverb_return_hold =
            decay_meter_dt(self.reverb_return_hold, block.reverb_return, 0.82, elapsed);
        let echo_level = meter_px(self.echo_return_hold) / 96.0;
        let reverb_level = meter_px(self.reverb_return_hold) / 96.0;
        self.live_echo_return.set(echo_level);
        self.live_reverb_return.set(reverb_level);
        self.live_echo_return_segment.update(echo_level, echo_level);
        self.live_reverb_return_segment
            .update(reverb_level, reverb_level);

        self.mic_peak_hold = decay_meter_dt(self.mic_peak_hold, block.mic_peak, 0.82, elapsed);
        if block.mic_peak >= 0.99 {
            self.mic_clip_hold = true;
        }
        self.mic_rms_hold = decay_meter_dt(self.mic_rms_hold, block.mic_rms, 0.9, elapsed);
        let mic_rms_level = meter_px(self.mic_rms_hold) / 96.0;
        let mic_peak_level = meter_px(self.mic_peak_hold) / 96.0;
        self.live_mic_segment.update(mic_rms_level, mic_peak_level);

        self.talkover_duck_hold_db = decay_meter_dt(
            self.talkover_duck_hold_db,
            block.talkover_duck_db,
            0.85,
            elapsed,
        );
        let duck_tenths = (self.talkover_duck_hold_db * 10.0).round() as i32;
        if duck_tenths != self.last_talkover_tenths {
            self.last_talkover_tenths = duck_tenths;
            let text = &mut self.live_text_buffer;
            text.clear();
            if duck_tenths >= 3 {
                write!(text, "-{:.1} dB", self.talkover_duck_hold_db).ok();
            }
            self.live_talkover_duck.set(text.as_str());
        }

        self.gr_hold = decay_meter_dt(self.gr_hold, block.gain_reduction_db, 0.85, elapsed);
        let gr_level = (self.gr_hold / 24.0).clamp(0.0, 1.0);
        self.live_gr_segment.update(gr_level, gr_level);
        // Each 0.6 dB step lights one symmetric pair on the compact Master.
        for (index, cell) in self.live_gr_cells.iter().enumerate() {
            let lit = if self.gr_hold >= 0.05 && self.gr_hold > index as f32 * 0.6 {
                1.0
            } else {
                0.0
            };
            if cell.get() != lit {
                cell.set(lit);
            }
        }
        self.limiter_gr_hold = decay_meter_dt(
            self.limiter_gr_hold,
            block.limiter_gain_reduction_db,
            0.85,
            elapsed,
        );
        // The first cell lights from 0.1 dB so that any limiting shows.
        for (index, cell) in self.live_limiter_cells.iter().enumerate() {
            let lit = if self.limiter_gr_hold > (index as f32).max(0.1) {
                1.0
            } else {
                0.0
            };
            if cell.get() != lit {
                cell.set(lit);
            }
        }
        let gr_tenths = (block.gain_reduction_db * 10.0).round() as i32;
        if gr_tenths != self.last_gr_tenths {
            self.last_gr_tenths = gr_tenths;
            let text = &mut self.live_text_buffer;
            text.clear();
            write!(text, "GR {:.1} dB", block.gain_reduction_db).ok();
            self.live_gr.set(text.as_str());
        }

        let mut clip_changed = false;
        for (ch, hit) in [block.clipped_l, block.clipped_r].into_iter().enumerate() {
            if hit && !self.clip_hold_lr[ch] {
                self.clip_hold_lr[ch] = true;
                self.clip_until_lr[ch] = time + 2.0;
                clip_changed = true;
            }
            if self.clip_hold_lr[ch] && time >= self.clip_until_lr[ch] {
                self.clip_hold_lr[ch] = false;
                clip_changed = true;
            }
        }
        if (block.clipped || self.clip_hold_lr[0] || self.clip_hold_lr[1]) && !self.clip_hold {
            self.clip_hold = true;
            self.clip_until = time + 2.0;
            clip_changed = true;
        }
        if self.clip_hold
            && !self.clip_hold_lr[0]
            && !self.clip_hold_lr[1]
            && time >= self.clip_until
        {
            self.clip_hold = false;
            clip_changed = true;
        }
        if clip_changed {
            changed = true;
        }

        for deck in 0..2 {
            let position = self.engine.position_deck_seconds(deck);
            let duration = self.engine.duration_deck_seconds(deck);
            let snapshot = self.engine.deck_transport_snapshot(deck);
            let visual_position = self.deck_visual_playhead[deck].update(
                time,
                snapshot,
                self.engine.track_deck_sample_rate(deck),
                duration,
            );
            self.deck_positions[deck] = position;
            self.deck_durations[deck] = duration;
            self.live_playhead_seconds[deck].store(visual_position.to_bits(), Ordering::Relaxed);
            if (visual_position - self.last_zoom_position[deck]).abs() > 1.0e-5 {
                self.last_zoom_position[deck] = visual_position;
                self.live_zoom_wave_rev[deck].bump();
            }
            let progress = if duration > 0.0 {
                (position / duration).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            self.live_progress[deck].set(progress);
            let elapsed_sec = position.max(0.0).floor() as i64;
            if elapsed_sec != self.last_elapsed_secs[deck] {
                self.last_elapsed_secs[deck] = elapsed_sec;
                let text = &mut self.live_text_buffer;
                text.clear();
                write_time(text, position);
                self.live_elapsed[deck].set(text.as_str());
            }
            let remaining = (duration - position).max(0.0);
            let remaining_sec = remaining.floor() as i64;
            if remaining_sec != self.last_remaining_secs[deck] {
                self.last_remaining_secs[deck] = remaining_sec;
                let text = &mut self.live_text_buffer;
                text.clear();
                text.push('-');
                write_time(text, remaining);
                self.live_remaining[deck].set(text.as_str());
            }
            let elapsed_tenths = (position.max(0.0) * 10.0).floor() as i64;
            let remaining_tenths = (remaining * 10.0).floor() as i64;
            let elapsed_dirty = elapsed_tenths != self.last_elapsed_tenths[deck];
            let remaining_dirty = remaining_tenths != self.last_remaining_tenths[deck];
            if elapsed_dirty {
                self.last_elapsed_tenths[deck] = elapsed_tenths;
                let text = &mut self.live_text_buffer;
                text.clear();
                write_time_tenths(text, position);
                self.live_elapsed_tenths[deck].set(text.as_str());
            }
            if remaining_dirty {
                self.last_remaining_tenths[deck] = remaining_tenths;
                let text = &mut self.live_text_buffer;
                text.clear();
                text.push('-');
                write_time_tenths(text, remaining);
                self.live_remaining_tenths[deck].set(text.as_str());
            }

            let playing = self.deck_playing[deck];
            let looping = self.params.get_bool(ParamId::DECK_LOOPS[deck])
                || self.params.get_bool(ParamId::DECK_LOOP_ABS[deck]);
            let threshold = (duration * 0.2).min(30.0);
            let warning =
                playing && !looping && duration > 0.0 && (duration - position) < threshold;
            if warning != self.deck_time_warning[deck] {
                self.deck_time_warning[deck] = warning;
                changed = true;
            }
            let pulse = if warning {
                (0.55 + 0.45 * (time * std::f64::consts::TAU * 1.2).sin().abs()) as f32
            } else {
                1.0
            };
            self.live_time_warning[deck].set(pulse);
        }
        // Keep continuous control visuals (crossfader, isolators) live even when AutoDJ only
        // moves parameters and the structural view rebuild flag stays false.
        self.publish_live_controls();
        changed |= self.poll_title_marquees(elapsed);
        if changed {
            return true;
        }

        tx.live_only();
        false
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.finish_library_save();
    }
}

/// A peak-hold meter: fall by `decay` toward zero, but never below the current sample.
pub(crate) fn decay_meter(hold: f32, value: f32, decay: f32) -> f32 {
    (hold * decay).max(value)
}

/// [`decay_meter`] over `elapsed` seconds. `decay` is the factor per 1/30 s, so meters fall at
/// the same speed at any poll rate.
pub(crate) fn decay_meter_dt(hold: f32, value: f32, decay: f32, elapsed: f32) -> f32 {
    decay_meter(hold, value, decay.powf((elapsed * 30.0).clamp(0.0, 4.0)))
}

pub fn format_time(seconds: f64) -> String {
    let mut text = String::with_capacity(8);
    write_time(&mut text, seconds);
    text
}

fn write_time(out: &mut String, seconds: f64) {
    use std::fmt::Write as _;
    let seconds = seconds.max(0.0);
    let minutes = (seconds / 60.0).floor();
    let remainder = seconds - minutes * 60.0;
    write!(out, "{minutes:.0}:{remainder:02.0}").ok();
}

fn write_time_tenths(out: &mut String, seconds: f64) {
    use std::fmt::Write as _;
    let total_tenths = if seconds.is_finite() {
        (seconds.max(0.0) * 10.0).floor() as u64
    } else {
        0
    };
    let mins = total_tenths / 600;
    let secs = (total_tenths % 600) / 10;
    let tenths = total_tenths % 10;
    write!(out, "{mins:02}:{secs:02}.{tenths}").ok();
}

pub fn deck_label(deck: usize) -> &'static str {
    if deck == 0 { "Deck A" } else { "Deck B" }
}

/// The deck's name inside a sentence, in every language.
pub fn deck_text(deck: usize) -> Text {
    if deck == 0 {
        TextKey::DeckNamedA
    } else {
        TextKey::DeckNamedB
    }
    .into()
}

fn phones_text(output: &preset::PhonesOutput) -> Text {
    match output {
        preset::PhonesOutput::Off => TextKey::StatusPhonesOffCaps.into(),
        preset::PhonesOutput::MainCh34 => TextKey::StatusPhonesMainCaps.into(),
        device => device.label().into(),
    }
}

fn crate_sort_description(sort: CrateSort) -> TextKey {
    match sort {
        CrateSort::CrateOrder => TextKey::StatusCrateOrder,
        CrateSort::BpmAscending => TextKey::StatusBpmAscending,
        CrateSort::BpmDescending => TextKey::StatusBpmDescending,
        CrateSort::KeyCamelot => TextKey::StatusCamelotOrder,
    }
}

/// Picks the reference deck for crate highlights/filters. An elected master always wins;
/// otherwise dual-deck mode uses the opposite crate deck and single-deck falls back to Deck A.
fn crate_reference_deck(layout: LayoutMode, active_master: u8, crate_deck: usize) -> usize {
    match active_master {
        0 => 0,
        1 => 1,
        _ if layout == LayoutMode::SingleDeck => 0,
        _ => 1 - crate_deck.min(1),
    }
}

/// One folder waiting for, or being read by, a deck's scan worker.
struct FolderScan {
    path: PathBuf,
    /// The custom crate the folder was dropped on; its tracks join that crate too.
    user_crate: Option<String>,
}

/// Dropped files that exist, without duplicates, and how many could not be found.
fn present_files(audio: Vec<PathBuf>) -> (Vec<PathBuf>, usize) {
    let mut seen = HashSet::new();
    let (mut files, missing): (Vec<_>, Vec<_>) = audio.into_iter().partition(|path| path.is_file());
    files.retain(|path| seen.insert(path_cache_key(path)));
    (files, missing.len())
}

/// A persisted crate row belongs to the previous session; the deck starts on the generated
/// demo, so clear the LOADED marker until this session loads a track.
fn clear_session_crate_markers(crate_a: &mut CrateList, crate_b: &mut CrateList) {
    crate_a.loaded = None;
    crate_b.loaded = None;
}

/// Brightness for the downbeat pulse dot in the phase-lock indicator. Keeps a visible resting
/// level and flashes over the first ~18% of each master bar.
fn downbeat_pulse_opacity(available: bool, master_bar_phase: f32) -> f32 {
    if !available {
        return 0.35;
    }
    let bar_phase = master_bar_phase.clamp(0.0, 1.0);
    let flash = if bar_phase < 0.18 {
        1.0 - bar_phase / 0.18
    } else {
        0.0
    };
    0.35 + 0.65 * flash
}

/// Brightness for a DJ-mode deck BPM pulse indicator, flashing every beat with extra downbeat lift.
fn deck_pulse_opacity(available: bool, beat_phase: f32, bar_phase: f32) -> f32 {
    if !available {
        return 0.25;
    }
    let beat = beat_phase.clamp(0.0, 1.0);
    let beat_flash = if beat < 0.22 { 1.0 - beat / 0.22 } else { 0.0 };
    let bar = bar_phase.clamp(0.0, 1.0);
    let downbeat_lift = if bar < 0.18 { 0.30 } else { 0.0 };
    (0.28 + 0.44 * beat_flash + downbeat_lift).clamp(0.25, 1.0)
}

fn format_analysis_status(
    locale: Locale,
    bulk: Option<&BulkAnalysisJob>,
    pending: usize,
    worker_pending: usize,
    worker_busy: bool,
) -> String {
    if let Some(job) = bulk {
        if !job.collector_done {
            return say::StatusQueuedCaps {
                key: job.total_hint,
            }
            .with(locale);
        }
        if job.total > 0 {
            return say::StatusAnalyzingCaps {
                done: job.completed,
                total: job.total,
            }
            .with(locale);
        }
    }
    if pending == 0 {
        return String::new();
    }
    if worker_busy {
        say::StatusAnalyzingCaps {
            done: worker_pending,
            total: pending,
        }
        .with(locale)
    } else {
        say::StatusQueuedCaps { key: pending }.with(locale)
    }
}

fn candidate_needs_analysis(
    cache: &TrackAnalysisCache,
    path: &Path,
    fingerprint: FileFingerprint,
) -> bool {
    match cache.get(path) {
        Some(analysis) => !cache.is_current(path, fingerprint) || analysis.needs_analysis(),
        None => true,
    }
}

/// File-only cue and hot-cue controls are unavailable only while a deck is LIVE, loading, or
/// has no loaded file-backed track. Normal FILE playback keeps them interactive.
fn file_controls_available(
    live: bool,
    loading: bool,
    duration_seconds: f64,
    file_backed: bool,
) -> bool {
    !live && !loading && duration_seconds > 0.0 && file_backed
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

fn reset_live_input_counters(underruns: &mut u64, overruns: &mut u64, clip: &mut bool) {
    *underruns = 0;
    *overruns = 0;
    *clip = false;
}

/// Small tolerance used when matching live BUF/HPF/WIDTH values against preset slots.
const LIVE_PRESET_MATCH_EPSILON: f32 = 0.05;
/// Flat control defaults restored by LIVE RESET (GAIN +0.0 dB, HPF OFF, WIDTH 100%, BUF 25 ms).
const LIVE_FLAT_GAIN_DB: f32 = 0.0;
const LIVE_FLAT_BUF_MS: f32 = 25.0;
const LIVE_FLAT_HPF_HZ: f32 = 0.0;
const LIVE_FLAT_WIDTH_PCT: f32 = 100.0;

fn sanitize_live_buf_ms(ms: f32) -> f32 {
    if ms.is_finite() {
        ms.clamp(MIN_LIVE_BUFFER_MS, MAX_LIVE_BUFFER_MS)
    } else {
        DEFAULT_LIVE_BUFFER_MS
    }
}

fn sanitize_live_hpf_hz(hz: f32) -> f32 {
    if !hz.is_finite() || hz <= 0.0 {
        0.0
    } else {
        hz.clamp(MIN_LIVE_HPF_HZ, MAX_LIVE_HPF_HZ)
    }
}

fn sanitize_live_width_pct(pct: f32) -> f32 {
    if pct.is_finite() {
        pct.clamp(0.0, 100.0)
    } else {
        DEFAULT_LIVE_WIDTH_PCT
    }
}

/// Compact HPF readout: "OFF" for 0, otherwise rounded Hz such as "35 Hz".
pub(crate) fn live_hpf_text(hz: f32) -> String {
    let hz = sanitize_live_hpf_hz(hz);
    if hz <= 0.0 {
        "OFF".to_owned()
    } else {
        format!("{hz:.0} Hz")
    }
}

/// Compact value summary shared by preset sublines and status messages.
pub(crate) fn live_preset_values_text(
    buf_ms: f32,
    hpf_hz: f32,
    width_pct: f32,
    riaa: bool,
) -> String {
    format!(
        "{:.0} ms · {} · {:.0}%{}",
        sanitize_live_buf_ms(buf_ms),
        live_hpf_text(hpf_hz),
        sanitize_live_width_pct(width_pct),
        if riaa { " · RIAA" } else { "" }
    )
}

/// Index of the preset slot matching the current live values, if any.
fn live_preset_match(
    presets: &[LiveInputPreset; 4],
    buf_ms: f32,
    hpf_hz: f32,
    width_pct: f32,
    riaa: bool,
) -> Option<usize> {
    presets.iter().position(|preset| {
        (buf_ms - preset.buf_ms).abs() <= LIVE_PRESET_MATCH_EPSILON
            && (hpf_hz - preset.hpf_hz).abs() <= LIVE_PRESET_MATCH_EPSILON
            && (width_pct - preset.width_pct).abs() <= LIVE_PRESET_MATCH_EPSILON
            && riaa == preset.riaa
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum LivePresetPress {
    Recalled(LiveInputPreset),
    Stored(LiveInputPreset),
}

/// Applies one quick-preset pad click. While SAVE is armed the current BUF/HPF/WIDTH values
/// overwrite the slot (keeping its label), the arm flag clears and the slot becomes active;
/// otherwise the stored values are returned for recall.
fn press_live_preset_state(
    presets: &mut [LiveInputPreset; 4],
    active: &mut Option<usize>,
    save_armed: &mut bool,
    slot: usize,
    current: (f32, f32, f32, bool),
) -> Option<LivePresetPress> {
    let preset = presets.get_mut(slot)?;
    if *save_armed {
        let (buf_ms, hpf_hz, width_pct, riaa) = current;
        preset.buf_ms = sanitize_live_buf_ms(buf_ms);
        preset.hpf_hz = sanitize_live_hpf_hz(hpf_hz);
        preset.width_pct = sanitize_live_width_pct(width_pct);
        preset.riaa = riaa;
        *save_armed = false;
        *active = Some(slot);
        Some(LivePresetPress::Stored(*preset))
    } else {
        *active = Some(slot);
        Some(LivePresetPress::Recalled(*preset))
    }
}

/// True when all four LIVE deck knobs are already at their flat defaults.
fn live_knobs_are_flat(gain_db: f32, buf_ms: f32, hpf_hz: f32, width_pct: f32) -> bool {
    (gain_db - LIVE_FLAT_GAIN_DB).abs() <= LIVE_PRESET_MATCH_EPSILON
        && (buf_ms - LIVE_FLAT_BUF_MS).abs() <= LIVE_PRESET_MATCH_EPSILON
        && (hpf_hz - LIVE_FLAT_HPF_HZ).abs() <= LIVE_PRESET_MATCH_EPSILON
        && (width_pct - LIVE_FLAT_WIDTH_PCT).abs() <= LIVE_PRESET_MATCH_EPSILON
}

/// RESET is disabled only when all live knobs are flat defaults and no preset is selected.
fn live_reset_available_state(
    gain_db: f32,
    buf_ms: f32,
    hpf_hz: f32,
    width_pct: f32,
    riaa: bool,
    active: Option<usize>,
) -> bool {
    active.is_some() || riaa || !live_knobs_are_flat(gain_db, buf_ms, hpf_hz, width_pct)
}

/// Pure RESET transition: restores flat knob defaults and clears the active preset selection.
/// Returns `None` when RESET is already disabled.
#[allow(clippy::type_complexity)]
fn reset_live_controls_state(
    gain_db: f32,
    buf_ms: f32,
    hpf_hz: f32,
    width_pct: f32,
    riaa: bool,
    active: Option<usize>,
) -> Option<(f32, f32, f32, f32, bool, Option<usize>)> {
    live_reset_available_state(gain_db, buf_ms, hpf_hz, width_pct, riaa, active).then_some((
        LIVE_FLAT_GAIN_DB,
        LIVE_FLAT_BUF_MS,
        LIVE_FLAT_HPF_HZ,
        LIVE_FLAT_WIDTH_PCT,
        false,
        None,
    ))
}

/// Toggles quick-preset overwrite arming. FILE decks always disarm.
fn toggle_live_save_armed(armed: &mut bool, live: bool) -> bool {
    if !live {
        *armed = false;
        return false;
    }
    *armed = !*armed;
    *armed
}

/// One poll step of the live-input meter: clamp the raw peak to 0..=1 and apply the same
/// peak-hold decay as the deck meters.
fn live_input_meter_decay(hold: f32, peak: f32, elapsed: f32) -> f32 {
    let peak = if peak.is_finite() {
        peak.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let hold = if hold.is_finite() {
        hold.clamp(0.0, 1.0)
    } else {
        0.0
    };
    decay_meter_dt(hold, peak, 0.82, elapsed).clamp(0.0, 1.0)
}

/// Formats a capture sample rate in kHz without trailing zeroes: 48 -> "48", 44.1 -> "44.1".
fn format_khz(sample_rate: u32) -> String {
    let khz = f64::from(sample_rate) / 1_000.0;
    let rounded = (khz * 1_000.0).round() / 1_000.0;
    if (rounded - rounded.round()).abs() < 1.0e-9 {
        format!("{rounded:.0}")
    } else {
        let text = format!("{rounded:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// Short live-input info line: "48 kHz · STEREO · 25 ms", or "NO INPUT"/"—" when absent.
/// A mono source or 0% stereo width reports MONO; the buffer value is the configured BUF target.
fn live_input_info_text(
    locale: Locale,
    live: bool,
    stream: Option<(u32, u16)>,
    buffer_ms: f32,
    width_pct: f32,
) -> String {
    if !live {
        return "—".to_owned();
    }
    let Some((sample_rate, channels)) = stream else {
        return TextKey::StatusNoInputCaps.text(locale).to_owned();
    };
    let mode = if channels <= 1 || width_pct <= 0.0 {
        TextKey::StatusMonoCaps.text(locale)
    } else {
        TextKey::StatusStereoCaps.text(locale)
    };
    let mut text = format!("{} kHz · {mode}", format_khz(sample_rate));
    if buffer_ms.is_finite() && buffer_ms > 0.0 {
        text.push_str(&format!(" · {:.0} ms", buffer_ms));
    }
    text
}

/// Global Stop for FX a control may have left on without holding it.
fn stop_latched_fx(params: &ParamStore) {
    params.set_bool(ParamId::SIREN_TRIGGER, false);
    params.set_bool(ParamId::SIREN_LATCH, false);
    params.set_bool(ParamId::ECHO_PUNCH, false);
    params.set_bool(ParamId::REVERB_PUNCH, false);
}

#[cfg(test)]
const CLOSE_CAPTURING: &str =
    "A recording is running. SLKTR stops it, keeps it and offers it at the next start.";
#[cfg(test)]
const CLOSE_UNSAVED: &str =
    "A recording is not saved. SLKTR keeps it and offers it at the next start.";
#[cfg(test)]
const CLOSE_EXPORTING: &str = "An export is running. Closing cancels it. SLKTR keeps the original recording and offers it at the next start.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseRecordingState {
    Idle,
    Capturing,
    Unsaved,
    Exporting,
}

impl CloseRecordingState {
    fn from_ui(recording: &RecordingUi) -> Self {
        match recording {
            RecordingUi::Idle => Self::Idle,
            RecordingUi::Capturing(_) => Self::Capturing,
            RecordingUi::Finishing | RecordingUi::Pending(_) => Self::Unsaved,
            RecordingUi::Exporting(_) => Self::Exporting,
        }
    }
}

/// Lists what would be interrupted by closing. Recording wording is explicit: an active
/// capture is stopped; a take that is not saved stays on disk for the next start.
fn close_activity_reasons_for(
    locale: Locale,
    playing: [bool; 2],
    live: [bool; 2],
    looping_pads: bool,
    recording: CloseRecordingState,
) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    if playing[0] {
        reasons.push(TextKey::ConfirmExitDeckA.text(locale));
    }
    if playing[1] {
        reasons.push(TextKey::ConfirmExitDeckB.text(locale));
    }
    if live[0] {
        reasons.push(TextKey::ConfirmExitLiveA.text(locale));
    }
    if live[1] {
        reasons.push(TextKey::ConfirmExitLiveB.text(locale));
    }
    if looping_pads {
        reasons.push(TextKey::ConfirmExitSampler.text(locale));
    }
    match recording {
        CloseRecordingState::Idle => {}
        CloseRecordingState::Capturing => {
            reasons.push(TextKey::ConfirmExitCapturing.text(locale));
        }
        CloseRecordingState::Unsaved => {
            reasons.push(TextKey::ConfirmExitUnsaved.text(locale));
        }
        CloseRecordingState::Exporting => {
            reasons.push(TextKey::ConfirmExitExporting.text(locale));
        }
    }
    reasons
}

/// Clean status line or interrupted-activity lines for the custom exit confirm modal.
pub(crate) fn exit_confirm_detail(locale: Locale, reasons: &[&'static str]) -> String {
    if reasons.is_empty() {
        TextKey::ConfirmExitClean.text(locale).to_owned()
    } else {
        reasons.join("\n")
    }
}

/// The name the MIDI menu shows after a mapping file is loaded. Saved files all carry the same
/// profile name, so an imported one goes by its file name.
fn mapping_preset_name(mapping: &MappingTable, imported: Option<&Path>) -> String {
    let saved_form = |table: &MappingTable| serde_json::to_value(table.to_profile("")).ok();
    if saved_form(mapping) == saved_form(&MappingTable::builtin()) {
        return "8-Fader Console".to_owned();
    }
    imported
        .and_then(Path::file_stem)
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .unwrap_or("Custom")
        .to_owned()
}

/// The registry's name for a typed character.
fn char_code(character: char) -> Option<KeyCode> {
    let wanted = character.to_ascii_uppercase();
    KeyCode::ALL
        .iter()
        .copied()
        .find(|code| code.name().chars().eq([wanted]))
}

const FUNCTION_KEYS: [KeyCode; 12] = [
    KeyCode::F1,
    KeyCode::F2,
    KeyCode::F3,
    KeyCode::F4,
    KeyCode::F5,
    KeyCode::F6,
    KeyCode::F7,
    KeyCode::F8,
    KeyCode::F9,
    KeyCode::F10,
    KeyCode::F11,
    KeyCode::F12,
];

/// A Rune key event as a registry chord. `base` is the character the key types without
/// modifiers ([`Tx::key_base`]), which names Shift+1 as `1` rather than `!`. Cmd counts as Ctrl.
pub(crate) fn key_chord(event: &KeyEvent, base: Option<char>) -> Option<KeyChord> {
    let mods = event.mods;
    if mods.logo {
        return None;
    }
    let typed = |character: char| {
        if character == ' ' {
            return Some(KeyCode::Space);
        }
        let base = base.and_then(char_code);
        match char_code(character) {
            Some(code) if character.is_ascii_alphabetic() => Some(code),
            code if mods.shift => base.or(code),
            code => code.or(base),
        }
    };
    let code = match &event.key {
        Key::Text(text) => {
            let mut characters = text.chars();
            let first = characters.next()?;
            if characters.next().is_some() {
                return None;
            }
            typed(first)?
        }
        Key::Command(character) => typed(*character)?,
        Key::Function(number) => *FUNCTION_KEYS.get(usize::from(*number).checked_sub(1)?)?,
        Key::Enter => KeyCode::Enter,
        Key::Escape => KeyCode::Escape,
        Key::Backspace => KeyCode::Backspace,
        Key::Delete => KeyCode::Delete,
        Key::Tab => KeyCode::Tab,
        Key::Up => KeyCode::Up,
        Key::Down => KeyCode::Down,
        Key::Left => KeyCode::Left,
        Key::Right => KeyCode::Right,
        Key::Home => KeyCode::Home,
        Key::End => KeyCode::End,
        Key::PageUp => KeyCode::PageUp,
        Key::PageDown => KeyCode::PageDown,
        _ => return None,
    };
    Some(KeyChord {
        code,
        ctrl: mods.ctrl || mods.cmd,
        shift: mods.shift,
        alt: mods.alt,
    })
}

/// The other direction of [`key_chord`], to check that every bindable key can be pressed.
#[cfg(test)]
fn rune_key(code: KeyCode) -> Key {
    if let Some(index) = FUNCTION_KEYS.iter().position(|&key| key == code) {
        return Key::Function(index as u8 + 1);
    }
    match code {
        KeyCode::Space => Key::Text(" ".into()),
        KeyCode::Enter => Key::Enter,
        KeyCode::Escape => Key::Escape,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Tab => Key::Tab,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        other => Key::Text(other.name().to_lowercase()),
    }
}

#[cfg(any(debug_assertions, test))]
fn restore_dev_preset(params: &ParamStore, preset: &SoundPreset) -> Result<(), String> {
    preset.apply_full(params)
}

fn action_label(action: MidiAction) -> TextKey {
    match action {
        MidiAction::DeckARewind => TextKey::StatusActionDeckARewind,
        MidiAction::DeckBRewind => TextKey::StatusActionDeckBRewind,
        MidiAction::PlayPause => TextKey::StatusActionPlayPause,
        MidiAction::DeckPlayPause(0) => TextKey::StatusActionDeckAPlayPause,
        MidiAction::DeckPlayPause(_) => TextKey::StatusActionDeckBPlayPause,
        MidiAction::DeckCue(0) => TextKey::StatusActionDeckACue,
        MidiAction::DeckCue(_) => TextKey::StatusActionDeckBCue,
        MidiAction::ToggleRecord => TextKey::StatusActionRecord,
        MidiAction::AddMarker => TextKey::StatusActionRecordingMarker,
        MidiAction::TapTempo => TextKey::StatusActionTapTempo,
        MidiAction::TriggerPad(_) => TextKey::StatusActionSamplePad,
        MidiAction::CycleFilterMode => TextKey::StatusActionFilterMode,
        MidiAction::CratePrev => TextKey::StatusActionCratePrevious,
        MidiAction::CrateNext => TextKey::StatusActionCrateNext,
        MidiAction::CrateLoadSelected => TextKey::StatusActionLoadCrateSelection,
        MidiAction::CrateToggle => TextKey::StatusActionCrateToggle,
        MidiAction::GlobalStop => TextKey::StatusActionGlobalStopPanic,
        MidiAction::DeckFxHold(0) => TextKey::StatusActionDeckAFXHold,
        MidiAction::DeckFxHold(_) => TextKey::StatusActionDeckBFXHold,
        MidiAction::MicPtt => TextKey::StatusActionMicPushToTalk,
        MidiAction::HotCue { deck: 0, slot: 0 } => TextKey::StatusActionDeckAHotCue1,
        MidiAction::HotCue { deck: 0, slot: 1 } => TextKey::StatusActionDeckAHotCue2,
        MidiAction::HotCue { deck: 0, slot: 2 } => TextKey::StatusActionDeckAHotCue3,
        MidiAction::HotCue { deck: 0, slot: 3 } => TextKey::StatusActionDeckAHotCue4,
        MidiAction::HotCue { deck: 1, slot: 0 } => TextKey::StatusActionDeckBHotCue1,
        MidiAction::HotCue { deck: 1, slot: 1 } => TextKey::StatusActionDeckBHotCue2,
        MidiAction::HotCue { deck: 1, slot: 2 } => TextKey::StatusActionDeckBHotCue3,
        MidiAction::HotCue { deck: 1, slot: 3 } => TextKey::StatusActionDeckBHotCue4,
        MidiAction::HotCue { .. } => TextKey::StatusActionHotCue,
        MidiAction::DeckDvsMode {
            deck: 0,
            mode: slktr_core::audio::dvs::DvsMode::Int,
        } => TextKey::StatusActionDeckADVSINT,
        MidiAction::DeckDvsMode {
            deck: 0,
            mode: slktr_core::audio::dvs::DvsMode::Abs,
        } => TextKey::StatusActionDeckADVSABS,
        MidiAction::DeckDvsMode {
            deck: 0,
            mode: slktr_core::audio::dvs::DvsMode::Rel,
        } => TextKey::StatusActionDeckADVSREL,
        MidiAction::DeckDvsMode {
            deck: 0,
            mode: slktr_core::audio::dvs::DvsMode::Thru,
        } => TextKey::StatusActionDeckADVSTHRU,
        MidiAction::DeckDvsMode {
            deck: _,
            mode: slktr_core::audio::dvs::DvsMode::Int,
        } => TextKey::StatusActionDeckBDVSINT,
        MidiAction::DeckDvsMode {
            deck: _,
            mode: slktr_core::audio::dvs::DvsMode::Abs,
        } => TextKey::StatusActionDeckBDVSABS,
        MidiAction::DeckDvsMode {
            deck: _,
            mode: slktr_core::audio::dvs::DvsMode::Rel,
        } => TextKey::StatusActionDeckBDVSREL,
        MidiAction::DeckDvsMode {
            deck: _,
            mode: slktr_core::audio::dvs::DvsMode::Thru,
        } => TextKey::StatusActionDeckBDVSTHRU,
    }
}

#[cfg(debug_assertions)]
fn mic_stage_enabled() -> bool {
    staging::mic_stage_enabled()
}

#[cfg(not(debug_assertions))]
fn mic_stage_enabled() -> bool {
    false
}

#[cfg(debug_assertions)]
fn live_preview_enabled() -> bool {
    staging::live_preview_enabled()
}

#[cfg(not(debug_assertions))]
fn live_preview_enabled() -> bool {
    false
}

#[cfg(debug_assertions)]
fn settings_from_env(mut settings: AppSettings) -> AppSettings {
    if let Ok(layout) = std::env::var("SLKTR_LAYOUT") {
        settings.layout = match layout.to_ascii_lowercase().as_str() {
            "1" | "single" | "single_deck" | "1deck" => LayoutMode::SingleDeck,
            "2" | "dual" | "dual_deck" | "2deck" => LayoutMode::DualDeck,
            _ => settings.layout,
        };
    }
    if let Ok(console) = std::env::var("SLKTR_CONSOLE_MODE") {
        settings.console_mode = match console.to_ascii_lowercase().as_str() {
            "dj" => ConsoleMode::Dj,
            "selector" | "classic" => ConsoleMode::Selector,
            _ => settings.console_mode,
        };
    }
    if let Ok(name) = std::env::var("SLKTR_THEME")
        && let Some(theme) = Theme::ALL
            .into_iter()
            .find(|theme| theme.key().eq_ignore_ascii_case(&name))
    {
        settings.theme = theme;
        settings.skin_id = None;
    }
    settings
}

fn srgb_channel_to_linear(channel: u8) -> f32 {
    let s = f32::from(channel) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// Snapshot / verification hook: `SLKTR_SAMPLE_KIT=<0..5>` decodes and installs a bundled
/// sample kit synchronously at boot. This is the single staging hook compiled into release
/// builds: `scripts/package-release.ps1` uses it to verify the staged `Library/Presets` load
/// under an isolated APPDATA. Headless runs only, so a normal window never decodes audio or
/// stages pads on launch.
///
/// `SLKTR_PAD_STAGE=edit` marks pad 02 as looping with a 35% start so snapshots show the loop
/// badge, START readout and waveform marker. Debug builds only.
fn apply_sample_stage_env(state: &mut State) {
    if !rune::is_headless() {
        return;
    }
    if let Some(index) = std::env::var("SLKTR_SAMPLE_KIT")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        && let Some(&(label, slug)) = sample_kit::KITS.get(index)
    {
        match sample_kit::decode_with_paths(&sample_kit::bundled_root(), slug) {
            Ok((bank, paths)) => match state.put_sample_bank(bank, paths) {
                Ok(()) => {
                    state.sample_kit = Some(index);
                    state.custom_sample_kit_name = None;
                    state.status = say::MessageLoadedPads {
                        name: &label,
                        pads: &PAD_COUNT,
                    }
                    .say();
                }
                Err(error) => {
                    state.status = say::MessageCouldNotLoadSamplePreset {
                        error: reason(&error),
                    }
                    .say()
                }
            },
            Err(error) => {
                state.status = say::MessageCouldNotLoadSamplePreset {
                    error: reason(&error),
                }
                .say()
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        let pad_stage = std::env::var("SLKTR_PAD_STAGE").unwrap_or_default();
        if pad_stage.eq_ignore_ascii_case("edit") {
            // Write the atomics directly: `set_param` would arm MIDI Learn when the
            // `SLKTR_LEARN_STAGE` hook is also active, replacing the staged confirmation.
            state.params.set(
                ParamId::SAMPLE_PLAY_MODE[1],
                PadPlayMode::Loop as usize as f32,
            );
            state.params.set(ParamId::SAMPLE_START[1], 0.35);
            state.select_pad_only(1);
        }
    }
}

/// Merges a worker analysis result while keeping any beat-grid, downbeat or hot-cue fields the
/// user edited during this session. Other fields (such as newly measured BPM/key) still land.
fn merge_analysis_preserving_manual_edits(
    cache: &mut TrackAnalysisCache,
    path: PathBuf,
    fingerprint: FileFingerprint,
    analysis: TrackAnalysis,
    edits: Option<ManualAnalysisEdits>,
) {
    let existing = edits.and_then(|_| cache.get(&path).cloned());
    cache.merge_analysis(path.clone(), fingerprint, analysis);
    if let (Some(edits), Some(existing)) = (edits, existing)
        && let Some(current) = cache.get_mut(&path)
    {
        if edits.grid && existing.beat_grid.is_some() {
            current.beat_grid = existing.beat_grid;
        }
        if edits.grid || edits.downbeat {
            current.grid_edited = existing.grid_edited;
        }
        if edits.downbeat {
            current.downbeat_offset = existing.downbeat_offset;
        }
        if edits.hot_cues {
            current.hot_cues = existing.hot_cues;
        }
    }
}

fn meter_px(amplitude: f32) -> f32 {
    let db = 20.0 * amplitude.max(1.0e-6).log10();
    let normalized = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    normalized * 96.0
}

/// Windows' close shortcut. Rune closes the window only if no key handler takes it.
fn is_close_chord(event: &KeyEvent) -> bool {
    let mods = event.mods;
    matches!(event.key, Key::Function(4)) && mods.alt && !mods.ctrl && !mods.cmd && !mods.shift
}

/// Escape closes one layer: an open list, then an editor, a focused text field, then Settings.
fn escape_overlay(state: &mut State, tx: &mut Tx) {
    if state.close_top_popover() {
        return;
    }
    if state.transfer_back() {
        return;
    }
    if state.modal.is_some() {
        state.close_editor();
        tx.blur();
    } else if tx.text_focused() {
        tx.blur();
    } else {
        state.escape_settings();
    }
}

/// The action the pressed key runs.
fn action_for_event(state: &State, event: &KeyEvent, tx: &Tx) -> Option<(ActionId, KeyChord)> {
    let chord = key_chord(event, tx.key_base())?;
    Some((state.settings.keybinds.action_for(chord)?, chord))
}

/// Actions that must run before the focused control sees the key: window-wide commands, and
/// anything on a key Rune would otherwise use for focus and button activation.
fn runs_before_focus(id: ActionId, chord: KeyChord) -> bool {
    use ActionId as Id;
    matches!(
        id,
        Id::ToggleFullscreen
            | Id::ToggleSettings
            | Id::LibrarySearchFocus
            | Id::ToggleFxConsole
            | Id::ToggleSampler
            | Id::DeckHandoff(_)
            | Id::AutoDjNext
            | Id::ToggleMidiLearn
            | Id::TogglePresetMenu
            | Id::LibraryAddFolder
            | Id::LibraryImportCrate
            | Id::LibraryToggleAnalysis
            | Id::LibraryToggleQueue
    ) || FUNCTION_KEYS.contains(&chord.code)
        || matches!(
            chord.code,
            KeyCode::Tab | KeyCode::Enter | KeyCode::Up | KeyCode::Down
        )
}

/// The one place a keyboard action runs. False leaves the key to Rune, when the action has
/// nothing to act on right now.
fn run_action(state: &mut State, id: ActionId, event: &KeyEvent, tx: &mut Tx) -> bool {
    use ActionId as Id;
    let single = state.settings.layout == LayoutMode::SingleDeck;
    let visible = state.visible_single_deck.min(1);
    // Deck A's keys act on the visible deck in 1-Deck mode.
    let front = if single { visible } else { 0 };
    let available = match id {
        Id::LibrarySearchFocus
        | Id::LibraryPrev
        | Id::LibraryNext
        | Id::LibraryLoadSelected
        | Id::LibraryAddFolder
        | Id::LibraryImportCrate
        | Id::LibraryToggleAnalysis
        | Id::LibraryToggleQueue => state.library_visible,
        Id::DeckHandoff(deck) | Id::DeckSync(deck) | Id::DeckKeyLock(deck) => deck == 0 || !single,
        _ => true,
    };
    if !available {
        return false;
    }
    if tx.key_repeat() && !id.meta().allow_repeat {
        return true;
    }
    match id {
        Id::PlayPause => state.toggle_play(front),
        Id::DeckPlayPause(deck) => state.toggle_play(deck.into()),
        Id::DeckCueJump(deck) => state.jump_to_cue(deck.into()),
        Id::DeckCueSet(deck) => state.set_cue(deck.into()),
        Id::DeckBackspin(deck) => state.trigger_backspin(deck.into()),
        Id::DeckNudgeBack(deck) => {
            let control = HeldControl::Nudge {
                deck: deck.into(),
                direction: -1,
            };
            state.press_held_key(control, event, tx);
        }
        Id::DeckNudgeForward(deck) => {
            let control = HeldControl::Nudge {
                deck: deck.into(),
                direction: 1,
            };
            state.press_held_key(control, event, tx);
        }
        Id::DeckSeekBack(deck) => state.seek_relative(deck.into(), -5.0),
        Id::DeckSeekForward(deck) => state.seek_relative(deck.into(), 5.0),
        Id::DeckBeatJumpBack(deck) => {
            let beats = state.beat_jump_size[usize::from(deck)];
            state.beat_jump(deck.into(), -beats);
        }
        Id::DeckBeatJumpForward(deck) => {
            let beats = state.beat_jump_size[usize::from(deck)];
            state.beat_jump(deck.into(), beats);
        }
        Id::DeckInstantDouble(deck) => {
            state.instant_double(deck.into());
        }
        Id::DeckHandoff(0) => state.deck_next_press(front),
        Id::DeckHandoff(deck) => state.deck_next_press(deck.into()),
        Id::DeckDvsMode { deck, mode } => state.midi_dvs_mode(deck.into(), mode),
        Id::DeckSync(deck) => {
            let deck = if deck == 0 { front } else { deck.into() };
            // A greyed-out SYNC button does nothing, so neither does its key.
            if !ui::dj_deck::sync_blocked(state, deck) {
                state.toggle_param(ParamId::DECK_SYNCS[deck]);
            }
        }
        Id::DeckKeyLock(deck) => {
            let deck = if deck == 0 { front } else { deck.into() };
            state.toggle_param(ParamId::DECK_KEY_LOCKS[deck]);
        }
        Id::DeckCueMonitor(deck) => state.toggle_headphone_cue(deck.into()),
        Id::ToggleSplitCue => state.toggle_cue_split_saved(),
        Id::ToggleAutoDj => state.toggle_auto_dj(),
        Id::TriggerMix => state.mix_button_press(),
        Id::DeckLoopToggle(deck) => state.toggle_deck_loop(deck.into()),
        Id::DeckLoopAb(deck) => state.toggle_loop_ab(deck.into()),
        Id::DeckAutoLoop(deck) => state.auto_loop_key(deck == 1),
        Id::DeckHotCue { deck, slot } => state.trigger_hot_cue(deck.into(), slot.into()),
        Id::BandKillToggle { deck, band } => {
            if single && deck == 1 {
                state.status = TextKey::MessageDeckBBandKillsAreHidden.into();
            } else {
                let deck = if single { visible } else { deck.into() };
                state.toggle_band_kill(deck, band.into());
            }
        }
        Id::BandKillHold { deck, band } => {
            let control = HeldControl::BandKill {
                deck: if single { visible } else { deck.into() },
                band: band.into(),
            };
            state.press_held_key(control, event, tx);
        }
        Id::CycleFilterMode => state.toggle_filter_mode(),
        Id::MicPtt => state.press_held_key(HeldControl::MicPtt, event, tx),
        Id::DeckFxHold(deck) => state.press_held_key(HeldControl::FxHold(deck.into()), event, tx),
        Id::SirenHold => state.press_held_key(HeldControl::Siren, event, tx),
        Id::EchoPunchHold => state.press_held_key(HeldControl::EchoPunch, event, tx),
        Id::ReverbPunchHold => state.press_held_key(HeldControl::ReverbPunch, event, tx),
        Id::TapTempo => state.tap_tempo(),
        Id::SamplerPad(pad) => state.trigger_sample(pad.into()),
        Id::SamplerStopPads => state.stop_all_samples(),
        Id::ToggleEcho => state.toggle_param(ParamId::ECHO_ENABLED),
        Id::ToggleReverb => state.toggle_param(ParamId::REVERB_ENABLED),
        Id::ToggleDubFilter => state.toggle_param(ParamId::FILTER_ENABLED),
        Id::ToggleAuxPunch => state.toggle_param(ParamId::AUX_PUNCH_ENABLED),
        Id::ToggleDubSiren => state.toggle_param(ParamId::SIREN_ENABLED),
        Id::ToggleMic => state.toggle_param(ParamId::MIC_ENABLED),
        Id::FxReturnKill => state.toggle_param(ParamId::FX_RETURN_KILL),
        Id::SirenLatch => state.toggle_siren_latch(),
        Id::MicMute => state.toggle_param(ParamId::MIC_MUTE),
        Id::MicTalkover => state.toggle_param(ParamId::MIC_TALKOVER_ENABLED),
        Id::EchoSync => state.toggle_echo_sync(),
        Id::EchoPingPong => state.toggle_param(ParamId::ECHO_PING_PONG),
        Id::EchoTimeMode => state.toggle_param(ParamId::ECHO_TIME_MODE),
        Id::CycleReverbType => state.toggle_reverb_type(),
        Id::FilterRouting => state.toggle_filter_routing(),
        Id::FilterLfoSync => state.toggle_param(ParamId::FILTER_LFO_SYNC),
        Id::CycleFilterLfoWave => state.cycle_filter_lfo_wave(),
        Id::CycleSirenOscWave => state.cycle_siren_waveform(),
        Id::CycleSirenLfoWave => state.cycle_siren_lfo_shape(),
        Id::LibrarySearchFocus => {
            // The crate name being typed is abandoned, not left open behind the search field.
            state.library_cancel_create_crate();
            tx.focus("library-search-input", true);
        }
        Id::LibraryPrev => state.crate_step(-1, tx),
        Id::LibraryNext => state.crate_step(1, tx),
        Id::LibraryLoadSelected => state.load_crate_selected(),
        Id::LibraryAddFolder => ui::actions::choose_crate_folder(state.settings.locale, tx),
        Id::LibraryImportCrate => state.open_transfer(transfer::Tab::Import),
        Id::LibraryToggleAnalysis => state.toggle_analysis(),
        Id::LibraryToggleQueue => state.toggle_queue_panel(),
        Id::AutoDjNext => state.trigger_autodj_next(),
        Id::ToggleSettings => state.toggle_settings(),
        Id::ToggleLibrary => state.toggle_dj_library(),
        Id::ToggleFxConsole => state.toggle_fx_console(),
        Id::ToggleSampler => state.toggle_sampler_panel(),
        Id::ToggleMicPanel => state.toggle_mic_panel(),
        Id::ToggleLayoutMode => state.toggle_layout(),
        Id::CycleSkin => state.cycle_theme(),
        Id::ToggleMidiLearn => state.toggle_midi_learn(),
        Id::TogglePresetMenu => state.toggle_dropdown(DropdownId::SoundPreset),
        Id::ToggleFullscreen => tx.toggle_full_screen(),
        Id::ToggleRecord => state.toggle_recording(),
        Id::AddMarker => state.add_recording_marker(),
        Id::GlobalStop => state.request_stop(),
    }
    true
}

/// The next key press while a Keybinds row is waiting. Every key is taken.
fn capture_keybind_event(state: &mut State, event: &KeyEvent, tx: &Tx) {
    if matches!(event.key, Key::Escape) {
        state.cancel_keybind_capture();
        return;
    }
    if tx.key_repeat() {
        return;
    }
    let mods = event.mods;
    if matches!(event.key, Key::Backspace | Key::Delete)
        && !(mods.shift || mods.ctrl || mods.cmd || mods.alt || mods.logo)
    {
        state.capture_keybind(None);
    } else if let Some(chord) = key_chord(event, tx.key_base()) {
        state.capture_keybind(Some(chord));
    }
}

/// A key while `KEY` mode is on. Nothing plays: an armed control takes the key, and otherwise
/// only the view keys, MIDI Learn and Stop run.
fn key_mode_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    use ActionId as Id;
    if state.keybind_capture.is_some() {
        capture_keybind_event(state, event, tx);
        return true;
    }
    if matches!(event.key, Key::Escape) {
        if state.keybind_conflict.is_some() {
            state.cancel_keybind_capture();
        } else if !state.close_top_popover() {
            state.exit_key_mode();
        }
        return true;
    }
    if state.keybind_conflict.is_some() {
        return true;
    }
    if tx.text_focused() {
        return false;
    }
    if let Some((id, _)) = action_for_event(state, event, tx)
        && matches!(
            id,
            Id::ToggleLibrary
                | Id::ToggleFxConsole
                | Id::ToggleSampler
                | Id::ToggleMicPanel
                | Id::ToggleLayoutMode
                | Id::ToggleSettings
                | Id::ToggleFullscreen
                | Id::ToggleMidiLearn
                | Id::GlobalStop
        )
    {
        return run_action(state, id, event, tx);
    }
    true
}

fn on_key_capture(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    state.tooltip.dismiss();
    if is_close_chord(event) {
        return false;
    }
    if state.library_writes_paused() && !state.show_exit_confirm() {
        // HIDE still works while an import is written.
        let hide = state.transfer_open() && state.transfer.running();
        match event.key {
            Key::Escape if hide => state.close_editor(),
            Key::Tab | Key::Enter if hide => return false,
            _ => {}
        }
        return true;
    }
    if let Some(modal) = state.confirmation().cloned() {
        // Confirmation modals own the entire keyboard (including F11 and Ctrl+F):
        // Escape cancels; Tab, Enter, and Space pass through to Rune so whichever
        // button currently has focus activates cleanly (CANCEL is autofocused).
        match &event.key {
            Key::Escape => {
                match modal {
                    PendingModal::Exit => state.cancel_exit_confirmation(),
                    PendingModal::Stop => state.resolve_stop(false),
                    PendingModal::DeckDrop(_) => state.cancel_pending_deck_drop(),
                    PendingModal::SourceSwitch(_) => state.cancel_pending_source_switch(),
                    PendingModal::ReplaceUserPreset => state.resolve_preset_save(false),
                    PendingModal::ClearPlayed => state.resolve_clear_played(false),
                    PendingModal::ResetLibrary => state.resolve_library_reset(false),
                    PendingModal::RemoveFolder(_) => state.resolve_remove_folder(false),
                    PendingModal::DiscardRecording(_) => state.resolve_discard_take(false),
                    PendingModal::LargeRemoval => state.resolve_large_removal(false),
                    PendingModal::ChangeMusicFiles => state.resolve_change_music_files(false),
                    PendingModal::ReplaceUsbLists => state.resolve_usb_replace_lists(false),
                    PendingModal::ReplaceUsbTracks => state.resolve_usb_replace_tracks(false),
                }
                return true;
            }
            Key::Tab | Key::Enter => return false,
            Key::Text(t) if t == " " => return false,
            _ => return true,
        }
    }
    if state.key_mode && state.modal.is_none() && !state.settings_open() {
        return key_mode_key(state, event, tx);
    }
    if state.keybind_capture.is_some()
        || state.keybind_conflict.is_some()
        || state.keybind_reset_armed
    {
        if state.modal.is_some() || !state.settings_showing(ui::settings::SettingsTab::Keybinds) {
            state.cancel_keybind_capture();
        } else if state.keybind_capture.is_some() {
            capture_keybind_event(state, event, tx);
            return true;
        } else if matches!(event.key, Key::Escape) {
            state.cancel_keybind_capture();
            return true;
        }
    }
    if state.modal.is_some() || state.settings_open() {
        if matches!(&event.key, Key::Escape) {
            escape_overlay(state, tx);
            return true;
        }
        if state.modal.is_none()
            && !tx.text_focused()
            && let Some((ActionId::ToggleSettings, _)) = action_for_event(state, event, tx)
        {
            return run_action(state, ActionId::ToggleSettings, event, tx);
        }
        // Typed text, caret navigation, text-edit chords and focus/button activation stay
        // with Rune so they reach the focused TextEdit and modal controls. Every other
        // chord or function key is swallowed so no app shortcut fires behind the modal.
        let command_edit = match &event.key {
            Key::Command(character) => matches!(
                character.to_ascii_lowercase(),
                'a' | 'c' | 'v' | 'x' | 'z' | 'y'
            ),
            _ => false,
        };
        let passes_to_rune = command_edit
            || matches!(
                &event.key,
                Key::Tab
                    | Key::Enter
                    | Key::Left
                    | Key::Right
                    | Key::Up
                    | Key::Down
                    | Key::Home
                    | Key::End
                    | Key::Backspace
                    | Key::Delete
            );
        if passes_to_rune {
            return false;
        }
        if let Key::Text(text) = &event.key {
            let has_shortcut_mod = event.mods.ctrl || event.mods.cmd || event.mods.alt;
            let editing_chord = (event.mods.ctrl || event.mods.cmd)
                && !event.mods.alt
                && text.len() == 1
                && matches!(
                    text.chars().next().unwrap_or(' ').to_ascii_lowercase(),
                    'a' | 'c' | 'v' | 'x' | 'z' | 'y'
                );
            if !has_shortcut_mod || editing_chord {
                return false;
            }
        }
        return true;
    }
    if matches!(event.key, Key::Escape) && state.close_top_popover() {
        return true;
    }
    let action = action_for_event(state, event, tx);
    // An open popover keeps console keys off the decks behind it. Its own focus keys still work,
    // and the key that opened a list closes it.
    if state.popover.is_some() && !tx.text_focused() {
        let Some((id, chord)) = action else {
            return false;
        };
        if id == ActionId::TogglePresetMenu && state.dropdown_is_open(DropdownId::SoundPreset) {
            return run_action(state, id, event, tx);
        }
        return !matches!(
            chord.code,
            KeyCode::Tab
                | KeyCode::Enter
                | KeyCode::Space
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
        );
    }
    // Search is reachable while typing, but only on a key that types nothing.
    if let Some((id @ ActionId::LibrarySearchFocus, chord)) = action
        && (chord.ctrl || chord.alt || FUNCTION_KEYS.contains(&chord.code))
        && run_action(state, id, event, tx)
    {
        return true;
    }
    let modified = event.mods.ctrl || event.mods.cmd || event.mods.alt;
    if state.library_creating_crate && !modified {
        match event.key {
            Key::Enter if !tx.key_repeat() => state.commit_library_edit(),
            Key::Escape => state.library_cancel_create_crate(),
            _ => return false,
        }
        tx.blur();
        return true;
    }
    if tx.text_focused() {
        if matches!(event.key, Key::Escape) {
            tx.blur();
            return true;
        }
        return false;
    }
    if matches!(event.key, Key::Escape) && state.sampler_drawer {
        state.sampler_drawer = false;
        return true;
    }
    match action {
        Some((id, chord)) if runs_before_focus(id, chord) => run_action(state, id, event, tx),
        _ => false,
    }
}

fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if state.confirmation().is_some() {
        return false;
    }
    if state.modal.is_some() || state.settings_open() {
        if matches!(&event.key, Key::Escape) {
            escape_overlay(state, tx);
            return true;
        }
        return false;
    }
    if tx.text_focused() || state.popover.is_some() {
        return false;
    }
    let modified = event.mods.ctrl || event.mods.cmd || event.mods.alt;
    match &event.key {
        Key::Escape if !modified => {
            if state.learn.active() {
                state.toggle_midi_learn();
                return true;
            }
            if state.pad_edit_mode {
                state.toggle_pad_edit_mode();
                return true;
            }
        }
        // MIDI learn keeps plain/Shift Backspace for clearing the armed mapping.
        Key::Backspace | Key::Delete if !modified && state.learn.active() => {
            state.clear_armed_mapping();
            return true;
        }
        _ => {}
    }
    match action_for_event(state, event, tx) {
        Some((id, chord)) if !runs_before_focus(id, chord) => run_action(state, id, event, tx),
        _ => false,
    }
}

fn on_key_up(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    // Releases come before every other rule: whatever opened or changed since the press must not
    // leave a control stuck on. A modal owns all other key-ups.
    state.release_held_key(event, tx) || state.confirmation().is_some()
}

/// Every close request is deferred into the custom in-app exit confirm modal unless the user
/// already chose EXIT (`exit_confirmed`). Purely reflects the response decision for tests.
fn close_request_response(exit_confirmed: bool, show_exit_confirm: &mut bool) -> CloseResponse {
    if exit_confirmed {
        CloseResponse::Close
    } else {
        *show_exit_confirm = true;
        CloseResponse::Defer
    }
}

/// Same confirmation gate for application-level quit requests.
fn quit_request_response(exit_confirmed: bool, show_exit_confirm: &mut bool) -> QuitResponse {
    if exit_confirmed {
        QuitResponse::Quit
    } else {
        *show_exit_confirm = true;
        QuitResponse::Defer
    }
}

fn on_close_request(state: &mut State, _tx: &mut Tx) -> CloseResponse {
    let mut show = state.show_exit_confirm();
    let response = close_request_response(state.exit_confirmed, &mut show);
    if show {
        state.ask(PendingModal::Exit);
    }
    response
}

fn on_quit_request(state: &mut State, _tx: &mut Tx) -> QuitResponse {
    let mut show = state.show_exit_confirm();
    let response = quit_request_response(state.exit_confirmed, &mut show);
    if show {
        state.ask(PendingModal::Exit);
    }
    response
}

const MIN_WINDOW_SIZE: (f32, f32) = (1360.0, 720.0);

fn app() -> rune::App<State> {
    let spec = AppSpec::<State> {
        families: ("OpenMono", "OpenMono"),
        fonts: &[
            include_bytes!("../../../assets/fonts/OpenMono-CondensedBlack.ttf"),
            include_bytes!("../../../assets/fonts/OpenMono-Bold.ttf"),
            // OpenMono Black with a separate family name so only deck IDs use this weight.
            include_bytes!("../../../assets/fonts/SLKTRDeck-Black.ttf"),
            include_bytes!("../../../assets/fonts/Inter-Medium.ttf"),
            include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf"),
            include_bytes!("../../../assets/fonts/OpenMono-Medium.ttf"),
        ],
        scenes: &[("killed", |state| {
            state.params.set_bool(ParamId::BAND_KILL[1], true);
            state.status = TextKey::MessageBassCutThisIsTheSpace.into();
        })],
        poll: Some(State::poll),
        on_key: Some(on_key),
        min_size: Some(MIN_WINDOW_SIZE),
        ..AppSpec::new("SLKTR", (1_600.0, 960.0), State::new, view::view)
    };
    rune::App::new(spec)
        .window_options(rune::WindowOptions::default().borderless(true))
        .on_key_capture(on_key_capture)
        .on_key_up_capture(on_key_up)
        .on_modifiers(|state: &mut State, mods: rune::Mods, _| {
            state.shift_held = mods.shift;
        })
        // Rune itself ends a pointer press when the window loses focus, but not a key press.
        .on_focus(|state: &mut State, focused, _| {
            if !focused {
                state.window_focus_lost();
            }
        })
        .on_close_request(on_close_request)
        .on_close(|state, _| {
            // Put back what a running Assisted Test changed, before the final save.
            state.restore_assisted_test_changes();
            state.midi_host.shutdown_outputs();
            state.finish_library_save();
        })
        .on_quit_request(on_quit_request)
}

fn main() {
    #[cfg(windows)]
    rune::set_app_icon_resource(1); // winres's application icon in build.rs
    #[cfg(not(windows))]
    if let Err(error) =
        rune::set_app_icon(include_bytes!("../../../assets/slktr-icon.png").as_slice())
    {
        eprintln!("Could not load the SLKTR app icon: {error}");
    }

    let app = app();
    #[cfg(debug_assertions)]
    let app = app.dev_state(State::save_dev_state, State::restore_dev_state);
    let handle = app.handle();
    ipc_host::set_waker(move || handle.wake());
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck_load_tests::TempDir;

    #[test]
    #[ignore = "requires ffmpeg and enough memory to decode a long stereo mix"]
    fn high_rate_flac_mix() {
        for (rate, seconds) in [(88_200, 1), (96_000, 1), (192_000, 1), (96_000, 706)] {
            let path = std::env::temp_dir().join(format!(
                "slktr-{}-{rate}-{seconds}.flac",
                std::process::id()
            ));
            let status = std::process::Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=frequency=440:sample_rate={rate}:duration={seconds}"),
                    "-ac",
                    "2",
                    "-c:a",
                    "flac",
                    "-y",
                ])
                .arg(&path)
                .status()
                .unwrap();
            assert!(status.success());
            let decoded = audio::track::Track::from_file_with_info(&path);
            std::fs::remove_file(path).unwrap();
            let decoded = decoded.unwrap();
            assert_eq!(decoded.source_rate, rate);
            assert_eq!(decoded.track.frames(), seconds * 48_000);
            let pcm = decoded.track.samples_shared();
            let cycles = pcm[..96_000]
                .as_chunks::<2>()
                .0
                .windows(2)
                .filter(|pair| pair[0][0] <= 0.0 && pair[1][0] > 0.0)
                .count();
            assert!((439..=441).contains(&cycles));
        }
    }

    // Use a child process so settings, artwork and the real shutdown writer never
    // touch the user's session or change the environment of concurrent tests.
    #[test]
    fn unified_library_session() {
        if std::env::var_os("SLKTR_LIBRARY_TEST_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!("slktr-session-{}", std::process::id()));
            std::fs::create_dir(&root).unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tests::unified_library_session", "--nocapture"])
                .env("APPDATA", &root)
                .env("LOCALAPPDATA", &root)
                .env("SLKTR_LIBRARY_TEST_CHILD", &root)
                .env("RUST_MIN_STACK", "16777216")
                .output()
                .unwrap();
            std::fs::remove_dir_all(root).unwrap();
            eprintln!("{}", String::from_utf8_lossy(&result.stderr));
            assert!(
                result.status.success(),
                "{} {}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            return;
        }
        use LibraryAction::*;
        use track_meta::LibrarySidebarSelection as Source;
        let profile = PathBuf::from(std::env::var_os("SLKTR_LIBRARY_TEST_CHILD").unwrap());
        assert!(
            profile.starts_with(std::env::temp_dir()) && preset::config_dir().starts_with(&profile)
        );
        let mut state = State::with_library(Some(LibraryDb::default_path()));
        state.settings.sampler_hidden = false;
        state.set_console_mode(ConsoleMode::Dj);
        state.open_crate(1);
        state.toggle_console_mode();
        assert_eq!(state.console_mode(), ConsoleMode::Selector);
        assert!(state.sampler_visible() && state.library_visible);
        state.toggle_dj_library();
        state.toggle_console_mode();
        assert!(!state.library_visible && state.sampler_visible());
        state.open_crate(0);

        let folder = preset::config_dir().join("Music");
        std::fs::create_dir_all(&folder).unwrap();
        let files: Vec<_> = (0..15_000)
            .map(|i| folder.join(format!("{i:05}.wav")))
            .collect();
        // A real decode workload at the front of a virtualized 15k folder.
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&files[0], spec).unwrap();
        for _ in 0..96_000 {
            writer.write_sample(0_i16).unwrap();
        }
        writer.finalize().unwrap();
        for path in &files[1..32] {
            std::fs::copy(&files[0], path).unwrap();
        }
        if std::env::var_os("SLKTR_FULL_FOLDER_TEST").is_some() {
            // Keep the regular suite quick. In the full filesystem run every path
            // exists, including the last two rows used for the second deck switch.
            for path in &files[32..] {
                let mut writer = hound::WavWriter::create(path, spec).unwrap();
                writer.write_sample(0_i16).unwrap();
                writer.finalize().unwrap();
            }
            let scan = scan_folder(&folder);
            assert_eq!(scan.entries.len(), 15_000);
            state.crate_a.add_scan(scan);
            state.sync_crates_into_library();
        } else {
            state.library.folders.push(folder.clone());
            state.library.entries = files
                .iter()
                .cloned()
                .map(|p| CrateEntry::from_path(p).unwrap())
                .collect();
        }
        state.library.invalidate_indexes();
        state.library_select_sidebar(Source::Folder(folder.clone()));
        assert_eq!(state.library_counts().0, 15_000);
        let start = Instant::now();
        state.library_action(AnalyzeSelection(AnalysisScope::View));
        let enqueue = start.elapsed();
        assert_eq!(state.analysis_progress().total, 15_000);
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut analysis_progressed = false;
        while !state.analysis_worker.busy()
            && state.analysis_progress().active
            && state.analysis_progress().done == 0
        {
            assert!(std::time::Instant::now() < deadline);
            analysis_progressed |= state.poll_analysis(Instant::now());
            std::thread::yield_now();
        }
        for round in 0..2 {
            let generations = [
                state.engine.deck_load_generation(0),
                state.engine.deck_load_generation(1),
            ];
            for deck in 0..2 {
                let first = if round == 1 && std::env::var_os("SLKTR_FULL_FOLDER_TEST").is_some() {
                    14_998
                } else {
                    round * 2
                };
                state.library_load_row_to_deck(first + deck, deck);
                if state.pending_deck_drop().is_some() {
                    state.confirm_pending_deck_drop();
                }
            }
            while state.engine.deck_loading(0) || state.engine.deck_loading(1) {
                assert!(std::time::Instant::now() < deadline);
                analysis_progressed |= state.poll_analysis(Instant::now());
                std::thread::sleep(Duration::from_millis(2));
            }
            state.adopt_successful_loads();
            for (deck, generation) in generations.into_iter().enumerate() {
                assert!(state.engine.deck_load_generation(deck) > generation);
            }
        }
        assert!(state.library_visible && state.library_menu().is_none());
        while state.analysis_progress().active && state.analysis_progress().done == 0 {
            assert!(Instant::now() < deadline);
            analysis_progressed |= state.poll_analysis(Instant::now());
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            state.analysis_progress().done > 0 || analysis_progressed,
            "bulk analysis neither reported progress nor completed (status: {})",
            state.status.en()
        );
        let start = Instant::now();
        state.library_action(CancelAnalysis);
        eprintln!("15k enqueue {enqueue:?}, cancel {:?}", start.elapsed());
        assert!(!state.analysis_progress().active && state.analysis_seen.is_empty());

        state.select_library_row(0, false, false);
        state.select_library_row(3, true, false);
        state.select_library_row(2, false, true);
        let paths = state.menu_paths(&files[0]);
        assert_eq!(paths.len(), 3);
        state.begin_crate_edit(None, paths.clone());
        state.library_new_crate_edit = TextEdit::new("Old");
        state.commit_library_edit();
        state.library_action(RenameCrate("Old".into(), "Set".into()));
        state.library_action(RemoveTracksFromCrate("Set".into(), vec![paths[0].clone()]));
        state.library_action(AddTracksToCrate("Set".into(), vec![paths[0].clone()]));
        assert!(state.persistence.save.is_unsaved());
        while state.persistence.save.is_unsaved() {
            assert!(std::time::Instant::now() < deadline);
            state.poll_library_io();
            std::thread::sleep(Duration::from_millis(5));
        }
        let saved = LibraryDb::open(&LibraryDb::default_path())
            .unwrap()
            .load()
            .unwrap()
            .library;
        assert_eq!(saved.custom_crates[0].name, "Set");
        assert_eq!(saved.custom_crates[0].tracks.len(), 3);
        state.library_action(DeleteCrate("Set".into()));
        assert_eq!(state.library.entries.len(), 15_000);
        state.library_action(RemoveFolder(folder));
        drop(state);
        let saved = LibraryDb::open(&LibraryDb::default_path())
            .unwrap()
            .load()
            .unwrap()
            .library;
        assert!(saved.folders.is_empty() && saved.custom_crates.is_empty());
    }

    #[test]
    fn analysis_results_merge_without_losing_user_data() {
        // Loading a tagged unanalyzed track keeps its tags and queues analysis.
        {
            let mut state = State::new();
            let path = PathBuf::from("Cargo.toml");
            let fingerprint = FileFingerprint::from_path(&path).unwrap();
            state.save_track_tags(
                path.clone(),
                String::new(),
                "Steppa".into(),
                vec!["dub".into()],
            );
            state.deck_loaded_request[0] = 7;
            state.deck_track_paths[0] = Some(path.clone());
            let revision = state.persistence.revision;
            assert!(state.apply_library_result(LibraryResult::Loaded(
                0,
                7,
                path.clone(),
                Some(fingerprint)
            )));
            let kept = state.analysis_cache.get(&path).unwrap();
            assert_eq!(kept.riddim.as_deref(), Some("Steppa"));
            assert_eq!(kept.tags, ["dub"]);
            // A tags-only entry is not stale, so loading it must not schedule a save.
            assert_eq!(state.persistence.revision, revision);
            assert!(state.analysis_seen.contains_key(&path_cache_key(&path)));
        }

        // Worker merge preserves manual grid downbeat and hot cues but fills missing metadata.
        {
            use crate::track_meta::MusicalKey;

            let path = PathBuf::from("Z:/slktr-tests/manual-edit.wav");
            let fingerprint = FileFingerprint {
                size: 123,
                modified_unix_ms: Some(1_700_000_000_000),
            };
            let mut manual = TrackAnalysis::new(fingerprint);
            manual.beat_grid = BeatGrid::constant(140.0, 0.12);
            manual.downbeat_offset = 0.12;
            manual.place_hot_cue(1, 5.5);
            let mut cache = TrackAnalysisCache::new();
            cache.insert(path.clone(), fingerprint, manual);

            let mut worker = TrackAnalysis::new(fingerprint);
            worker.set_bpm(140.5, 0.9);
            worker.set_key(MusicalKey::minor(9), 0.8);
            worker.beat_grid = BeatGrid::constant(140.5, 0.50);
            worker.downbeat_offset = 0.50;
            worker.hot_cues.push(HotCue {
                index: 0,
                position_seconds: 1.0,
                label: Some("Worker".into()),
                color: None,
            });
            merge_analysis_preserving_manual_edits(
                &mut cache,
                path.clone(),
                fingerprint,
                worker,
                Some(ManualAnalysisEdits {
                    grid: true,
                    downbeat: true,
                    hot_cues: true,
                }),
            );
            let merged = cache.get(&path).unwrap();
            assert_eq!(merged.bpm, Some(140.5), "worker fills missing BPM");
            assert_eq!(merged.key, Some(MusicalKey::minor(9)));
            assert_eq!(
                merged.beat_grid.as_ref().unwrap().first_beat_seconds,
                0.12,
                "manual grid nudge survives"
            );
            assert_eq!(merged.downbeat_offset, 0.12);
            assert_eq!(merged.hot_cues.len(), 1);
            assert_eq!(merged.hot_cues[0].position_seconds, 5.5);

            // SET 1 on a track with no grid yet keeps the manual downbeat while accepting a grid.
            let path_b = PathBuf::from("Z:/slktr-tests/downbeat-only.wav");
            let mut downbeat_only = TrackAnalysis::new(fingerprint);
            downbeat_only.downbeat_offset = 1.75;
            cache.insert(path_b.clone(), fingerprint, downbeat_only);
            let mut grid_only_worker = TrackAnalysis::new(fingerprint);
            grid_only_worker.beat_grid = BeatGrid::constant(120.0, 0.5);
            grid_only_worker.downbeat_offset = 0.5;
            merge_analysis_preserving_manual_edits(
                &mut cache,
                path_b.clone(),
                fingerprint,
                grid_only_worker,
                Some(ManualAnalysisEdits {
                    grid: false,
                    downbeat: true,
                    hot_cues: false,
                }),
            );
            let merged = cache.get(&path_b).unwrap();
            assert_eq!(merged.beat_grid.as_ref().unwrap().first_beat_seconds, 0.5);
            assert_eq!(merged.downbeat_offset, 1.75);
        }

        // Bulk analysis status and candidate filter.
        {
            let mut job = BulkAnalysisJob {
                receiver: None,
                total_hint: 7,
                total: 0,
                completed: 0,
                collector_done: false,
            };
            assert_eq!(
                format_analysis_status(Locale::En, Some(&job), 0, 0, false),
                "QUEUED 7"
            );
            job.collector_done = true;
            job.total = 5;
            job.completed = 2;
            assert_eq!(
                format_analysis_status(Locale::En, Some(&job), 3, 1, true),
                "ANALYZING 2/5"
            );
            assert_eq!(
                format_analysis_status(Locale::En, None, 3, 1, true),
                "ANALYZING 1/3"
            );
            assert_eq!(
                format_analysis_status(Locale::En, None, 3, 0, false),
                "QUEUED 3"
            );
            assert_eq!(format_analysis_status(Locale::En, None, 0, 0, false), "");

            let fingerprint = FileFingerprint {
                size: 12,
                modified_unix_ms: None,
            };
            let complete = TrackAnalysis {
                bpm: Some(140.0),
                key: Some(crate::track_meta::MusicalKey::minor(9)),
                beat_grid: BeatGrid::constant(140.0, 0.0),
                ..TrackAnalysis::default()
            };
            let mut cache = TrackAnalysisCache::new();
            let current = PathBuf::from("C:/Music/current.wav");
            cache.insert(current.clone(), fingerprint, complete);
            assert!(!candidate_needs_analysis(&cache, &current, fingerprint));
            assert!(candidate_needs_analysis(
                &cache,
                &current,
                FileFingerprint {
                    size: 13,
                    ..fingerprint
                }
            ));
            let incomplete = PathBuf::from("C:/Music/incomplete.wav");
            let mut partial = TrackAnalysis::new(fingerprint);
            partial.set_bpm(140.0, 0.9);
            cache.insert(incomplete.clone(), fingerprint, partial);
            assert!(candidate_needs_analysis(&cache, &incomplete, fingerprint));
            assert!(candidate_needs_analysis(
                &cache,
                Path::new("C:/Music/missing.wav"),
                fingerprint
            ));
        }

        // Async waveform cache discards stale generation and adopts latest.
        {
            let mut state = State::new();
            // Flush any startup demo worker completion first.
            std::thread::sleep(Duration::from_millis(50));
            let _ = state.poll_deck_waveform_caches();

            state.deck_waveform_cache[1] = None;
            state.deck_waveform_gen[1] = 10;
            let stale = Arc::new(slktr_core::waveform::WaveformCache::from_mono_peaks(
                &[0.2, 0.4],
                audio::track::ZOOM_PEAK_STRIDE_FRAMES,
                audio::track::ENGINE_RATE,
            ));
            let fresh = Arc::new(slktr_core::waveform::WaveformCache::from_mono_peaks(
                &[0.1, 0.5, 0.9, 0.3],
                audio::track::ZOOM_PEAK_STRIDE_FRAMES,
                audio::track::ENGINE_RATE,
            ));
            state.waveform_cache_tx.send((1, 9, stale)).unwrap();
            assert!(!state.poll_deck_waveform_caches());
            assert!(state.deck_waveform_cache[1].is_none());

            state
                .waveform_cache_tx
                .send((1, 10, Arc::clone(&fresh)))
                .unwrap();
            assert!(state.poll_deck_waveform_caches());
            assert_eq!(
                state.deck_waveform_cache[1].as_ref().map(|c| c.len()),
                Some(fresh.len())
            );
        }
    }

    #[test]
    fn mixer_safety_clamps_global_stop_and_deck_guards() {
        // Auto crossfade ramp is smooth reaches ends and yields to manual writes.
        {
            let params = ParamStore::new();
            let mapping = MappingTable::builtin();
            let mut ramp = AutoCrossfade::default();
            params.set(ParamId::CROSSFADER, -1.0);
            ramp.start(1.0);
            for value in 0..46 {
                let before = params.get(ParamId::CROSSFADER);
                let event = MidiEvent::Control {
                    channel: 1,
                    controller: 19,
                    value,
                };
                assert!(matches!(
                    mapping.dispatch(event, &params),
                    Dispatch::Handled
                ));
                ramp.after_midi(&params, before, 1.0 / 30.0);
            }
            assert_eq!(
                params.get(ParamId::CROSSFADER),
                1.0,
                "sustained mapped MIDI must let the auto fades complete"
            );
            ramp.start(-1.0);
            mapping.dispatch(
                MidiEvent::Control {
                    channel: 1,
                    controller: 1,
                    value: 32,
                },
                &params,
            );
            let manual = params.get(ParamId::CROSSFADER);
            assert!(
                !ramp.after_midi(&params, 1.0, 1.0 / 30.0),
                "a direct fader write must take over from the ramp"
            );
            assert_eq!(ramp.target(), None);
            assert_eq!(params.get(ParamId::CROSSFADER), manual);

            let mut ramp = AutoCrossfade::default();
            for target in [1.0f32, -1.0] {
                ramp.start(target);
                let mut value = -target;
                let mut ticks = 0;
                while let Some(next) = ramp.update(value, 1.0 / 30.0) {
                    let step = (next - value) * target;
                    assert!(
                        step > 0.0 && step <= 0.2,
                        "ramp should step smoothly toward {target}: {value} -> {next} (tick {ticks})"
                    );
                    value = next;
                    ticks += 1;
                    assert!(ticks < 100, "ramp should finish");
                }
                assert_eq!(value, target, "ramp should park exactly on its deck");
                assert_eq!(ramp.target(), None);
                assert!((40..=50).contains(&ticks), "1.5 s at 30 Hz, got {ticks}");
            }

            ramp.start(-1.0);
            let next = ramp.update(0.0, 1.0 / 30.0).unwrap();
            assert!(next < 0.0);
            // A direct write that differs from our last ramp value is a manual takeover.
            assert_eq!(ramp.update(0.5, 1.0 / 30.0), None);
            assert_eq!(ramp.target(), None);

            ramp.start(-1.0);
            ramp.cancel();
            assert_eq!(ramp.update(0.0, 1.0 / 30.0), None);
            assert_eq!(ramp.target(), None);
        }

        // Live settings and meters clamp out of range and non finite values.
        {
            assert_eq!(sanitize_live_buf_ms(0.0), 15.0);
            assert_eq!(sanitize_live_buf_ms(200.0), 80.0);
            assert_eq!(sanitize_live_buf_ms(f32::NAN), 25.0);
            assert_eq!(sanitize_live_hpf_hz(-5.0), 0.0);
            assert_eq!(sanitize_live_hpf_hz(f32::NAN), 0.0);
            assert_eq!(sanitize_live_hpf_hz(5.0), 20.0);
            assert_eq!(sanitize_live_hpf_hz(500.0), 150.0);
            assert_eq!(sanitize_live_width_pct(-1.0), 0.0);
            assert_eq!(sanitize_live_width_pct(101.0), 100.0);
            assert_eq!(sanitize_live_width_pct(f32::INFINITY), 100.0);
            assert_eq!(live_hpf_text(0.0), "OFF");
            assert_eq!(live_hpf_text(35.0), "35 Hz");

            assert_eq!(live_input_meter_decay(0.0, 1.8, 1.0 / 30.0), 1.0);
            assert!((live_input_meter_decay(1.0, 0.0, 1.0 / 30.0) - 0.82).abs() < 1.0e-6);
            assert!((live_input_meter_decay(0.5, f32::NAN, 1.0 / 30.0) - 0.41).abs() < 1.0e-6);
            assert!((live_input_meter_decay(0.5, -1.0, 1.0 / 30.0) - 0.41).abs() < 1.0e-6);
            assert_eq!(live_input_meter_decay(0.2, 0.75, 1.0 / 30.0), 0.75);
        }

        // Global stop clears runaway fx and keeps user settings.
        {
            let store = ParamStore::new();
            for id in [
                ParamId::SIREN_TRIGGER,
                ParamId::SIREN_LATCH,
                ParamId::ECHO_PUNCH,
                ParamId::REVERB_PUNCH,
            ] {
                store.set_bool(id, true);
            }
            store.set(ParamId::CROSSFADER, 0.25);
            store.set(ParamId::MASTER_GAIN, 3.5);
            store.set(ParamId::DECK_B_GAIN, -4.0);
            store.set(ParamId::SIREN_PITCH_HZ, 640.0);
            let pitch = store.get(ParamId::SIREN_PITCH_HZ);

            stop_latched_fx(&store);
            for id in [
                ParamId::SIREN_TRIGGER,
                ParamId::SIREN_LATCH,
                ParamId::ECHO_PUNCH,
                ParamId::REVERB_PUNCH,
            ] {
                assert!(!store.get_bool(id), "{} must be cleared", id.name());
            }
            // User settings, gains and FX tuning are preserved.
            assert_eq!(store.get(ParamId::CROSSFADER), 0.25);
            assert_eq!(store.get(ParamId::MASTER_GAIN), 3.5);
            assert_eq!(store.get(ParamId::DECK_B_GAIN), -4.0);
            assert_eq!(store.get(ParamId::SIREN_PITCH_HZ), pitch);
        }

        // Global stop shortcut requires shift and plain backspace is free.
        {
            let map = slktr_core::actions::KeybindMap::default();
            let runs_stop = |key: Key, mods: rune::Mods| {
                key_chord(&KeyEvent { key, mods }, None).and_then(|chord| map.action_for(chord))
                    == Some(ActionId::GlobalStop)
            };
            let shift = rune::Mods {
                shift: true,
                ..Default::default()
            };
            assert!(runs_stop(Key::Backspace, shift));
            assert!(!runs_stop(Key::Backspace, rune::Mods::default()));
            assert!(!runs_stop(Key::Delete, shift));
            assert!(!runs_stop(Key::Delete, rune::Mods::default()));
            for extra in [
                rune::Mods {
                    ctrl: true,
                    ..shift
                },
                rune::Mods { alt: true, ..shift },
                rune::Mods { cmd: true, ..shift },
                rune::Mods {
                    logo: true,
                    ..shift
                },
            ] {
                assert!(!runs_stop(Key::Backspace, extra));
            }
        }

        // Single deck preset keeps deck b lock and kills guard 5 to 8.
        {
            let mut state = State::new();
            state.settings.layout = LayoutMode::SingleDeck;
            state.visible_single_deck = 1;
            state.crate_deck = 1;
            state.sync_single_deck_audio();
            assert!(state.params.get_bool(ParamId::SINGLE_DECK_MODE));
            assert_eq!(state.engine.single_deck_side(), 1);
            assert_eq!(state.params.get(ParamId::CROSSFADER), 1.0);

            let preset_count = factory_presets().len();
            for index in 0..preset_count {
                state.apply_factory_preset(index);
                assert_eq!(state.visible_single_deck, 1);
                assert!(
                    state.params.get_bool(ParamId::SINGLE_DECK_MODE),
                    "factory preset {index} must keep the 1-Deck lock active"
                );
                assert_eq!(
                    state.engine.single_deck_side(),
                    1,
                    "factory preset {index} must lock visible Deck B"
                );
                assert_eq!(
                    state.params.get(ParamId::CROSSFADER),
                    1.0,
                    "factory preset {index} must keep Deck B's crossfader side"
                );
            }

            for visible in [1, 0] {
                state.visible_single_deck = visible;
                state.crate_deck = visible;
                state.sync_single_deck_audio();
                for key in ["5", "6", "7", "8"] {
                    let mut tx = Tx::default();
                    assert!(on_key(
                        &mut state,
                        &KeyEvent {
                            key: Key::Text(key.into()),
                            mods: rune::Mods::default(),
                        },
                        &mut tx
                    ));
                }
                assert_eq!(
                    state.status.en(),
                    "Deck B band kills are hidden in 1-Deck mode.",
                    "keys 5-8 report the guard instead of touching deck kills"
                );
                for deck in 0..2 {
                    for index in 0..4 {
                        assert!(
                            !state.params.get_bool(ParamId::BAND_KILLS[deck][index]),
                            "Deck {deck} band {index} kill must remain off"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn close_is_guarded_while_anything_is_active() {
        // Close guard is quiet when idle and lists every active source.
        {
            let idle = close_activity_reasons_for(
                Locale::En,
                [false; 2],
                [false; 2],
                false,
                CloseRecordingState::Idle,
            );
            assert!(idle.is_empty());
            assert_eq!(exit_confirm_detail(Locale::En, &idle), EXIT_CONFIRM_CLEAN);

            let cases = [
                (
                    [true, false],
                    [false; 2],
                    false,
                    CloseRecordingState::Idle,
                    "Deck A is playing.",
                ),
                (
                    [false, true],
                    [false; 2],
                    false,
                    CloseRecordingState::Idle,
                    "Deck B is playing.",
                ),
                (
                    [false; 2],
                    [true, false],
                    false,
                    CloseRecordingState::Idle,
                    "Deck A live input is active.",
                ),
                (
                    [false; 2],
                    [false, true],
                    false,
                    CloseRecordingState::Idle,
                    "Deck B live input is active.",
                ),
                (
                    [false; 2],
                    [false; 2],
                    true,
                    CloseRecordingState::Idle,
                    "Sampler loops are playing.",
                ),
            ];
            for (playing, live, loops, recording, expected) in cases {
                let reasons =
                    close_activity_reasons_for(Locale::En, playing, live, loops, recording);
                assert_eq!(reasons, vec![expected]);
                let detail = exit_confirm_detail(Locale::En, &reasons);
                assert_eq!(detail, expected);
                assert_ne!(detail, EXIT_CONFIRM_CLEAN);
            }

            // Recording wording is explicit and distinct between active capture and unsaved take.
            let capturing = close_activity_reasons_for(
                Locale::En,
                [false; 2],
                [false; 2],
                false,
                CloseRecordingState::Capturing,
            );
            assert_eq!(capturing, [CLOSE_CAPTURING]);
            let unsaved = close_activity_reasons_for(
                Locale::En,
                [false; 2],
                [false; 2],
                false,
                CloseRecordingState::Unsaved,
            );
            assert_eq!(unsaved, [CLOSE_UNSAVED]);

            // Every non-idle recording UI state maps to the right warning class.
            assert_eq!(
                CloseRecordingState::from_ui(&RecordingUi::Idle),
                CloseRecordingState::Idle
            );
            assert_eq!(
                CloseRecordingState::from_ui(&RecordingUi::Capturing(7)),
                CloseRecordingState::Capturing
            );
            for ui in [RecordingUi::Finishing, RecordingUi::Pending(1)] {
                let state = CloseRecordingState::from_ui(&ui);
                assert_eq!(state, CloseRecordingState::Unsaved);
                let reasons =
                    close_activity_reasons_for(Locale::En, [false; 2], [false; 2], false, state);
                assert_eq!(reasons, vec![CLOSE_UNSAVED]);
            }

            let exporting = CloseRecordingState::from_ui(&RecordingUi::Exporting(1));
            let reasons =
                close_activity_reasons_for(Locale::En, [false; 2], [false; 2], false, exporting);
            assert_eq!(reasons, [CLOSE_EXPORTING]);

            // Combined: every active reason appears in one dialog body.
            let combined = close_activity_reasons_for(
                Locale::En,
                [true, true],
                [true, true],
                true,
                CloseRecordingState::Capturing,
            );
            assert_eq!(combined.len(), 6);
            for expected in [
                "Deck A is playing.",
                "Deck B is playing.",
                "Deck A live input is active.",
                "Deck B live input is active.",
                "Sampler loops are playing.",
                CLOSE_CAPTURING,
            ] {
                assert!(
                    combined.contains(&expected),
                    "missing {expected}: {combined:?}"
                );
            }
            let detail = exit_confirm_detail(Locale::En, &combined);
            assert_eq!(detail.lines().count(), 6);
            assert!(detail.contains(CLOSE_CAPTURING));
        }

        // Close and quit requests defer to exit modal until confirmed.
        {
            let mut show_exit_confirm = false;
            assert_eq!(
                close_request_response(false, &mut show_exit_confirm),
                CloseResponse::Defer
            );
            assert!(show_exit_confirm, "window close must open the in-app modal");

            // Repeated close requests while the modal is open stay deferred and keep it open.
            assert_eq!(
                close_request_response(false, &mut show_exit_confirm),
                CloseResponse::Defer
            );
            assert!(show_exit_confirm);

            // Once the user confirmed EXIT, the close proceeds without prompting again.
            show_exit_confirm = false;
            assert_eq!(
                close_request_response(true, &mut show_exit_confirm),
                CloseResponse::Close
            );
            assert!(!show_exit_confirm);

            let mut show_exit_confirm = false;
            assert_eq!(
                quit_request_response(false, &mut show_exit_confirm),
                QuitResponse::Defer
            );
            assert!(show_exit_confirm);
            show_exit_confirm = false;
            assert_eq!(
                quit_request_response(true, &mut show_exit_confirm),
                QuitResponse::Quit
            );
            assert!(!show_exit_confirm);
        }
    }

    #[test]
    fn presets_and_keybinds_change_only_when_confirmed() {
        if run_isolated_test("presets_and_keybinds_change_only_when_confirmed") {
            return;
        }

        // Live quick preset recall save and reset transitions.
        {
            for deck_presets in &LIVE_INPUT_PRESETS {
                let presets = *deck_presets;
                for (slot, preset) in presets.iter().enumerate() {
                    assert_eq!(
                        live_preset_match(
                            &presets,
                            preset.buf_ms,
                            preset.hpf_hz,
                            preset.width_pct,
                            preset.riaa
                        ),
                        Some(slot)
                    );
                }
                assert_eq!(
                    live_preset_match(&presets, 25.0, 0.0, 100.0, false),
                    Some(3),
                    "the default settings activate RAW / LINE"
                );
                assert_eq!(live_preset_match(&presets, 45.0, 35.0, 100.0, false), None);
                assert_eq!(live_preset_match(&presets, 45.0, 0.0, 0.0, false), None);
            }
            assert_eq!(
                live_preset_values_text(45.0, 0.0, 100.0, false),
                "45 ms · OFF · 100%"
            );
            assert_eq!(
                live_preset_values_text(20.0, 35.0, 100.0, false),
                "20 ms · 35 Hz · 100%"
            );
            assert_eq!(
                live_preset_values_text(15.0, 100.0, 0.0, false),
                "15 ms · 100 Hz · 0%"
            );

            let mut presets = LIVE_INPUT_PRESETS[0];
            let mut active = Some(3);
            let mut armed = false;
            let recalled = press_live_preset_state(
                &mut presets,
                &mut active,
                &mut armed,
                1,
                (25.0, 0.0, 100.0, false),
            )
            .unwrap();
            assert_eq!(
                recalled,
                LivePresetPress::Recalled(LiveInputPreset {
                    label: "VINYL / DECK",
                    buf_ms: 20.0,
                    hpf_hz: 35.0,
                    width_pct: 100.0,
                    riaa: false,
                })
            );
            assert_eq!(active, Some(1));
            assert!(!armed);

            assert!(toggle_live_save_armed(&mut armed, true));
            assert!(armed);
            let stored = press_live_preset_state(
                &mut presets,
                &mut active,
                &mut armed,
                0,
                (70.0, 120.0, 0.0, false),
            )
            .unwrap();
            assert_eq!(
                stored,
                LivePresetPress::Stored(LiveInputPreset {
                    label: "STREAM / CABLE",
                    buf_ms: 70.0,
                    hpf_hz: 120.0,
                    width_pct: 0.0,
                    riaa: false,
                })
            );
            assert_eq!(presets[0].label, "STREAM / CABLE");
            assert_eq!(active, Some(0));
            assert!(!armed, "saving disarms overwrite mode");
            assert_eq!(
                live_preset_match(&presets, 70.0, 120.0, 0.0, false),
                Some(0)
            );

            assert!(toggle_live_save_armed(&mut armed, true));
            let sanitized = press_live_preset_state(
                &mut presets,
                &mut active,
                &mut armed,
                2,
                (5.0, 5.0, 999.0, false),
            )
            .unwrap();
            assert_eq!(
                sanitized,
                LivePresetPress::Stored(LiveInputPreset {
                    label: "MIC / MC",
                    buf_ms: 15.0,
                    hpf_hz: 20.0,
                    width_pct: 100.0,
                    riaa: false,
                })
            );
            assert_eq!(
                press_live_preset_state(
                    &mut presets,
                    &mut active,
                    &mut armed,
                    4,
                    (25.0, 0.0, 100.0, false)
                ),
                None
            );
            assert!(toggle_live_save_armed(&mut armed, true));
            assert!(armed);
            assert!(!toggle_live_save_armed(&mut armed, false));
            assert!(!armed, "switching to FILE disarms preset overwrite");

            // Flat defaults match RAW / LINE, yet RESET must leave every badge inactive.
            assert_eq!(
                live_preset_match(
                    &LIVE_INPUT_PRESETS[0],
                    LIVE_FLAT_BUF_MS,
                    LIVE_FLAT_HPF_HZ,
                    LIVE_FLAT_WIDTH_PCT,
                    false
                ),
                Some(3)
            );
            let resolved =
                reset_live_controls_state(0.0, 25.0, 0.0, 100.0, false, Some(3)).unwrap();
            assert_eq!(resolved, (0.0, 25.0, 0.0, 100.0, false, None));
            assert_eq!(
                resolved.5, None,
                "RESET must not auto-reselect the matching RAW / LINE preset"
            );

            // Any non-flat knob also resets back to flat defaults and clears selection.
            let custom = reset_live_controls_state(6.0, 45.0, 35.0, 40.0, false, Some(0)).unwrap();
            assert_eq!(custom, (0.0, 25.0, 0.0, 100.0, false, None));

            // RESET never mutates stored preset slots.
            let mut presets = LIVE_INPUT_PRESETS[0];
            presets[1] = LiveInputPreset {
                label: "VINYL / DECK",
                buf_ms: 33.0,
                hpf_hz: 50.0,
                width_pct: 65.0,
                riaa: false,
            };
            let before = presets;
            let _ = reset_live_controls_state(6.0, 45.0, 35.0, 40.0, false, Some(1)).unwrap();
            assert_eq!(presets, before);

            assert!(!live_reset_available_state(
                0.0, 25.0, 0.0, 100.0, false, None
            ));
            assert!(
                live_reset_available_state(0.0, 25.0, 0.0, 100.0, false, Some(3)),
                "a selected preset enables RESET even at flat knob values"
            );
            for (gain, buf, hpf, width) in [
                (1.0, 25.0, 0.0, 100.0),
                (0.0, 30.0, 0.0, 100.0),
                (0.0, 25.0, 35.0, 100.0),
                (0.0, 25.0, 0.0, 50.0),
            ] {
                assert!(live_reset_available_state(
                    gain, buf, hpf, width, false, None
                ));
                assert_eq!(
                    reset_live_controls_state(gain, buf, hpf, width, false, None),
                    Some((0.0, 25.0, 0.0, 100.0, false, None))
                );
            }
            assert_eq!(
                reset_live_controls_state(0.0, 25.0, 0.0, 100.0, false, None),
                None
            );
            assert_eq!(
                reset_live_controls_state(0.0, 25.0, 0.0, 100.0, false, Some(3)),
                Some((0.0, 25.0, 0.0, 100.0, false, None))
            );
        }

        // Gap 25: one careless SAVE used to replace the User preset, and so did NEW and EXPORT.
        {
            let dir = TempDir::new("user-preset");
            let saved = || {
                let preset = preset::load_default_preset().unwrap().expect("saved");
                preset.parameters["echo_feedback"]
            };
            let mut state = State::new();
            let feedback = |state: &State, value| state.params.set(ParamId::ECHO_FEEDBACK, value);
            feedback(&state, 0.25);
            state.request_preset_save();
            assert!(state.confirmation().is_none(), "nothing to replace yet");
            assert_eq!(saved(), 0.25);

            feedback(&state, 0.5);
            state.request_preset_save();
            assert_eq!(state.confirmation(), Some(&PendingModal::ReplaceUserPreset));
            state.resolve_preset_save(false);
            assert_eq!(saved(), 0.25, "CANCEL keeps it");

            state.export_preset_to(&dir.0.join("exported.json"));
            state.create_new_preset_at(&dir.0.join("new.json"));
            assert_eq!(saved(), 0.25, "other files leave it alone");
            assert_eq!(state.sound_preset_label(), "new");

            feedback(&state, 0.75);
            state.request_preset_save();
            state.resolve_preset_save(true);
            assert_eq!(saved(), 0.75);
            assert!(state.confirmation().is_none());
        }

        // A used key waits for swap before anything changes.
        {
            let mut state = State::new();
            state.settings.keybinds.reset_all();
            state.open_settings(ui::settings::SettingsTab::Keybinds);
            let none = rune::Mods::default();
            let space = KeyChord::new(KeyCode::Space);
            let record = KeyChord::new(KeyCode::M);

            state.arm_keybind(ActionId::ToggleRecord);
            assert!(press(&mut state, Key::Text(" ".into()), none));
            assert_eq!(
                state.keybind_conflict,
                Some((ActionId::ToggleRecord, space, ActionId::PlayPause))
            );
            assert_eq!(
                state.settings.keybinds.chord_for(ActionId::ToggleRecord),
                Some(record)
            );
            state.swap_keybind_conflict();
            let map = &state.settings.keybinds;
            assert_eq!(map.chord_for(ActionId::ToggleRecord), Some(space));
            assert_eq!(map.chord_for(ActionId::PlayPause), Some(record));
            assert_eq!(state.keybind_conflict, None);

            // Escape gives up the capture and leaves Settings open.
            state.arm_keybind(ActionId::TapTempo);
            assert!(press(&mut state, Key::Escape, none));
            assert_eq!(state.keybind_capture, None);
            assert!(state.settings_open());
            state.arm_keybind(ActionId::TapTempo);
            assert!(press(&mut state, Key::Backspace, none));
            assert_eq!(state.settings.keybinds.chord_for(ActionId::TapTempo), None);

            let saved = preset::load_settings().unwrap().unwrap();
            assert_eq!(saved.keybinds, state.settings.keybinds);
        }
    }

    #[test]
    fn autodj_preloads_takes_over_and_flips_when_complete() {
        if run_isolated_test("autodj_preloads_takes_over_and_flips_when_complete") {
            return;
        }

        // Phase3b autodj preloads paused deck and next triggers immediately.
        {
            let dir = TempDir::new("autodj-next");
            // Short 2.0 s WAVs sit inside the outro window immediately without waiting for seek.
            let track_a = dir.tone("track-a.wav", 2);
            let track_b_paused = dir.tone("track-b-paused.wav", 2);
            let track_next = dir.tone("track-next.wav", 2);

            let mut state = State::new();
            state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
            state.params.set_bool(ParamId::DECK_LOOPS[0], true);
            state.params.set_bool(ParamId::DECK_LOOPS[1], false);
            state.library = library::LibraryState::new();
            state.library.entries = vec![
                CrateEntry::from_path(track_a.clone()).unwrap(),
                CrateEntry::from_path(track_b_paused.clone()).unwrap(),
                CrateEntry::from_path(track_next.clone()).unwrap(),
            ];
            state.library.toggle_prepare(&track_a);
            state.library.toggle_prepare(&track_b_paused);
            state.rebuild_library_cache();
            state.request_stop();
            state.pad_loop_mask = 3;
            state.resolve_stop(false);
            assert_eq!(state.pad_loop_mask, 3);
            state.request_stop();
            state.resolve_stop(true);
            assert_eq!(state.pad_loop_mask, 0);
            assert!(!state.stop_pending());
            state.library.clear_prepare();
            state.library.toggle_prepare(&track_next);
            state.rebuild_library_cache();

            // Load track A (playing) and track B (paused) so opposite deck is occupied but paused.
            state.load_track(0, track_a.clone());
            state.load_track_internal(1, track_b_paused.clone());
            state.wait_for_deck_loads();
            state.engine.play_deck(0);
            state.engine.pause_deck(1);
            state.deck_playing = [true, false];

            // With LOOP active, AUTO reports the concise block reason instead of failing silently.
            state.toggle_auto_dj();
            assert_eq!(
                state.autodj.block_reason(&state),
                Some(TextKey::AutodjLoopActive)
            );
            assert_eq!(state.autodj.next_label(&state).en(), "AUTO: LOOP ACTIVE");

            // Disable LOOP: AUTO overwrites paused Deck B and fires automatically before track end.
            state.params.set_bool(ParamId::DECK_LOOPS[0], false);
            state.autodj.config.length = autodj::TransitionLength::Seconds(2.0);
            let mut dj = std::mem::take(&mut state.autodj);
            dj.tick(&mut state, 0.05);
            state.autodj = dj;
            assert_eq!(state.autodj.phase(), autodj::AutoDjPhase::Preloading);

            state.wait_for_deck_loads();
            let mut dj = std::mem::take(&mut state.autodj);
            dj.tick(&mut state, 0.05);
            state.autodj = dj;
            assert!(
                matches!(
                    state.autodj.phase(),
                    autodj::AutoDjPhase::Transitioning {
                        source_deck: 0,
                        target_deck: 1,
                        ..
                    }
                ),
                "AUTO should fire transition automatically onto overwritten paused Deck B"
            );
            assert_eq!(
                state.deck_track_paths[1].as_deref(),
                Some(track_next.as_path())
            );

            // Now test immediate NEXT trigger with AUTO off and an EMPTY PREPARE queue (even while
            // the PREPARE sidebar view is selected): AutoDJ must continue seamlessly from the library.
            state.disengage_manual_override();
            state.engine.play_deck(0);
            state.engine.pause_deck(1);
            state.deck_playing = [true, false];
            state.library.played_tracks.clear();
            state.library.clear_prepare();
            state.library_select_sidebar(track_meta::LibrarySidebarSelection::Prepare);
            state.rebuild_library_cache();

            state.trigger_autodj_next();
            assert_eq!(state.autodj.phase(), autodj::AutoDjPhase::Preloading);
            state.wait_for_deck_loads();
            let mut dj = std::mem::take(&mut state.autodj);
            dj.tick(&mut state, 0.05);
            state.autodj = dj;
            assert!(
                matches!(
                    state.autodj.phase(),
                    autodj::AutoDjPhase::Transitioning {
                        source_deck: 0,
                        target_deck: 1,
                        ..
                    }
                ),
                "NEXT should immediately transition once async preload finishes"
            );
        }

        // Phase3e autodj quantized next swap takeover and badges.
        {
            let dir = TempDir::new("autodj-badges");

            let track_a = dir.tone("track-a.wav", 16);
            let track_b = dir.tone("track-b.wav", 16);
            let track_c = dir.tone("track-c.wav", 16);
            let track_d = dir.tone("track-d.wav", 16);

            let mut state = State::new();
            state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
            state.params.set(ParamId::CROSSFADER, -1.0);
            state.library = library::LibraryState::new();
            state.library.entries = vec![
                CrateEntry::from_path(track_a.clone()).unwrap(),
                CrateEntry::from_path(track_b.clone()).unwrap(),
                CrateEntry::from_path(track_c.clone()).unwrap(),
                CrateEntry::from_path(track_d.clone()).unwrap(),
            ];
            state.library.toggle_prepare(&track_b);
            state.library.toggle_prepare(&track_c);
            state.library.toggle_prepare(&track_d);
            state.rebuild_library_cache();

            // Load Deck A (playing) and Deck B (paused with track_b).
            state.load_track(0, track_a.clone());
            state.load_track_internal(1, track_b.clone());
            state.wait_for_deck_loads();
            state.engine.play_deck(0);
            state.engine.pause_deck(1);
            state.deck_playing = [true, false];

            // Attach a valid 120 BPM beatgrid to Deck A and stage ClockFrame with bar phase = 0.25.
            let fp = FileFingerprint::default();
            let mut analysis_a = TrackAnalysis::new(fp);
            analysis_a.set_bpm(120.0, 0.95);
            analysis_a.beat_grid = track_meta::BeatGrid::constant(120.0, 0.0);
            state.analysis_cache.insert(track_a.clone(), fp, analysis_a);
            state.staged_clock = Some(ClockFrame {
                available: true,
                active_master: 0,
                master_bpm: 120.0,
                master_beat_phase: 0.0,
                master_bar_phase: 0.25,
                deck_bpm: [120.0, 0.0],
                deck_beat_phase: [0.0, 0.0],
                deck_bar_phase: [0.25, 0.0],
                deck_phase_available: [true, false],
                ..ClockFrame::default()
            });

            // Before AUTO ON: queue badge is Next, auto_owns_crossfader is false.
            let visual_off = state.autodj_visual_state();
            assert_eq!(visual_off.queue_badge, autodj::QueuePreloadBadge::Next);
            assert!(!visual_off.auto_owns_crossfader);

            // Enable AUTO: mix_out bounds valid, crossfader owned, READY [B] & UP NEXT on Deck B.
            state.toggle_auto_dj();
            let visual_on = state.autodj_visual_state();
            assert!(visual_on.auto_owns_crossfader);
            assert_eq!(
                visual_on.sweep_direction,
                Some(autodj::CrossfadeDirection::AToB)
            );
            let marker = visual_on.mix_out.expect("mix_out marker while AUTO is ON");
            assert_eq!(marker.deck, 0);
            assert!((0.0..=1.0).contains(&marker.position));
            assert_eq!(visual_on.queue_badge, autodj::QueuePreloadBadge::Ready(1));
            assert_eq!(visual_on.up_next_deck, Some(1));

            // 1) Left-click NEXT on live deck (Deck A) arms 1-bar quantized transition; clicking again cancels.
            state.deck_next_press(0);
            let armed = state.autodj_visual_state();
            assert_eq!(
                armed.deck_next[0],
                autodj::NextArmState::ArmedWaitingDownbeat
            );
            assert_eq!(armed.countdown_beat, Some(3));
            assert!(!state.autodj.is_transitioning());

            state.deck_next_press(0);
            assert_eq!(
                state.autodj_visual_state().deck_next[0],
                autodj::NextArmState::Idle
            );

            // 2) Left-click NEXT on standby deck (Deck B) arms quantized transition; wrapping bar phase fires mix.
            state.deck_next_press(1);
            assert_eq!(
                state.autodj_visual_state().deck_next[1],
                autodj::NextArmState::ArmedWaitingDownbeat
            );
            if let Some(clock) = state.staged_clock.as_mut() {
                clock.deck_bar_phase[0] = 0.02; // wrapped across downbeat
            }
            let mut dj = std::mem::take(&mut state.autodj);
            dj.tick_with_ended(&mut state, 0.05, [false, false]);
            state.autodj = dj;
            assert!(state.autodj.is_transitioning());
            assert_eq!(
                state.autodj_visual_state().deck_next[1],
                autodj::NextArmState::Mixing
            );

            // 3) Manual crossfader touch via mouse immediately releases AUTO & emits AUTO: MANUAL TAKEOVER.
            state.handle_manual_crossfader_touch();
            assert!(!state.autodj.is_transitioning());
            assert!(!state.autodj_visual_state().auto_owns_crossfader);
            assert_eq!(state.status.en(), "AUTO: MANUAL TAKEOVER");
            assert_eq!(
                state.autodj.footer_status(&state),
                Some((TextKey::AutodjTakeover.into(), true))
            );

            // 4) Right-click standby NEXT swaps preloaded track without firing a mix.
            state.engine.play_deck(0);
            state.engine.pause_deck(1);
            state.deck_playing = [true, false];
            state.params.set(ParamId::CROSSFADER, -1.0);
            state.toggle_auto_dj();
            let before_swap = state.deck_track_paths[1].clone();
            state.deck_next_swap(1);
            assert!(!state.autodj.is_transitioning());
            state.wait_for_deck_loads();
            let mut dj = std::mem::take(&mut state.autodj);
            dj.tick_with_ended(&mut state, 0.05, [false, false]);
            state.autodj = dj;
            assert_ne!(state.deck_track_paths[1], before_swap);
            assert!(!state.autodj.is_transitioning());
            assert_eq!(
                state.autodj_visual_state().queue_badge,
                autodj::QueuePreloadBadge::Ready(1)
            );

            // 5) Manual crossfader touch via MIDI CC also disengages AUTO & emits AUTO: MANUAL TAKEOVER.
            let cc = MidiEvent::Control {
                channel: 0,
                controller: 7,
                value: 64,
            };
            state.mapping.learn_binding(ParamId::CROSSFADER, cc);
            let soft_takeover = state.settings.midi.soft_takeover;
            let resolved = state
                .mapping
                .resolve(
                    cc,
                    &state.params,
                    Some(&mut state.midi_host.soft_takeover),
                    soft_takeover,
                )
                .expect("crossfader binding resolves");
            assert!(resolved.accepted());
            if let Some(mapped) = resolved.mapped_param() {
                state.apply_midi_override_for_param(mapped);
            }
            assert!(matches!(
                state.mapping.apply(&resolved, &state.params),
                Dispatch::Handled
            ));
            assert!(!state.autodj_visual_state().auto_owns_crossfader);
            assert_eq!(state.status.en(), "AUTO: MANUAL TAKEOVER");

            // 6) Track without BPM/beatgrid fires immediately with zero downbeat wait.
            state.analysis_cache.clear();
            state.staged_clock = Some(ClockFrame::default());
            state.engine.play_deck(0);
            state.engine.pause_deck(1);
            state.deck_playing = [true, false];
            state.params.set(ParamId::CROSSFADER, -1.0);
            state.toggle_auto_dj();
            state.deck_next_press(0);
            assert!(
                state.autodj.is_transitioning(),
                "no-BPM track must fire immediately when target is ready"
            );
        }

        // Phase1 handoff one shot and mix rejection status.
        {
            let dir = TempDir::new("handoff");
            let track_a = dir.tone("track-a.wav", 2);
            let track_b = dir.tone("track-b.wav", 2);

            let mut state = State::new();
            state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
            state.params.set(ParamId::CROSSFADER, -1.0);
            state.staged_clock = Some(ClockFrame::default());
            state.analysis_cache.clear();
            state.library = library::LibraryState::new();
            state.library.entries = vec![
                CrateEntry::from_path(track_a.clone()).unwrap(),
                CrateEntry::from_path(track_b.clone()).unwrap(),
            ];
            state.rebuild_library_cache();

            state.load_track(0, track_a.clone());
            state.load_track_internal(1, track_b.clone());
            state.wait_for_deck_loads();
            state.engine.play_deck(0);
            state.engine.pause_deck(1);
            state.deck_playing = [true, false];
            assert!(!state.autodj.config.auto_enabled);

            let deck_a_before = state.deck_track_paths[0].clone();
            state.deck_next_press(0);
            assert!(
                matches!(
                    state.autodj.phase(),
                    autodj::AutoDjPhase::Transitioning {
                        source_deck: 0,
                        target_deck: 1,
                        ..
                    }
                ),
                "one-shot handoff should transition A->B, got {:?}",
                state.autodj.phase()
            );
            assert!(state.autodj.is_transitioning());
            assert_eq!(
                state.deck_track_paths[0], deck_a_before,
                "one-shot handoff must never clobber the source deck"
            );
            assert_eq!(
                state.deck_track_paths[1].as_deref(),
                Some(track_b.as_path())
            );
            assert!(
                !state.autodj.config.auto_enabled,
                "one-shot handoff leaves AUTO off"
            );

            // An armed MIX trigger rejected while transitioning reports a readable status reason.
            state.autodj.config.mix_armed = true;
            state.status.clear();
            state.start_auto_crossfade(1.0);
            assert!(
                state.status.en().starts_with("MIX:") && !state.status.is_empty(),
                "rejected MIX trigger must publish a status reason, got {:?}",
                state.status.en()
            );
            assert!(
                state.autodj.is_transitioning(),
                "rejected MIX must not disturb the handoff"
            );
            state.autodj.config.mix_armed = false;

            // Tick through transition completion, then poll post-mute cleanup like the UI loop
            // does until the mixer confirms the outgoing deck is silent.
            let mut dj = std::mem::take(&mut state.autodj);
            dj.tick_with_ended(&mut state, 10.0, [false, false]);
            state.autodj = dj;
            assert_eq!(
                state.autodj.phase(),
                autodj::AutoDjPhase::CleaningUp {
                    source_deck: 0,
                    target_deck: 1
                }
            );
            let cleanup_deadline = std::time::Instant::now() + Duration::from_secs(2);
            loop {
                let mut dj = std::mem::take(&mut state.autodj);
                dj.tick_with_ended(&mut state, 0.0, [false, false]);
                state.autodj = dj;
                if !state.engine.is_playing_deck(0) && !state.deck_playing[0] {
                    break;
                }
                assert!(
                    std::time::Instant::now() < cleanup_deadline,
                    "cleanup should pause the outgoing deck once the mixer is silent"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(!state.autodj.is_transitioning());
            assert_eq!(state.deck_track_paths[0], deck_a_before);

            // Remaining in manual control must not schedule another transition.
            let mut dj = std::mem::take(&mut state.autodj);
            dj.tick_with_ended(&mut state, 1.0, [false, false]);
            state.autodj = dj;
            assert_eq!(state.autodj.phase(), autodj::AutoDjPhase::Idle);
            assert!(!state.autodj.is_transitioning());
            assert!(!state.autodj.config.auto_enabled);
            assert_eq!(state.deck_track_paths[0], deck_a_before);
            assert_eq!(
                state.deck_track_paths[1].as_deref(),
                Some(track_b.as_path())
            );
        }

        // Phase1 single deck mix and auto use the shadow deck and flip only when complete.
        {
            let dir = TempDir::new("shadow");
            let track_a = dir.tone("track-a.wav", 2);
            let track_b = dir.tone("track-b.wav", 2);

            // AUTO reaches the same transition without a button press; MIX is followed to its end.
            for auto in [true, false] {
                let mut state = State::new();
                state.set_layout(LayoutMode::SingleDeck);
                assert_eq!(state.visible_single_deck, 0);
                state.analysis_cache.clear();
                state.staged_clock = Some(ClockFrame::default());
                state.library = library::LibraryState::new();
                let mut entry_b = CrateEntry::from_path(track_b.clone()).unwrap();
                entry_b.title = "Track B".into();
                state.library.entries =
                    vec![CrateEntry::from_path(track_a.clone()).unwrap(), entry_b];
                state.library.toggle_prepare(&track_b);
                state.rebuild_library_cache();

                state.load_track(0, track_a.clone());
                state.wait_for_deck_loads();
                state.engine.play_deck(0);
                state.engine.pause_deck(1);
                state.deck_playing = [true, false];
                state.autodj.config.auto_enabled = auto;
                assert_eq!(
                    state.autodj.block_reason(&state),
                    None,
                    "the 1-Deck layout must not block AUTO"
                );
                if auto {
                    state.step_autodj(0.05, [false, false]);
                } else {
                    state.mix_button_press();
                }
                state.wait_for_deck_loads();
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                while !state.autodj.is_transitioning() {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "shadow deck preload should start a one-shot transition"
                    );
                    state.step_autodj(0.05, [false, false]);
                    std::thread::sleep(Duration::from_millis(5));
                }

                assert_eq!(
                    state.visible_single_deck, 0,
                    "1-Deck must stay on outgoing Deck A during the shadow transition"
                );
                if auto {
                    continue;
                }
                assert!(
                    !state.params.get_bool(ParamId::SINGLE_DECK_MODE),
                    "shadow transition must unlock the audio crossfader"
                );
                let mix = state
                    .autodj_visual_state()
                    .single_deck_mix
                    .expect("active shadow mix telemetry");
                assert_eq!(mix.incoming_title.as_deref(), Some("Track B"));
                assert!((0.0..=1.0).contains(&mix.progress));
                let progress_before = mix.progress;

                state.step_autodj(0.5, [false, false]);
                let mix = state
                    .autodj_visual_state()
                    .single_deck_mix
                    .expect("shadow mix remains active after progress tick");
                assert!(
                    mix.progress > progress_before && (0.0..=1.0).contains(&mix.progress),
                    "shadow mix progress should advance within 0..=1, got {} -> {}",
                    progress_before,
                    mix.progress
                );
                assert_eq!(mix.incoming_title.as_deref(), Some("Track B"));

                state.set_layout(LayoutMode::DualDeck);
                state.set_layout(LayoutMode::SingleDeck);
                assert!(
                    state.autodj.is_transitioning(),
                    "mid-transition layout toggle must not interrupt the shadow mix"
                );
                assert_eq!(state.visible_single_deck, 0);

                state.step_autodj(10.0, [false, false]);
                assert_eq!(
                    state.visible_single_deck, 0,
                    "1-Deck must not flip before post-mute cleanup finishes"
                );
                let cleanup_deadline = std::time::Instant::now() + Duration::from_secs(5);
                while state.autodj.is_cleanup_pending() || state.engine.is_playing_deck(0) {
                    assert!(
                        std::time::Instant::now() < cleanup_deadline,
                        "post-mute cleanup should finish and pause the outgoing deck"
                    );
                    state.step_autodj(0.0, [false, false]);
                    std::thread::sleep(Duration::from_millis(2));
                }
                assert_eq!(
                    state.visible_single_deck, 1,
                    "1-Deck flips to incoming Deck B only after cleanup completes"
                );
                assert!(state.autodj_visual_state().single_deck_mix.is_none());
                assert!(state.engine.is_playing_deck(1));
                assert!(
                    state.params.get_bool(ParamId::SINGLE_DECK_MODE),
                    "1-Deck locks the visible deck after the flip"
                );
                assert_eq!(
                    state.engine.single_deck_side(),
                    1,
                    "single-deck audio lock targets visible Deck B"
                );
                assert_eq!(
                    state.params.get(ParamId::CROSSFADER),
                    1.0,
                    "Deck B side stays parked after the 1-Deck flip"
                );
            }
        }
    }

    #[test]
    fn library_queue_and_smart_crates_persist_and_recount() {
        if run_isolated_test("library_queue_and_smart_crates_persist_and_recount") {
            return;
        }

        // Phase3b queue sidebar folder prune and reset library persist.
        {
            let dir = std::env::temp_dir()
                .join(format!("slktr-phase3b-lib-files-{}", std::process::id()));
            let folder_a = dir.join("FolderA");
            let folder_b = dir.join("FolderB");
            std::fs::create_dir_all(&folder_a).unwrap();
            std::fs::create_dir_all(&folder_b).unwrap();
            let file_a = folder_a.join("alpha.wav");
            let file_b = folder_b.join("beta.wav");
            let file_c = folder_b.join("gamma.wav");
            for path in [&file_a, &file_b, &file_c] {
                std::fs::write(path, b"RIFF").unwrap();
            }

            let mut state = State::with_library(Some(LibraryDb::default_path()));
            state.library = library::LibraryState::new();
            state.library.folders = vec![folder_a.clone(), folder_b.clone()];
            state.library.entries = vec![
                CrateEntry::from_path(file_a.clone()).unwrap(),
                CrateEntry::from_path(file_b.clone()).unwrap(),
                CrateEntry::from_path(file_c.clone()).unwrap(),
            ];
            state.library.create_custom_crate("Club");
            state
                .library
                .add_tracks_to_crate("Club", vec![file_a.clone(), file_b.clone()]);
            state.library.toggle_prepare(&file_a);
            state.library.toggle_prepare(&file_b);
            state.library.toggle_prepare(&file_c);
            state.rebuild_library_cache();

            // Queue reorder / remove / clear and sidebar resize / reset.
            state.queue_move(2, -1);
            assert_eq!(
                state.library.prepare,
                vec![file_a.clone(), file_c.clone(), file_b.clone()]
            );
            state.queue_remove(1);
            assert_eq!(state.library.prepare, vec![file_a.clone(), file_b.clone()]);

            state.queue_width = 345.;
            state.commit_queue_width();
            assert_eq!(
                preset::load_settings().unwrap().unwrap().queue_panel_width,
                345
            );
            state.set_sidebar_width_live(340.0);
            assert_eq!(state.effective_sidebar_width(), 340.0);
            state.commit_sidebar_width();
            assert_eq!(state.settings.library_sidebar_width, 340);
            assert_eq!(
                preset::load_settings()
                    .unwrap()
                    .unwrap()
                    .library_sidebar_width,
                340
            );
            state.reset_sidebar_width();
            assert_eq!(
                state.settings.library_sidebar_width,
                preset::SIDEBAR_WIDTH_DEFAULT
            );

            // Removing FolderA prunes file_a from ALL TRACKS, crates, and PREPARE without deleting on disk.
            state.library_action(LibraryAction::RemoveFolder(folder_a.clone()));
            assert!(file_a.exists(), "source file on disk must never be deleted");
            assert!(state.library.entries.iter().all(|e| e.path != file_a));
            assert_eq!(state.library.custom_crates[0].tracks, vec![file_b.clone()]);
            assert_eq!(state.library.prepare, vec![file_b.clone()]);

            // RESET LIBRARY wipes everything cleanly and persists across restart.
            state.reset_library();
            wait_for_library_job(&mut state);
            assert!(state.library.entries.is_empty());
            assert!(state.library.folders.is_empty());
            assert!(state.library.custom_crates.is_empty());
            assert!(state.library.prepare.is_empty());
            assert!(state.analysis_cache.is_empty());
            drop(state);

            let LibrarySnapshot {
                library: saved,
                analysis: saved_analysis,
                ..
            } = LibraryDb::open(&LibraryDb::default_path())
                .unwrap()
                .load()
                .unwrap();
            assert!(saved.entries.is_empty());
            assert!(saved.folders.is_empty());
            assert!(saved.custom_crates.is_empty());
            assert!(saved.prepare.is_empty());
            assert!(saved_analysis.is_empty());
            let _ = std::fs::remove_dir_all(dir);
        }

        // Smart crate selection composes with search and quick filters.
        {
            use crate::crate_list::MediaKind;
            use crate::smart_crate::{MatchMode, SmartCrate, SmartCrateRule, TextMatchOp};
            use crate::track_meta::MusicalKey;

            let mut state = State::new();
            state.settings.layout = LayoutMode::DualDeck;
            state.visible_single_deck = 0;
            state.crate_deck = 0;
            state.sync_single_deck_audio();
            state.params.set(ParamId::DECK_A_SOURCE, 0.0);
            state.params.set(ParamId::DECK_B_SOURCE, 0.0);
            state.staged_clock = Some(ClockFrame {
                active_master: 0,
                ..ClockFrame::default()
            });
            state.deck_track_paths = [Some(PathBuf::from("staged://reference.wav")), None];
            state.analysis_cache = TrackAnalysisCache::new();
            let mut reference = TrackAnalysis::default();
            reference.set_bpm(174.0, 0.92);
            if let Some(key) = MusicalKey::parse("F#m") {
                reference.set_key(key, 0.90);
            }
            state
                .analysis_cache
                .insert_analysis(PathBuf::from("staged://reference.wav"), reference);

            state.library = library::LibraryState::new();
            struct TrackFixture {
                title: &'static str,
                path: &'static str,
                bpm: f64,
                key: &'static str,
                genre: &'static str,
                riddim: &'static str,
                tags: &'static [&'static str],
            }
            let tracks = [
                TrackFixture {
                    title: "Track A",
                    path: "Library/Dub/Track A.wav",
                    bpm: 140.0,
                    key: "Am",
                    genre: "Dub / Steppers",
                    riddim: "Steppers",
                    tags: &["Dub", "Roots"],
                },
                TrackFixture {
                    title: "Track B",
                    path: "Library/Dub/Track B.wav",
                    bpm: 70.0,
                    key: "F#m",
                    genre: "Dub / Roots",
                    riddim: "Roots",
                    tags: &["Dub"],
                },
                TrackFixture {
                    title: "Track C",
                    path: "Library/Dub/Track C.wav",
                    bpm: 141.0,
                    key: "F#m",
                    genre: "Dub",
                    riddim: "Sleng Teng",
                    tags: &["Dub"],
                },
                TrackFixture {
                    title: "Track D",
                    path: "Library/Dub/Track D.wav",
                    bpm: 174.0,
                    key: "F#m",
                    genre: "Dub",
                    riddim: "Rockers",
                    tags: &["Dub"],
                },
                TrackFixture {
                    title: "Track E",
                    path: "Library/Jungle/Track E.wav",
                    bpm: 174.0,
                    key: "F#m",
                    genre: "Jungle",
                    riddim: "Amen",
                    tags: &["Jungle"],
                },
            ];
            for track in tracks {
                let path = PathBuf::from(track.path);
                state.library.entries.push(CrateEntry {
                    path: path.clone(),
                    title: track.title.to_owned(),
                    artist: Some("Artist".to_owned()),
                    format: "WAV".to_owned(),
                    duration: Some(180.0),
                    media_kind: MediaKind::Audio,
                    thumb_hash: None,
                });
                let mut analysis = TrackAnalysis::default();
                analysis.set_bpm(track.bpm, 0.92);
                if let Some(key) = MusicalKey::parse(track.key) {
                    analysis.set_key(key, 0.90);
                }
                state.analysis_cache.insert_analysis(path.clone(), analysis);
                state.analysis_cache.set_track_tags(
                    &path,
                    Some(track.genre.to_owned()),
                    Some(track.riddim.to_owned()),
                    track.tags.iter().map(|tag| (*tag).to_owned()).collect(),
                );
            }
            state.library.invalidate_indexes();
            let id = state
                .library
                .add_smart_crate(SmartCrate {
                    id: String::new(),
                    name: "Dub Set".into(),
                    match_mode: MatchMode::All,
                    rules: vec![
                        SmartCrateRule::Bpm {
                            min: Some(60.0),
                            max: Some(190.0),
                            half_double: true,
                        },
                        SmartCrateRule::Genre {
                            op: TextMatchOp::Contains,
                            value: "dub".into(),
                        },
                    ],
                })
                .unwrap();
            state.library_select_sidebar(track_meta::LibrarySidebarSelection::SmartCrate(
                id.clone(),
            ));
            let titles = |state: &State| -> Vec<String> {
                (0..state.library_view_cache.rows.len())
                    .filter_map(|index| state.library_row_view(index).map(|row| row.title))
                    .collect()
            };
            assert_eq!(
                state.library_selection,
                track_meta::LibrarySidebarSelection::SmartCrate(id.clone())
            );
            assert_eq!(state.smart_crate_count(&id), 4);
            assert_eq!(titles(&state), ["Track A", "Track B", "Track C", "Track D"]);

            state.set_library_search_text("track c".into());
            state.rebuild_library_cache();
            assert_eq!(titles(&state), ["Track C"]);
            state.set_library_search_text(String::new());
            state.rebuild_library_cache();
            assert_eq!(titles(&state).len(), 4);

            state.library_toggle_key_match();
            assert!(state.library_key_match_only);
            assert_eq!(titles(&state), ["Track B", "Track C", "Track D"]);
            state.library_toggle_key_match();
            assert!(!state.library_key_match_only);
            state.library_toggle_bpm_window();
            assert!(state.library_bpm_window_active);
            assert_eq!(titles(&state), ["Track D"]);
        }

        // Background analysis recounts smart crates in batches.
        {
            let (mut state, id) = smart_crate_batch_fixture(200);
            assert_eq!(state.smart_crate_count(&id), 0);
            let base = state.smart_crate_recounts;
            let t0 = Instant::now();
            for index in 0..200 {
                let mut analysis = TrackAnalysis::default();
                analysis.set_bpm(140.0, 0.9);
                state.analysis_cache.insert_analysis(
                    PathBuf::from(format!("batch://track-{index:03}.wav")),
                    analysis,
                );
                state.mark_smart_crate_counts_stale(t0);
                // `poll` redraws the rows for every finished track.
                state.rebuild_library_view_cache();
            }
            // The sidebar may show the old number while the batch waits.
            assert_eq!(state.smart_crate_count(&id), 0);
            assert!(!state.poll_smart_crate_counts(t0 + Duration::from_millis(299)));
            assert_eq!(state.smart_crate_recounts, base);
            assert!(state.poll_smart_crate_counts(t0 + Duration::from_millis(300)));
            assert_eq!(state.smart_crate_recounts, base + 1);
            assert_eq!(state.smart_crate_count(&id), 200);
            let expected = crate::smart_crate::evaluate_smart_crate_counts(
                &state.library,
                &state.analysis_cache,
            );
            assert_eq!(state.smart_crate_count(&id), expected[0].1);

            // A long scan still recounts at least every 2 seconds.
            let start = t0 + Duration::from_secs(10);
            let base = state.smart_crate_recounts;
            for step in 0..8 {
                state.mark_smart_crate_counts_stale(start + Duration::from_millis(step * 250));
            }
            assert!(!state.poll_smart_crate_counts(start + Duration::from_millis(1_999)));
            assert!(state.poll_smart_crate_counts(start + Duration::from_millis(2_000)));
            assert_eq!(state.smart_crate_recounts, base + 1);
        }

        // Editing a smart crate recounts at once during a batch.
        {
            let (mut state, id) = smart_crate_batch_fixture(2);
            for index in 0..2 {
                let mut analysis = TrackAnalysis::default();
                analysis.set_bpm(140.0, 0.9);
                state.analysis_cache.insert_analysis(
                    PathBuf::from(format!("batch://track-{index:03}.wav")),
                    analysis,
                );
            }
            state.mark_smart_crate_counts_stale(Instant::now());
            state.open_smart_crate_modal_edit(&id);
            {
                let modal = state.smart_crate_editor_mut().expect("smart crate editor");
                modal.rules[0].bpm_min = TextEdit::new("50");
                modal.rules[0].bpm_max = TextEdit::new("100");
            }
            let base = state.smart_crate_recounts;
            state.save_smart_crate_modal();
            assert_eq!(state.smart_crate_recounts, base + 1);
            assert_eq!(state.smart_crate_count(&id), 0);
            assert!(!state.smart_crate_counts_stale);
            // Back to a range that matches: the new analysis counts at once too.
            state.open_smart_crate_modal_edit(&id);
            let modal = state.smart_crate_editor_mut().expect("smart crate editor");
            modal.rules[0].bpm_max = TextEdit::new("150");
            state.save_smart_crate_modal();
            assert_eq!(state.smart_crate_count(&id), 2);
        }
    }

    #[test]
    fn drops_and_loads_never_clobber_a_playing_deck() {
        if run_isolated_test("drops_and_loads_never_clobber_a_playing_deck") {
            return;
        }

        // Phase1 playing deck drop confirmation and queue reorder.
        {
            let dir = TempDir::new("deck-drop");
            let track_a = dir.tone("track-a.wav", 2);
            let dropped = dir.tone("dropped.wav", 2);
            let q1 = dir.tone("q1.wav", 1);
            let q2 = dir.tone("q2.wav", 1);
            let q3 = dir.tone("q3.wav", 1);
            let queued = dir.tone("queued.wav", 1);
            let library_track = dir.tone("library-track.wav", 1);
            let live_track = dir.tone("live-track.wav", 1);

            let mut state = State::new();
            state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
            state.staged_clock = Some(ClockFrame::default());
            state.library = library::LibraryState::new();
            state.library.entries = vec![
                CrateEntry::from_path(track_a.clone()).unwrap(),
                CrateEntry::from_path(dropped.clone()).unwrap(),
                CrateEntry::from_path(queued.clone()).unwrap(),
            ];
            state.rebuild_library_cache();

            // Playing Deck A refuses an immediate drop and asks for confirmation.
            state.load_track(0, track_a.clone());
            state.wait_for_deck_loads();
            state.engine.play_deck(0);
            state.deck_playing = [true, false];

            state.handle_track_drop(
                TrackDragPayload::LibraryTrack {
                    path: dropped.clone(),
                    title: "Dropped Track".into(),
                },
                TrackDropTarget::DeckA,
            );
            let pending = state
                .pending_deck_drop()
                .expect("playing deck drop must wait for confirmation");
            assert_eq!(pending.deck, 0);
            assert_eq!(pending.path, dropped);
            assert_eq!(pending.title, state.library.title_for_path(&dropped));
            assert_eq!(
                state.deck_track_paths[0].as_deref(),
                Some(track_a.as_path()),
                "Deck A must keep the playing track until confirmation"
            );

            state.confirm_pending_deck_drop();
            assert!(state.pending_deck_drop().is_none());
            state.wait_for_deck_loads();
            assert_eq!(
                state.deck_track_paths[0].as_deref(),
                Some(dropped.as_path()),
                "confirmed drop loads onto Deck A"
            );
            assert!(
                !state.engine.is_playing_deck(0),
                "a confirmed drop waits for PLAY"
            );

            // Library and file-dialog loads go through the same playing/LIVE guard as drag-and-drop.
            state.engine.play_deck(0);
            state.deck_playing[0] = true;
            let generation_0 = state.engine.deck_load_generation(0);

            state.load_track(0, library_track.clone());
            let pending = state
                .pending_deck_drop()
                .expect("library load onto a playing deck must wait for confirmation");
            assert_eq!(pending.deck, 0);
            assert_eq!(pending.path, library_track);
            assert!(!pending.was_live);
            assert_eq!(
                state.deck_track_paths[0].as_deref(),
                Some(dropped.as_path()),
                "playing deck keeps its track while the library-load modal is open"
            );
            assert_eq!(state.engine.deck_load_generation(0), generation_0);
            state.cancel_pending_deck_drop();
            assert!(state.pending_deck_drop().is_none());
            assert_eq!(
                state.deck_track_paths[0].as_deref(),
                Some(dropped.as_path())
            );

            state.load_track(0, library_track.clone());
            let pending = state
                .pending_deck_drop()
                .expect("external load onto a playing deck must wait for confirmation");
            assert_eq!(pending.deck, 0);
            assert_eq!(pending.path, library_track);
            assert!(!pending.was_live);
            state.confirm_pending_deck_drop();
            assert!(state.pending_deck_drop().is_none());
            state.wait_for_deck_loads();
            assert!(state.engine.deck_load_generation(0) > generation_0);
            assert_eq!(
                state.deck_track_paths[0].as_deref(),
                Some(library_track.as_path())
            );
            assert!(
                !state.engine.is_playing_deck(0),
                "a confirmed library load waits for PLAY"
            );

            // An active LIVE deck is guarded even when its transport is not playing, and confirming
            // switches it back to FILE before the new load starts.
            state.deck_playing[1] = false;
            state.params.set(ParamId::DECK_B_SOURCE, 1.0);
            assert!(state.deck_source_live(1));
            let generation_1 = state.engine.deck_load_generation(1);

            state.load_track(1, live_track.clone());
            let pending = state
                .pending_deck_drop()
                .expect("external load onto a LIVE deck must wait for confirmation");
            assert_eq!(pending.deck, 1);
            assert_eq!(pending.path, live_track);
            assert!(pending.was_live);
            assert!(state.deck_source_live(1));
            assert_eq!(state.engine.deck_load_generation(1), generation_1);
            state.cancel_pending_deck_drop();
            assert!(state.pending_deck_drop().is_none());
            assert!(state.deck_source_live(1));

            state.load_track(1, library_track.clone());
            let pending = state
                .pending_deck_drop()
                .expect("library load onto a LIVE deck must wait for confirmation");
            assert_eq!(pending.deck, 1);
            assert_eq!(pending.path, library_track);
            assert!(pending.was_live);
            state.confirm_pending_deck_drop();
            assert!(state.pending_deck_drop().is_none());
            assert!(
                !state.deck_source_live(1) && !state.engine.deck_source_live(1),
                "confirming a LIVE-deck load switches LIVE -> FILE before loading"
            );
            state.wait_for_deck_loads();
            assert!(state.engine.deck_load_generation(1) > generation_1);
            assert_eq!(
                state.deck_track_paths[1].as_deref(),
                Some(library_track.as_path())
            );
            assert!(!state.deck_source_live(1));

            // Queue drops reorder an existing QueueItem and insert a LibraryTrack at the index.
            state.library.toggle_prepare(&q1);
            state.library.toggle_prepare(&q2);
            state.library.toggle_prepare(&q3);
            state.handle_track_drop(
                TrackDragPayload::QueueItem {
                    source_index: 2,
                    path: q3.clone(),
                    title: "Q3".into(),
                },
                TrackDropTarget::Queue { insert_index: 0 },
            );
            assert_eq!(
                state.library.prepare,
                vec![q3.clone(), q1.clone(), q2.clone()]
            );
            state.handle_track_drop(
                TrackDragPayload::LibraryTrack {
                    path: queued.clone(),
                    title: "Queued Track".into(),
                },
                TrackDropTarget::Queue { insert_index: 1 },
            );
            assert_eq!(
                state.library.prepare,
                vec![q3, queued, q1, q2],
                "library drop inserts at the requested queue index"
            );
        }

        // Phase1 swap standby left click and split popovers.
        {
            let mut state = State::new();
            assert_eq!(state.popover, None);
            state.toggle_header_popover(HeaderPopover::Auto);
            assert!(state.is_header_popover_open(HeaderPopover::Auto));
            assert!(!state.is_header_popover_open(HeaderPopover::Mix));
            state.toggle_header_popover(HeaderPopover::Mix);
            assert!(state.is_header_popover_open(HeaderPopover::Mix));
            assert!(
                !state.is_header_popover_open(HeaderPopover::Auto),
                "opening MIX closes AUTO"
            );
            state.toggle_header_popover(HeaderPopover::Mix);
            assert_eq!(state.popover, None);
            state.toggle_header_popover(HeaderPopover::Auto);
            state.close_header_popover();
            assert_eq!(state.popover, None);

            let dir = TempDir::new("swap");
            let track_a = dir.tone("track-a.wav", 4);
            let track_b = dir.tone("track-b.wav", 4);
            let track_c = dir.tone("track-c.wav", 4);
            let track_d = dir.tone("track-d.wav", 4);

            state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
            state.params.set(ParamId::CROSSFADER, -1.0);
            state.staged_clock = Some(ClockFrame::default());
            state.analysis_cache.clear();
            state.library = library::LibraryState::new();
            state.library.entries = vec![
                CrateEntry::from_path(track_a.clone()).unwrap(),
                CrateEntry::from_path(track_b.clone()).unwrap(),
                CrateEntry::from_path(track_c.clone()).unwrap(),
                CrateEntry::from_path(track_d.clone()).unwrap(),
            ];
            state.library.toggle_prepare(&track_c);
            state.library.toggle_prepare(&track_d);
            state.rebuild_library_cache();

            // 2 DECK: Deck A plays while left-click ↻ swaps the paused standby on Deck B.
            state.load_track(0, track_a.clone());
            state.load_track_internal(1, track_b.clone());
            state.wait_for_deck_loads();
            state.engine.play_deck(0);
            state.engine.pause_deck(1);
            state.deck_playing = [true, false];
            assert_eq!(
                state.deck_track_paths[1].as_deref(),
                Some(track_b.as_path())
            );

            state.swap_standby_press(0);
            state.wait_for_deck_loads();
            assert!(
                state.engine.is_playing_deck(0) && state.deck_playing[0],
                "2-Deck swap must leave Deck A playing untouched"
            );
            assert_eq!(
                state.deck_track_paths[0].as_deref(),
                Some(track_a.as_path())
            );
            assert_eq!(
                state.deck_track_paths[1].as_deref(),
                Some(track_c.as_path()),
                "standby Deck B swaps to the first queued track"
            );
            assert!(
                !state.engine.is_playing_deck(1),
                "swapped standby track must load paused"
            );
            assert_eq!(state.library.prepare, vec![track_d.clone()]);
            assert!(!state.autodj.is_transitioning());

            // 1 DECK: the hidden shadow deck (Deck B) swaps while visible Deck A keeps playing.
            state.set_layout(LayoutMode::SingleDeck);
            assert_eq!(state.visible_single_deck, 0);
            assert_eq!(
                state.deck_track_paths[1].as_deref(),
                Some(track_c.as_path())
            );
            state.swap_standby_press(0);
            state.wait_for_deck_loads();
            assert!(
                state.engine.is_playing_deck(0) && state.deck_playing[0],
                "1-Deck swap must keep the visible deck playing uninterrupted"
            );
            assert_eq!(
                state.deck_track_paths[0].as_deref(),
                Some(track_a.as_path())
            );
            assert_eq!(state.visible_single_deck, 0);
            assert_eq!(
                state.deck_track_paths[1].as_deref(),
                Some(track_d.as_path()),
                "shadow Deck B swaps to the next queued candidate"
            );
            assert!(
                !state.engine.is_playing_deck(1),
                "shadow standby must remain loaded paused"
            );
            assert!(state.library.prepare.is_empty());
            assert!(!state.autodj.is_transitioning());
        }

        // Phase1 source switch guard warns on playing or live deck.
        {
            let mut state = State::new();

            // Playing FILE deck -> LIVE opens confirmation guard instead of switching immediately.
            state.deck_playing[0] = true;
            state.request_deck_source(0, true);
            assert_eq!(
                state.pending_source_switch().copied(),
                Some(PendingSourceSwitch {
                    deck: 0,
                    target_live: true,
                })
            );
            assert!(!state.deck_source_live(0));
            state.cancel_pending_source_switch();
            assert!(state.pending_source_switch().is_none());
            assert!(!state.deck_source_live(0));

            // Paused FILE deck -> LIVE switches immediately with no confirmation modal.
            state.deck_playing[0] = false;
            state.request_deck_source(0, true);
            assert!(state.pending_source_switch().is_none());

            // Active LIVE deck (ON) -> FILE opens confirmation guard and confirms/cancels cleanly.
            state.params.set(ParamId::DECK_A_SOURCE, 1.0);
            assert!(state.deck_live_is_on(0));
            state.request_deck_source(0, false);
            assert_eq!(
                state.pending_source_switch().copied(),
                Some(PendingSourceSwitch {
                    deck: 0,
                    target_live: false,
                })
            );
            assert!(state.deck_source_live(0));
            state.confirm_pending_source_switch();
            assert!(state.pending_source_switch().is_none());
            assert!(!state.deck_source_live(0));

            // Standby LIVE deck (OFF) -> FILE switches immediately with no confirmation modal.
            state.params.set(ParamId::DECK_A_SOURCE, 1.0);
            state.toggle_live_enabled(0);
            assert!(state.deck_source_live(0));
            assert!(!state.deck_live_is_on(0));
            state.request_deck_source(0, false);
            assert!(state.pending_source_switch().is_none());
            assert!(!state.deck_source_live(0));
        }

        // Final polish auto both playing and double click load paused.
        {
            let dir = TempDir::new("both-playing");
            let track_a = dir.tone("track-a.wav", 2);
            let track_b = dir.tone("track-b.wav", 2);
            let track_c = dir.tone("track-c.wav", 2);

            let mut state = State::new();
            state.settings.layout = LayoutMode::DualDeck;
            state.sync_single_deck_audio();
            state.library.prepare = vec![track_c.clone()];
            // 1) Library double-click while Deck A is playing loads paused onto inactive Deck B.
            state.load_track(0, track_a.clone());
            state.wait_for_deck_loads();
            state.engine.play_deck(0);
            state.deck_playing = [true, false];
            state.load_library_double_click(track_b.clone());
            assert!(
                state.pending_deck_drop().is_none(),
                "double-click should target empty Deck B without opening a confirmation modal"
            );
            state.wait_for_deck_loads();
            assert_eq!(
                state.deck_track_paths[0].as_deref(),
                Some(track_a.as_path())
            );
            assert_eq!(
                state.deck_track_paths[1].as_deref(),
                Some(track_b.as_path())
            );
            assert!(state.engine.is_playing_deck(0));
            assert!(
                !state.engine.is_playing_deck(1) && !state.deck_playing[1],
                "a double-click load waits for PLAY on Deck B"
            );

            // When both decks are playing, double-click opens the confirmation modal instead of clobbering.
            state.engine.play_deck(1);
            state.deck_playing = [true, true];
            state.load_library_double_click(track_c.clone());
            let pending = state
                .pending_deck_drop()
                .expect("double-click with both decks playing must open confirmation modal");
            assert_eq!(pending.deck, 0);
            state.cancel_pending_deck_drop();

            // 2) Enabling AUTO while both decks are playing picks up immediately via crossfader tie-break.
            state.params.set(ParamId::CROSSFADER, 0.8);
            state.toggle_auto_dj();
            assert!(state.autodj.config.auto_enabled);
            assert_eq!(state.status.en(), "AutoDJ: ON.");
            let visual = state.cached_autodj_visual();
            assert!(visual.auto_owns_crossfader);
            assert_eq!(
                visual.sweep_direction,
                Some(autodj::CrossfadeDirection::BToA)
            );
        }

        // Deck file drop loads first registers the rest and asks when playing.
        {
            let (mut state, dir, files, text) = drop_test_state("drop-deck", 4);

            // A path that vanished before the drop is skipped, not loaded.
            let gone = dir.join("gone.wav");
            state.handle_file_drop(
                DropTarget::Deck(1),
                &[
                    text.clone(),
                    gone.clone(),
                    files[0].clone(),
                    files[1].clone(),
                    files[2].clone(),
                ],
            );
            wait_for_library_job(&mut state);
            assert!(
                state.status.en().contains("Loading")
                    && state.status.en().contains("added 2 more to library")
                    && state.status.en().contains("1 file(s) not found")
                    && state.status.en().contains("ignored 1 unsupported"),
                "{}",
                state.status.en()
            );
            assert!(files[..3].iter().all(|path| library_has(&state, path)));
            assert!(!library_has(&state, &gone));
            assert!(state.persistence.save.is_unsaved());
            for path in &files[1..3] {
                assert!(
                    state.analysis_seen.contains_key(&path_cache_key(path)),
                    "extra files are analyzed without being loaded"
                );
            }
            state.wait_for_deck_loads();
            assert_eq!(state.deck_track_paths[1].as_ref(), Some(&files[0]));

            state.deck_playing[1] = true;
            state.status = "stale".into();
            state.handle_file_drop(DropTarget::Deck(1), &files[3..]);
            assert_eq!(
                state.pending_deck_drop().map(|pending| &pending.path),
                Some(&files[3])
            );
            assert!(
                state.status.en().starts_with("Confirm to load"),
                "{}",
                state.status.en()
            );
            assert_eq!(state.deck_track_paths[1].as_ref(), Some(&files[0]));
            assert!(library_has(&state, &files[3]));
            state.cancel_pending_deck_drop();

            // Unsupported files change nothing on any target.
            let tracks = state.library.entries.len();
            for target in [
                DropTarget::Deck(0),
                DropTarget::LibraryTable,
                DropTarget::UserCrate("Set".into()),
                DropTarget::Queue,
                DropTarget::SamplePad(0),
            ] {
                state.set_drag_hover(target.clone(), true);
                state.handle_file_drop(target.clone(), std::slice::from_ref(&text));
                assert!(!state.drag_hover.any());
                assert!(
                    state.status.en().starts_with("Can't drop notes.txt on ")
                        && state.status.en().contains(&target_label(target))
                        && state.status.en().contains(SUPPORTED_AUDIO_LABEL),
                    "{}",
                    state.status.en()
                );
            }
            assert_eq!(state.library.entries.len(), tracks);
            assert!(state.library.prepare.is_empty() && state.pending_deck_drop().is_none());

            // Losing the window mid-drag clears every highlight.
            state.set_drag_hover(DropTarget::UserCrate("Set".into()), true);
            state.set_drag_hover(DropTarget::Deck(0), true);
            state.set_track_drag_hover(Some(TrackDropTarget::Queue { insert_index: 0 }));
            assert!(state.is_user_crate_drag_hovered("Set") && state.is_deck_any_drag_hovered(0));
            assert!(state.is_queue_any_drag_hovered());
            state.window_focus_lost();
            assert!(!state.drag_hover.any() && state.track_drag_hover.is_none());
            drop(state);
            let _ = std::fs::remove_dir_all(dir);
        }

        // Library crate and queue file drops reach the right lists.
        {
            use track_meta::LibrarySidebarSelection as Source;
            let (mut state, dir, files, text) = drop_test_state("drop-lists", 5);
            assert!(state.library.create_custom_crate("Set"));
            state.schedule_library_save();

            // All Tracks: library only, with the new rows selected.
            state.handle_file_drop(
                DropTarget::LibraryTable,
                &[files[0].clone(), text.clone(), files[1].clone()],
            );
            wait_for_library_job(&mut state);
            assert_eq!(state.library.entries.len(), 2);
            assert_eq!(state.library_selected_paths.len(), 2);
            assert!(state.library.custom_crates[0].tracks.is_empty());
            assert!(state.library.prepare.is_empty());
            assert!(
                state.status.en().contains("added 2 track(s)")
                    && state.status.en().contains("ignored 1 unsupported"),
                "{}",
                state.status.en()
            );

            // A named crate gets its tracks, and so does the library.
            state.handle_file_drop(DropTarget::UserCrate("Set".into()), &files[1..3]);
            wait_for_library_job(&mut state);
            assert_eq!(state.library.custom_crates[0].tracks, files[1..3]);
            assert_eq!(state.library.entries.len(), 3);

            // With that crate open, the table feeds it too.
            state.library_select_sidebar(Source::CustomCrate("Set".into()));
            state.handle_file_drop(DropTarget::LibraryTable, &files[2..4]);
            wait_for_library_job(&mut state);
            assert_eq!(state.library.custom_crates[0].tracks, files[1..4]);
            assert!(
                state
                    .status
                    .en()
                    .contains("added 1 track(s) · 1 already there"),
                "{}",
                state.status.en()
            );

            // The queue appends in order, once.
            state.handle_file_drop(DropTarget::Queue, &files[3..5]);
            wait_for_library_job(&mut state);
            state.handle_file_drop(DropTarget::Queue, &files[3..5]);
            wait_for_library_job(&mut state);
            assert_eq!(state.library.prepare, files[3..5]);
            assert!(
                state.status.en().contains("2 already queued"),
                "{}",
                state.status.en()
            );
            assert!(library_has(&state, &files[4]));

            // A crate deleted mid-drag still leaves the files in the library.
            state.handle_file_drop(DropTarget::UserCrate("Gone".into()), &files[..1]);
            assert!(
                state.status.en().contains("no longer exists"),
                "{}",
                state.status.en()
            );

            // In-app track drags add once.
            let drag = || TrackDragPayload::LibraryTrack {
                path: files[0].clone(),
                title: "track-0".into(),
            };
            state.handle_track_drop(drag(), TrackDropTarget::UserCrate("Set".into()));
            assert_eq!(state.status.en(), "Added 'track-0' to crate 'Set'");
            state.handle_track_drop(drag(), TrackDropTarget::UserCrate("Set".into()));
            assert_eq!(state.status.en(), "Already in crate 'Set'");
            assert_eq!(state.library.custom_crates[0].tracks.len(), 4);

            // A folder joins the crate when its background scan ends.
            let folder = dir.join("folder");
            std::fs::create_dir_all(&folder).unwrap();
            let nested = folder.join("nested.wav");
            std::fs::copy(&files[0], &nested).unwrap();
            state.handle_file_drop(
                DropTarget::UserCrate("Set".into()),
                std::slice::from_ref(&folder),
            );
            let started = Instant::now();
            while state.crate_scanning.contains(&true) {
                assert!(started.elapsed() < Duration::from_secs(10));
                state.poll(started.elapsed().as_secs_f64(), &mut Tx::default());
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(library_has(&state, &nested));
            assert!(state.library.custom_crates[0].tracks.contains(&nested));

            state.finish_library_save();
            let saved = LibraryDb::open(&LibraryDb::default_path())
                .unwrap()
                .load()
                .unwrap()
                .library;
            assert_eq!(saved.custom_crates[0].tracks.len(), 5);
            assert_eq!(saved.prepare, files[3..5]);
            assert_eq!(saved.entries.len(), 6);
            drop(state);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    fn press(state: &mut State, key: Key, mods: rune::Mods) -> bool {
        let event = KeyEvent { key, mods };
        let mut tx = Tx::default();
        on_key_capture(state, &event, &mut tx) || on_key(state, &event, &mut tx)
    }

    fn ctrl_mods() -> rune::Mods {
        rune::Mods {
            ctrl: true,
            ..Default::default()
        }
    }

    #[test]
    fn keys_follow_the_map_and_respect_modals_and_focus() {
        // Keys follow the keybind map.
        {
            let mut state = State::new();
            state.settings.keybinds.reset_all();
            let none = rune::Mods::default();
            let library = state.library_visible;
            assert!(press(&mut state, Key::Tab, none));
            assert_eq!(state.library_visible, !library);

            state.settings.keybinds.rebind(
                ActionId::ToggleLibrary,
                Some(KeyChord::new(KeyCode::Y).with_ctrl()),
                false,
            );
            assert!(!press(&mut state, Key::Tab, none));
            assert_eq!(state.library_visible, !library);
            assert!(press(&mut state, Key::Command('y'), ctrl_mods()));
            assert_eq!(state.library_visible, library);
        }

        // Every bindable key survives the rune translation.
        {
            for &code in KeyCode::ALL {
                let event = KeyEvent {
                    key: rune_key(code),
                    mods: rune::Mods::default(),
                };
                assert_eq!(key_chord(&event, None), Some(KeyChord::new(code)));
            }
            let shifted_digit = KeyEvent {
                key: Key::Text("!".into()),
                mods: rune::Mods {
                    shift: true,
                    ..Default::default()
                },
            };
            assert_eq!(
                key_chord(&shifted_digit, Some('1')),
                Some(KeyChord::new(KeyCode::Digit1).with_shift())
            );
        }

        // Open modals keep every key from the decks and pads behind them.
        {
            let mut state = State::new();
            let event = |key: Key, mods: rune::Mods| KeyEvent { key, mods };
            let modals = [
                PendingModal::Exit,
                PendingModal::Stop,
                PendingModal::ReplaceUserPreset,
                PendingModal::ClearPlayed,
                PendingModal::ResetLibrary,
                PendingModal::RemoveFolder(PathBuf::from("Music")),
                PendingModal::DiscardRecording(1),
                PendingModal::LargeRemoval,
                PendingModal::ChangeMusicFiles,
                PendingModal::ReplaceUsbLists,
                PendingModal::ReplaceUsbTracks,
                PendingModal::DeckDrop(PendingDeckDrop {
                    deck: 0,
                    path: PathBuf::from("replacement.wav"),
                    title: "Replacement".into(),
                    was_live: false,
                }),
                PendingModal::SourceSwitch(PendingSourceSwitch {
                    deck: 0,
                    target_live: false,
                }),
            ];
            for modal in modals {
                state.exit_confirmed = false;
                state.pad_loop_mask = 1;
                state.modal = None;
                state.popover = None;
                state.open_settings(ui::settings::SettingsTab::About);
                state.library_visible = true;
                state.deck_track_paths[0] = Some(PathBuf::from("original.wav"));
                state.params.set(ParamId::DECK_A_SOURCE, 1.0);
                state.ask(modal.clone());
                let original_deck = state.deck_track_paths[0].clone();

                // Rune's focused button owns Enter/Space/Tab; never confirm behind it.
                for key in [Key::Enter, Key::Text(" ".into()), Key::Tab] {
                    let mut tx = Tx::default();
                    assert!(
                        !on_key_capture(&mut state, &event(key, rune::Mods::default()), &mut tx),
                        "{modal:?} must delegate Enter/Space/Tab to the focused button"
                    );
                    assert_eq!(state.confirmation(), Some(&modal));
                }
                assert!(!state.exit_confirmed);
                assert_eq!(state.pad_loop_mask, 1);
                assert_eq!(state.deck_track_paths[0], original_deck);
                assert!(state.deck_source_live(0));

                // F11 and Ctrl+F stay swallowed instead of leaking to the UI behind the modal.
                let mut tx = Tx::default();
                assert!(on_key_capture(
                    &mut state,
                    &event(Key::Function(11), rune::Mods::default()),
                    &mut tx
                ));
                assert!(state.settings_open(), "a question must give Settings back");
                assert_eq!(state.confirmation(), Some(&modal));
                for key in [Key::Text("f".into()), Key::Command('f')] {
                    let mut tx = Tx::default();
                    let ctrl = rune::Mods {
                        ctrl: true,
                        ..Default::default()
                    };
                    assert!(
                        on_key_capture(&mut state, &event(key, ctrl), &mut tx),
                        "Ctrl+F must be swallowed by an open modal"
                    );
                    assert_eq!(state.confirmation(), Some(&modal));
                }

                // Escape cancels the active modal without confirming any destructive action.
                let mut tx = Tx::default();
                assert!(on_key_capture(
                    &mut state,
                    &event(Key::Escape, rune::Mods::default()),
                    &mut tx
                ));
                assert!(state.modal.is_none(), "{modal:?} must cancel on Escape");
                assert!(!state.exit_confirmed);
                assert_eq!(state.pad_loop_mask, 1);
                assert_eq!(state.deck_track_paths[0], original_deck);
                assert!(state.deck_source_live(0));
                state.close_settings();
            }

            state.settings.layout = LayoutMode::DualDeck;
            state.visible_single_deck = 0;
            state.crate_deck = 0;
            state.sync_single_deck_audio();
            for open_tag_modal in [false, true] {
                state.params.set(ParamId::DECK_A_SOURCE, 0.0);
                state.params.set(ParamId::DECK_B_SOURCE, 0.0);
                state.params.set_bool(ParamId::BAND_KILLS[0][0], false);
                state.engine.pause_deck(0);
                state.engine.pause_deck(1);
                state.deck_playing = [false, false];
                state.deck_positions = [12.0, 12.0];
                state.deck_durations = [100.0, 100.0];
                state.sample_names[0] = "Test sample".into();
                state.last_hit_pad = None;
                state.status = "sentinel status".into();
                if open_tag_modal {
                    state.open_track_tag_modal(PathBuf::from("staged://modal-test.wav"));
                    assert!(state.track_tag_editor().is_some());
                } else {
                    state.open_smart_crate_modal_create();
                    assert!(state.smart_crate_editor().is_some());
                }

                for key in [
                    Key::Text(" ".into()),
                    Key::Left,
                    Key::Text("1".into()),
                    Key::Text("Q".into()),
                ] {
                    let mut tx = Tx::default();
                    let captured = on_key_capture(
                        &mut state,
                        &event(key.clone(), rune::Mods::default()),
                        &mut tx,
                    );
                    if !captured {
                        let handled = on_key(
                            &mut state,
                            &event(key.clone(), rune::Mods::default()),
                            &mut tx,
                        );
                        assert!(
                            !handled,
                            "open editor modal must not leak {key:?} to app shortcuts"
                        );
                    }
                }
                assert_eq!(
                    state.status.en(),
                    "sentinel status",
                    "modal key press must not run a deck transport or pad action"
                );
                assert!(!state.engine.is_playing_deck(0) && !state.deck_playing[0]);
                assert!(!state.engine.is_playing_deck(1) && !state.deck_playing[1]);
                assert_eq!(state.deck_positions, [12.0, 12.0]);
                assert!(!state.params.get_bool(ParamId::BAND_KILLS[0][0]));
                assert_eq!(state.last_hit_pad, None);
                assert!(
                    state.modal.is_some(),
                    "non-Escape modal keys must leave the modal open"
                );

                let mut tx = Tx::default();
                assert!(on_key_capture(
                    &mut state,
                    &event(Key::Escape, rune::Mods::default()),
                    &mut tx
                ));
                assert!(state.modal.is_none());
            }

            state.open_smart_crate_modal_create();
            let mut tx = Tx::default();
            assert!(on_key(
                &mut state,
                &event(Key::Escape, rune::Mods::default()),
                &mut tx
            ));
            assert!(state.modal.is_none());
        }

        // Typing and open popovers keep console keys quiet.
        {
            fn key(rt: &mut rune::Runtime<State>, key: Key, mods: rune::Mods) {
                rt.key(KeyEvent { key, mods });
                rt.frame(0.1);
            }
            let none = rune::Mods::default();
            let mut rt = app().headless_runtime(MIN_WINDOW_SIZE, rune::Env::default());
            rt.state.settings.keybinds.reset_all();
            rt.state.library_visible = true;
            rt.state.begin_crate_edit(None, Vec::new());
            rt.frame(0.1);

            key(&mut rt, Key::Command('f'), ctrl_mods());
            assert!(!rt.state.library_creating_crate);
            rt.frame(0.1);

            // The search field now has the keyboard.
            // Full screen is a window request that headless runs drop, so the rule is checked with
            // the other function keys: none of them runs while a text field has the keyboard.
            let fx = rt.state.fx_visible;
            key(&mut rt, Key::Function(1), none);
            assert_eq!(rt.state.fx_visible, fx);
            key(&mut rt, Key::Escape, none);

            rt.state.toggle_header_popover(HeaderPopover::Mix);
            rt.frame(0.1);
            key(&mut rt, Key::Function(1), none);
            key(&mut rt, Key::Text("\\".into()), none);
            assert_eq!(rt.state.fx_visible, fx);
            assert!(rt.state.is_header_popover_open(HeaderPopover::Mix));
        }

        // A held key repeats only actions that allow it.
        {
            let mut rt = app().headless_runtime(MIN_WINDOW_SIZE, rune::Env::default());
            rt.state.settings.keybinds.reset_all();
            rt.state.library_visible = false;
            rt.frame(0.1);
            let fx = rt.state.fx_visible;
            let event = || KeyEvent {
                key: Key::Function(1),
                mods: rune::Mods::default(),
            };
            rt.key(event());
            rt.frame(0.1);
            rt.repeat_key(event());
            rt.frame(0.1);
            assert_eq!(rt.state.fx_visible, !fx);
        }

        // Losing focus forgets a held shift.
        {
            let mut state = State::new();
            state.shift_held = true;
            state.window_focus_lost();
            assert!(!state.shift_held);
        }
    }

    /// Runs the named test again in a child process with its own settings and library folder.
    /// Returns false in that child, which must then run the test body.
    fn run_isolated_test(name: &str) -> bool {
        const CHILD: &str = "SLKTR_ISOLATED_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            return false;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let root =
            std::env::temp_dir().join(format!("slktr-{name}-{}-{nanos}", std::process::id()));
        let appdata = root.join("appdata");
        std::fs::create_dir_all(&appdata).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("tests::{name}"), "--nocapture"])
            .env(CHILD, "1")
            .env("APPDATA", &appdata)
            .env("LOCALAPPDATA", &appdata)
            .env("XDG_CONFIG_HOME", &appdata)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&root);
        let stdout = String::from_utf8_lossy(&output.stdout);
        // A misspelt name would run no test at all and still succeed.
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        true
    }

    fn smart_crate_batch_fixture(tracks: usize) -> (State, String) {
        let mut state = State::new();
        state.library = library::LibraryState::new();
        state.analysis_cache = TrackAnalysisCache::new();
        for index in 0..tracks {
            state.library.entries.push(CrateEntry {
                path: PathBuf::from(format!("batch://track-{index:03}.wav")),
                title: format!("Track {index}"),
                artist: Some("Artist".to_owned()),
                format: "WAV".to_owned(),
                duration: Some(180.0),
                media_kind: crate::crate_list::MediaKind::Audio,
                thumb_hash: None,
            });
        }
        let id = state
            .library
            .add_smart_crate(SmartCrate {
                id: String::new(),
                name: "Fast".into(),
                match_mode: MatchMode::All,
                rules: vec![SmartCrateRule::Bpm {
                    min: Some(120.0),
                    max: Some(150.0),
                    half_double: false,
                }],
            })
            .unwrap();
        state.library.invalidate_indexes();
        state.rebuild_library_cache();
        (state, id)
    }

    /// Isolated state with an empty library, plus `count` short WAV files and one text file.
    fn drop_test_state(name: &str, count: usize) -> (State, PathBuf, Vec<PathBuf>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("slktr-{name}-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = (0..count)
            .map(|index| {
                let path = dir.join(format!("track-{index}.wav"));
                let spec = hound::WavSpec {
                    channels: 2,
                    sample_rate: 44_100,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                };
                let mut writer = hound::WavWriter::create(&path, spec).unwrap();
                for _ in 0..44_100 {
                    writer.write_sample(1200i16).unwrap();
                }
                writer.finalize().unwrap();
                path
            })
            .collect();
        let text = dir.join("notes.txt");
        std::fs::write(&text, b"text").unwrap();
        let mut state = State::with_library(Some(LibraryDb::default_path()));
        state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
        state.library = library::LibraryState::new();
        state.crate_a = CrateList::default();
        state.crate_b = CrateList::default();
        state.rebuild_library_cache();
        (state, dir, files, text)
    }

    fn library_has(state: &State, path: &Path) -> bool {
        let key = path_cache_key(path);
        state
            .library
            .entries
            .iter()
            .any(|entry| path_cache_key(&entry.path) == key)
    }

    fn wait_for_library_job(state: &mut State) {
        let started = Instant::now();
        while state.library_job_busy() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "{}",
                state.status.en()
            );
            state.poll_library_io();
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
