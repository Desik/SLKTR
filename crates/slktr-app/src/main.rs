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
mod ipc_host;
#[cfg(test)]
mod ipc_tests;
#[cfg(debug_assertions)]
mod staging;
mod ui;
mod view;

#[cfg(test)]
mod verification_tests;

use crate::analysis::{AnalysisRequest, AnalysisWorker};
use crate::art_cache::ArtCache;
#[cfg(test)]
use crate::crate_list::CrateEntry;
use crate::crate_list::{
    CrateActivation, CrateList, CrateReference, CrateRow, CrateRowKind, CrateScanResult, CrateSort,
    DEFAULT_BPM_WINDOW_PCT, VirtualTrackId, scan_folder,
};
use crate::db::{LibraryDb, LibrarySnapshot};
use crate::drop_files::{
    DropAction, DropBatch, DropHover, DropTarget, PendingDeckDrop, SUPPORTED_AUDIO_LABEL,
    TrackDragPayload, TrackDropTarget, plan_drop, summarize_paths, target_label,
};
use crate::track_meta::{
    ArtResolver, BpmMultiplier, FileFingerprint, GRID_NUDGE_SECONDS, HOT_CUE_SLOTS, HotCue,
    ImportedCrate, ImportedPlaylist, TrackAnalysis, TrackAnalysisCache, path_cache_key,
};
#[cfg(test)]
use crate::track_meta::{BeatGrid, ImportSource, ImportedTrack};
use audio::clock::{ClockFrame, MASTER_NONE};
use audio::input::{
    DEFAULT_LIVE_BUFFER_MS, DEFAULT_LIVE_WIDTH_PCT, INPUT_WAVEFORM_BINS, MAX_LIVE_BUFFER_MS,
    MAX_LIVE_HPF_HZ, MIN_LIVE_BUFFER_MS, MIN_LIVE_HPF_HZ,
};
use audio::meter::MeterFrame;
use audio::sampler::{PAD_COUNT, PadPlayMode};
use audio::tape_echo::division_seconds;
use audio::{Engine, InputDeviceInfo, OutputDevice};
use midi::mapping::{Dispatch, LearnSession, LearnTarget, MappingTable, MidiAction};
use midi::{MidiEvent, MidiHub};
use params::{NUDGE_PERCENT, ParamId, ParamStore};
use preset::{
    AppSettings, ConsoleMode, LayoutMode, ModuleKind, PhonesOutput, SoundPreset, Theme,
    factory_presets,
};
use rune::{
    AppSpec, CloseResponse, FileDialogOptions, Key, KeyEvent, Live, LiveRev, LiveText,
    QuitResponse, TextEdit, Tx,
};
use smart_crate::{MatchMode, SmartCrate, SmartCrateRule, TextMatchOp};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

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

pub const SOUND_PRESET_LABELS: [&str; 5] = [
    "Default",
    "Heavy Dub",
    "Siren / FX Ready",
    "Sound System",
    "Steppers / Club",
];

/// A full two-unit throw (Deck A to Deck B) takes this long at the UI poll rate.
const AUTO_CROSSFADE_SECONDS: f32 = 1.5;
/// Keyboard shortcut for Global Stop / Panic. Requires Shift so plain Backspace remains
/// available for MIDI learn editing.
pub const GLOBAL_STOP_SHORTCUT: &str = "Shift+Backspace";
/// Title shown in the custom in-app exit confirmation modal.
pub(crate) const EXIT_CONFIRM_TITLE: &str = "EXIT SLKTR?";
/// Clean status line when no audio or recording is active.
pub(crate) const EXIT_CONFIRM_CLEAN: &str = "Close SLKTR and stop the audio engine?";
/// Warning lead when closing would interrupt active audio or recording.
pub(crate) const EXIT_CONFIRM_ACTIVE: &str =
    "Active audio will be stopped. Closing SLKTR will interrupt:";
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

/// One floating hardware menu. The state lives in `State` so only one can be open at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropdownId {
    Output,
    PhonesOutput,
    Skin,
    SoundPreset,
    DeckInput(usize),
    ModulePreset(ModuleKind),
    SampleKit,
}

impl DropdownId {
    pub const COUNT: usize = 11;
    pub const ALL: [DropdownId; Self::COUNT] = [
        DropdownId::Output,
        DropdownId::PhonesOutput,
        DropdownId::Skin,
        DropdownId::SoundPreset,
        DropdownId::DeckInput(0),
        DropdownId::DeckInput(1),
        DropdownId::ModulePreset(ModuleKind::Siren),
        DropdownId::ModulePreset(ModuleKind::Echo),
        DropdownId::ModulePreset(ModuleKind::Reverb),
        DropdownId::ModulePreset(ModuleKind::Filter),
        DropdownId::SampleKit,
    ];

    pub fn index(self) -> usize {
        match self {
            DropdownId::Output => 0,
            DropdownId::PhonesOutput => 1,
            DropdownId::Skin => 2,
            DropdownId::SoundPreset => 3,
            DropdownId::DeckInput(0) => 4,
            DropdownId::DeckInput(_) => 5,
            DropdownId::ModulePreset(ModuleKind::Siren) => 6,
            DropdownId::ModulePreset(ModuleKind::Echo) => 7,
            DropdownId::ModulePreset(ModuleKind::Reverb) => 8,
            DropdownId::ModulePreset(ModuleKind::Filter) => 9,
            DropdownId::SampleKit => 10,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundPresetChoice {
    Factory(usize),
    User,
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
    SelectDeckInput { deck: usize, index: usize },
    SelectSkin(usize),
    SelectSoundPreset(SoundPresetChoice),
    SelectSampleKit(usize),
    SelectModulePreset { module: ModuleKind, index: usize },
}

/// Shared popup bookkeeping. Anchors are window-point rects cached by each trigger's layout pass.
#[derive(Clone, Debug)]
pub struct DropdownState {
    open: Option<DropdownId>,
    anchors: [[f32; 4]; DropdownId::COUNT],
    window: std::cell::Cell<[f32; 2]>,
}

impl Default for DropdownState {
    fn default() -> Self {
        Self {
            open: None,
            anchors: [[0.0; 4]; DropdownId::COUNT],
            window: std::cell::Cell::new([1_600.0, 960.0]),
        }
    }
}

impl DropdownState {
    pub fn open(&self) -> Option<DropdownId> {
        self.open
    }

    pub fn is_open(&self, id: DropdownId) -> bool {
        self.open == Some(id)
    }

    /// Opening any menu replaces the previous one; toggling the same menu closes it.
    pub fn toggle(&mut self, id: DropdownId) {
        self.open = if self.open == Some(id) {
            None
        } else {
            Some(id)
        };
    }

    pub fn show(&mut self, id: DropdownId) {
        self.open = Some(id);
    }

    pub fn dismiss(&mut self) {
        self.open = None;
    }

    /// Esc closes an open menu and reports that it consumed the key.
    pub fn dismiss_on_escape(&mut self, key: &Key) -> bool {
        if matches!(key, Key::Escape) && self.open.is_some() {
            self.dismiss();
            true
        } else {
            false
        }
    }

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

/// Three-zone segmented LED ballistics shared by the master, GR, isolator and return ladders.
///
/// Each value is a normalized 0..1 fill for one palette zone (normal, warning, hot). Publishing
/// through `Live<f32>` keeps the segmented ladders animating at 30 Hz without rebuilding the view.
pub struct SegmentMeter {
    pub low: Live<f32>,
    pub mid: Live<f32>,
    pub hot: Live<f32>,
    pub peak: Live<f32>,
}

impl SegmentMeter {
    fn new() -> Self {
        Self {
            low: Live::new(0.0),
            mid: Live::new(0.0),
            hot: Live::new(0.0),
            peak: Live::new(0.0),
        }
    }

    /// `level` and `peak` are normalized to the full meter height.
    fn update(&self, level: f32, peak: f32) {
        let level = level.clamp(0.0, 1.0);
        self.low.set((level / 0.50).clamp(0.0, 1.0));
        self.mid.set(((level - 0.50) / 0.28).clamp(0.0, 1.0));
        self.hot.set(((level - 0.78) / 0.22).clamp(0.0, 1.0));
        self.peak.set(peak.clamp(0.0, 1.0));
    }
}

/// Fields the user has edited manually for one cached path. A late analysis worker may still
/// fill missing BPM/key data, but these fields win over the worker result for this session.
#[derive(Clone, Copy, Debug, Default)]
struct ManualAnalysisEdits {
    grid: bool,
    downbeat: bool,
    hot_cues: bool,
}

struct RelinkResult {
    crates: Vec<(String, ImportedCrate)>,
    fingerprints: HashMap<PathBuf, FileFingerprint>,
}

struct RelinkJob {
    deck: usize,
    receiver: Receiver<Result<RelinkResult, String>>,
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
#[derive(Clone)]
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
    deck: usize,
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

// Import metadata often lacks fingerprints. Resolve them alongside relinking,
// before the worker hands the tree back to the event loop.
fn fingerprint_import(playlists: &mut [ImportedPlaylist]) {
    for list in playlists {
        for track in &mut list.tracks {
            if !track.missing
                && track.analysis.fingerprint.is_empty()
                && crate_list::is_supported_audio(&track.path)
                && let Some(fingerprint) = FileFingerprint::from_path(&track.path)
            {
                track.analysis.fingerprint = fingerprint;
            }
        }
        fingerprint_import(&mut list.children);
    }
}

type ValidationBatch = Vec<(PathBuf, FileFingerprint)>;

/// The open database plus the last snapshot known to be on disk. Only the library worker thread
/// touches it after startup.
struct LibraryStore {
    db: LibraryDb,
    baseline: LibrarySnapshot,
}

impl LibraryStore {
    /// Writes the difference from the baseline. The baseline only advances on success, so a failed
    /// save is retried in full by the next one.
    fn save(&mut self, next: LibrarySnapshot) -> Result<(), String> {
        self.db.sync(&self.baseline, &next)?;
        self.baseline = next;
        Ok(())
    }
}

/// `None` is a private in-memory database: tests and headless captures never open the user's
/// real `library.db`.
fn library_target() -> Option<PathBuf> {
    (!(rune::is_headless() || cfg!(test))).then(LibraryDb::default_path)
}

fn open_library(target: Option<PathBuf>) -> Result<(LibraryDb, LibrarySnapshot), String> {
    let db = match target {
        Some(path) => LibraryDb::open(&path)?,
        None => LibraryDb::open_in_memory()?,
    };
    let snapshot = db.load()?;
    Ok((db, snapshot))
}

enum LibraryJob {
    Loaded(usize, u64, PathBuf),
    Validate(ValidationBatch),
    Save(u64, Box<LibrarySnapshot>),
    /// Save this state, then re-read the database. The result stays a candidate baseline.
    Reload(u64, Box<LibrarySnapshot>),
    /// The UI applied that candidate.
    AdoptReload(u64),
    Barrier,
}

enum LibraryResult {
    Loaded(usize, u64, PathBuf, Option<FileFingerprint>),
    Invalid(ValidationBatch),
    Saved(u64, Result<(), String>),
    Reloaded(u64, Result<Box<LibrarySnapshot>, String>),
    Barrier,
}

struct LibraryWorker {
    jobs: mpsc::Sender<LibraryJob>,
    results: Receiver<LibraryResult>,
    handle: std::thread::JoinHandle<()>,
}

impl LibraryWorker {
    fn start(mut store: Option<LibraryStore>) -> std::io::Result<Self> {
        let (jobs, incoming) = mpsc::channel();
        let (outgoing, results) = mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("slktr-library".into())
            .spawn(move || {
                let mut candidate: Option<(u64, LibrarySnapshot)> = None;
                while let Ok(job) = incoming.recv() {
                    let result = match job {
                        LibraryJob::Loaded(deck, id, path) => {
                            let fingerprint = FileFingerprint::from_path(&path);
                            LibraryResult::Loaded(deck, id, path, fingerprint)
                        }
                        LibraryJob::Validate(mut paths) => {
                            paths.retain(|(path, expected)| {
                                FileFingerprint::from_path(path) != Some(*expected)
                            });
                            LibraryResult::Invalid(paths)
                        }
                        LibraryJob::Save(version, snapshot) => {
                            candidate = None;
                            LibraryResult::Saved(
                                version,
                                store.as_mut().map_or_else(
                                    || Err("library database is unavailable".into()),
                                    |store| store.save(*snapshot),
                                ),
                            )
                        }
                        LibraryJob::Reload(token, snapshot) => {
                            candidate = None;
                            let loaded = store.as_mut().map_or_else(
                                || Err("library database is unavailable".into()),
                                |store| {
                                    store.save(*snapshot)?;
                                    store.db.load()
                                },
                            );
                            LibraryResult::Reloaded(
                                token,
                                loaded.map(|loaded| {
                                    candidate = Some((token, loaded.clone()));
                                    Box::new(loaded)
                                }),
                            )
                        }
                        LibraryJob::AdoptReload(token) => {
                            if let Some((_, loaded)) = candidate.take_if(|(id, _)| *id == token)
                                && let Some(store) = store.as_mut()
                            {
                                store.baseline = loaded;
                            }
                            continue;
                        }
                        LibraryJob::Barrier => LibraryResult::Barrier,
                    };
                    if outgoing.send(result).is_err() {
                        break;
                    }
                }
                // Dropping the database here checkpoints the WAL.
                drop(store);
            })?;
        Ok(Self {
            jobs,
            results,
            handle,
        })
    }
}

// Only the UI owns the revision. Never queue a second large snapshot while
// one is being written. Repeated edits share the first pending deadline.
#[derive(Default)]
struct LibraryIo {
    /// Held until the worker starts and takes ownership.
    store: Option<LibraryStore>,
    worker: Option<LibraryWorker>,
    finalized: bool,
    revision: u64,
    writing: Option<u64>,
    pending: Option<Instant>,
}

impl LibraryIo {
    fn send(&mut self, job: LibraryJob) -> Result<(), String> {
        if self.worker.is_none() {
            self.worker = Some(LibraryWorker::start(self.store.take()).map_err(|e| e.to_string())?);
        }
        self.worker
            .as_ref()
            .unwrap()
            .jobs
            .send(job)
            .map_err(|_| "Library worker stopped".into())
    }

    fn schedule(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.pending.get_or_insert_with(Instant::now);
    }
}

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum RecordingUi {
    Idle,
    Capturing(usize),
    Pending(u64),
    ChoosingPath(u64),
    Writing(u64),
}

/// One quick-recall LIVE input preset: buffer target, high-pass cutoff and stereo width.
/// Labels stay immutable; slot colors follow the hot-cue palette by slot index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveInputPreset {
    pub label: &'static str,
    pub buf_ms: f32,
    pub hpf_hz: f32,
    pub width_pct: f32,
}

/// Locked quick Live Input Preset defaults, identical for Deck A and Deck B.
pub const LIVE_INPUT_PRESETS: [[LiveInputPreset; 4]; 2] = [
    [
        LiveInputPreset {
            label: "STREAM / CABLE",
            buf_ms: 45.0,
            hpf_hz: 0.0,
            width_pct: 100.0,
        },
        LiveInputPreset {
            label: "VINYL / DECK",
            buf_ms: 20.0,
            hpf_hz: 35.0,
            width_pct: 100.0,
        },
        LiveInputPreset {
            label: "MIC / MC",
            buf_ms: 15.0,
            hpf_hz: 100.0,
            width_pct: 0.0,
        },
        LiveInputPreset {
            label: "RAW / LINE",
            buf_ms: 25.0,
            hpf_hz: 0.0,
            width_pct: 100.0,
        },
    ],
    [
        LiveInputPreset {
            label: "STREAM / CABLE",
            buf_ms: 45.0,
            hpf_hz: 0.0,
            width_pct: 100.0,
        },
        LiveInputPreset {
            label: "VINYL / DECK",
            buf_ms: 20.0,
            hpf_hz: 35.0,
            width_pct: 100.0,
        },
        LiveInputPreset {
            label: "MIC / MC",
            buf_ms: 15.0,
            hpf_hz: 100.0,
            width_pct: 0.0,
        },
        LiveInputPreset {
            label: "RAW / LINE",
            buf_ms: 25.0,
            hpf_hz: 0.0,
            width_pct: 100.0,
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

/// Mutually exclusive confirmation modal state so only one dialog can ever be active.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingModal {
    Exit,
    Stop,
    DeckDrop(PendingDeckDrop),
    SourceSwitch(PendingSourceSwitch),
}

/// Mutually exclusive header settings popover state (`AUTO` vs `MIX`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HeaderPopover {
    #[default]
    None,
    Auto,
    Mix,
}

pub const MIN_WAVE_ZOOM_SECS: f32 = 2.0;
pub const MAX_WAVE_ZOOM_SECS: f32 = 32.0;
pub const DEFAULT_WAVE_ZOOM_SECS: f32 = 8.0;

pub struct State {
    pub params: Arc<ParamStore>,
    pub engine: Engine,
    pub settings: AppSettings,
    pub dropdowns: DropdownState,
    pub user_preset_name: Option<String>,
    pub sound_preset_active: Option<SoundPresetChoice>,
    pub deck_playing: [bool; 2],
    pub deck_loading: [bool; 2],
    // Pointer step repeats are timed by the existing UI poll, never the audio callback.
    pitch_repeat: [Option<(i8, Instant)>; 2],
    pitch_bend: [bool; 2],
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
    crate_load_failed: bool,
    deck_load_request_id: [u64; 2],
    next_deck_load_id: u64,
    /// Unified Library engine & virtualized row cache (Phase 3).
    pub library: library::LibraryState,
    pub library_search_edit: TextEdit,
    library_search_pending: bool,
    library_focus_pending: bool,
    library_view_revision: u64,
    pub library_view_cache: crate::track_meta::LibraryViewCache,
    pub library_selection: crate::track_meta::LibrarySidebarSelection,
    pub library_sort_column: crate::track_meta::LibrarySortColumn,
    pub library_sort_direction: crate::track_meta::SortDirection,
    library_anchor: Option<PathBuf>,
    library_selected_paths: HashSet<PathBuf>,
    pub(crate) library_menu: Option<(LibraryMenu, f32, f32)>,
    pub(crate) smart_crate_modal: Option<SmartCrateModal>,
    pub(crate) track_tag_modal: Option<TrackTagModal>,
    smart_crate_counts: HashMap<String, usize>,
    library_renaming: Option<String>,
    library_new_tracks: Vec<PathBuf>,
    pub library_selected_row: Option<usize>,
    pub library_key_match_only: bool,
    pub library_bpm_window_active: bool,
    pub library_creating_crate: bool,
    pub library_new_crate_edit: TextEdit,
    pub library_visible: bool,
    pub master_side_mode: [MasterSideMode; 2],
    sampler_drawer: bool,
    /// Destination for library keyboard and MIDI loads.
    pub crate_deck: usize,
    pub crate_scanning: [bool; 2],
    scanning_root: [Option<PathBuf>; 2],
    crate_scan: [Option<Receiver<Result<CrateScanResult, String>>>; 2],
    crate_scan_queue: [VecDeque<PathBuf>; 2],
    /// Tag/audio analysis shared by both decks. Persisted in `library.db`.
    pub analysis_cache: TrackAnalysisCache,
    analysis_worker: AnalysisWorker,
    /// Lazy background album-art extractor and disk-cache owner.
    art_worker: Option<ArtWorker>,
    persistence: LibraryIo,
    ipc: ipc_host::IpcSlot,
    /// Normalized path keys currently queued or resolving in the art worker.
    art_pending: HashSet<String>,
    /// Normalized path keys already known to have no usable embedded art this session.
    art_negative: HashSet<String>,
    /// Every accepted/backlogged analysis path and the fingerprint it was queued with.
    analysis_seen: HashMap<String, FileFingerprint>,
    analysis_backlog: VecDeque<AnalysisRequest>,
    /// Per-path manual beat-grid/downbeat/hot-cue edits that must survive worker merges.
    manual_analysis_edits: HashMap<String, ManualAnalysisEdits>,
    analysis_cache_dirty: bool,
    last_analysis_save: f64,
    import_busy: bool,
    import_rx: Option<Receiver<Result<ImportedCrate, String>>>,
    pending_import_deck: usize,
    relink_job: Option<RelinkJob>,
    pub(crate) bulk_analysis: Option<BulkAnalysisJob>,
    /// Virtual track waiting for the engine's load generation to advance.
    pending_virtual_load: [Option<VirtualTrackId>; 2],
    /// Path whose deck decode should seed analysis with the already-decoded PCM.
    pending_analysis_path: [Option<PathBuf>; 2],
    /// The track path currently loaded on each deck, used to republish clock analysis.
    pub(crate) deck_track_paths: [Option<PathBuf>; 2],
    /// Which deck/crate/pad is under a desktop drag right now. The UI draws accent borders
    /// from this; every drop, reject and drag-leave clears it.
    pub drag_hover: DropHover,
    /// Active in-app track drag hover target (Deck A, Deck B, or Queue insertion slot).
    pub track_drag_hover: Option<TrackDropTarget>,
    /// Mutually exclusive active confirmation modal (Exit, Stop, DeckDrop, or SourceSwitch).
    pub pending_modal: Option<PendingModal>,
    /// Active visible deck index (`0` or `1`) when `LayoutMode::SingleDeck` is selected.
    /// Remains pinned to the outgoing deck during a shadow-deck transition and flips only
    /// after post-mute cleanup completes.
    pub visible_single_deck: usize,
    /// Tracks which deck each physical momentary-kill key (`z`, `x`, `c`, `v`) activated so
    /// releasing Shift before the key never latches the wrong deck.
    held_momentary_kills: [Option<usize>; 4],
    pending_crate_load: [Option<(usize, std::path::PathBuf)>; 2],
    pub input_devices: Vec<InputDeviceInfo>,
    pub deck_input_status: [String; 2],
    pub deck_input_underruns: [u64; 2],
    pub deck_input_overruns: [u64; 2],
    pub live_input_stats: [LiveText; 2],
    /// Runtime-only live input power state per deck (true = ON/active, false = OFF/standby).
    pub deck_live_enabled: [bool; 2],
    /// Runtime-only live input silence per deck. The capture stream stays warm while muted.
    pub deck_input_muted: [bool; 2],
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
    /// Visible span in seconds for the DJ Mode zoomed beatgrid waveforms.
    pub deck_wave_zoom: [f32; 2],
    pub deck_quantize: [bool; 2],
    pub loop_beats: [u8; 2],
    /// Armed beat-jump size per deck (4, 8 or 16 beats).
    pub beat_jump_size: [i32; 2],
    /// Seconds remaining on the Instant Double flash highlight per deck.
    pub instant_double_flash: [f32; 2],
    pub wide_pitch: [bool; 2],
    /// Canvas repaint trigger and lock-free playhead snapshot for zero-rebuild zoomed scrolling.
    pub live_zoom_wave_rev: [LiveRev; 2],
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

    pub status: String,
    /// Top-left hamburger audio/routing menu visibility and trigger anchor.
    pub hamburger_open: bool,
    hamburger_anchor: [f32; 4],
    /// Set after the user confirms EXIT so the close request may proceed.
    exit_confirmed: bool,
    recording: RecordingUi,
    pub sample_names: [String; PAD_COUNT],
    sample_paths: [Option<PathBuf>; PAD_COUNT],
    sample_kit: Option<usize>,
    pub custom_sample_kit_name: Option<String>,
    pending_kit: Option<sample_kit::PendingKit>,
    pub sample_generation: u64,
    pub sample_loading: [bool; PAD_COUNT],
    pending_sample_load: [Option<u64>; PAD_COUNT],
    pub selected_pad: usize,
    pub pad_edit_mode: bool,
    pub shift_held: bool,
    pub last_hit_pad: Option<usize>,
    pub pad_cue_active: Option<usize>,
    pub pad_loop_mask: u16,
    pub live_pad_playhead: Live<f32>,
    pub pad_playhead_visible: bool,
    pub midi: MidiHub,
    midi_batch: Vec<MidiEvent>,
    live_text_buffer: String,
    pub mapping: MappingTable,
    pub learn: LearnSession,
    pub module_presets: [Option<usize>; 4],

    pub live_meters: [Live<f32>; 4],
    pub live_meters_b: [Live<f32>; 4],
    pub live_pad_meters: [Live<f32>; PAD_COUNT],
    pub live_siren: Live<f32>,
    pub live_peak_l: Live<f32>,
    pub live_peak_r: Live<f32>,
    pub live_rms_l: Live<f32>,
    pub live_rms_r: Live<f32>,
    pub live_gr: LiveText,
    pub live_gr_segment: SegmentMeter,
    pub live_gr_cells: [Live<f32>; 12],
    pub live_master_segments: [SegmentMeter; 2],
    pub live_band_segments: [[SegmentMeter; 4]; 2],
    pub live_echo_return: Live<f32>,
    pub live_reverb_return: Live<f32>,
    pub live_echo_return_segment: SegmentMeter,
    pub live_reverb_return_segment: SegmentMeter,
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
    clip_until: f64,
    clip_until_lr: [f64; 2],
    last_poll: f64,
    last_gr_tenths: i32,
    last_elapsed_secs: [i64; 2],
    last_remaining_secs: [i64; 2],
    last_elapsed_tenths: [i64; 2],
    last_remaining_tenths: [i64; 2],
    pub(crate) autodj: autodj::AutoDjEngine,
    autodj_clock: f64,
    pub header_popover: HeaderPopover,
    pub auto_popover_anchor: [f32; 4],
    pub mix_popover_anchor: [f32; 4],
    auto_crossfade: AutoCrossfade,
    pub queue_panel_open: bool,
    pub(crate) sidebar_width: f32,
    pub(crate) queue_width: f32,
    fx_visible: bool,
    pub reset_library_confirm: bool,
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
        state.start_ipc_if_enabled();
        state
    }

    /// `target` is the library database file, or `None` for a private in-memory one.
    fn with_library(target: Option<PathBuf>) -> Self {
        let params = Arc::new(ParamStore::new());
        let mut settings = match preset::load_settings() {
            Ok(Some(settings)) => settings,
            Ok(None) => AppSettings::default(),
            Err(error) => {
                eprintln!("slktr settings: {error}");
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
        #[cfg(debug_assertions)]
        staging::apply_transport_stage(&params);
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
            settings.output_device.clone(),
            settings.phones_output.clone(),
            rune::is_headless(),
        );
        settings.output_device = output_selection.device;
        settings.phones_output = output_selection.phones_output;
        let output_status = output_selection.note;
        let settings_normalized =
            settings.output_device != initial_output || settings.phones_output != initial_phones;
        engine.configure_deck_inputs([
            settings.deck_a_input_device.clone(),
            settings.deck_b_input_device.clone(),
        ]);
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
                Some(LibraryStore {
                    db,
                    baseline: snapshot.clone(),
                }),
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
        let deck_positions = std::array::from_fn(|deck| engine.position_deck_seconds(deck));
        let live_playhead_seconds =
            std::array::from_fn(|deck| Arc::new(AtomicU64::new(deck_positions[deck].to_bits())));
        let last_zoom_position = deck_positions;
        let deck_loading = std::array::from_fn(|deck| engine.deck_loading(deck));
        let deck_playing = std::array::from_fn(|deck| engine.is_playing_deck(deck));
        let deck_backspinning = std::array::from_fn(|deck| engine.is_backspinning(deck));
        let input_devices = engine.cached_live_input_devices();
        let deck_input_status = std::array::from_fn(|deck| engine.deck_input_status(deck));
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
        let sample_generation = engine.sample_generation();
        let sample_loading = engine.sample_loading_slots();
        let mapping = match preset::load_default_mapping() {
            Ok(Some(table)) => table,
            Ok(None) => MappingTable::builtin(),
            Err(error) => {
                eprintln!("slktr midi map: {error}");
                MappingTable::builtin()
            }
        };
        let user_preset_name = match preset::load_default_preset() {
            Ok(Some(preset)) => Some(preset.name),
            Ok(None) => None,
            Err(error) => {
                eprintln!("slktr preset: {error}");
                None
            }
        };
        // A persisted `loaded` index describes the previous session, so never paint LOADED
        // until this session has actually loaded that row.
        clear_session_crate_markers(&mut crate_a, &mut crate_b);
        let crate_load_failed = crate_error.is_some();
        let ipc = ipc_host::IpcSlot::new(crate_error.clone());
        let status = crate_error.map_or_else(
            || {
                if !demo_loaded {
                    "Library restored. Load a track onto Deck A or Deck B.".to_owned()
                } else if settings.layout == LayoutMode::SingleDeck {
                    "Demo riddim loaded on Deck A. Start cutting bands.".to_owned()
                } else {
                    "Demo riddim loaded on Deck A. Load Deck B, then start cutting bands."
                        .to_owned()
                }
            },
            |error| {
                if demo_loaded {
                    format!("Demo riddim loaded on Deck A. Library unavailable: {error}")
                } else {
                    format!("Library restored. Library unavailable: {error}")
                }
            },
        );
        let initial_side_mode = MasterSideMode::for_console_mode(settings.console_mode);
        let queue_width = f32::from(settings.queue_panel_width);
        let initial_sidebar_width = f32::from(settings.library_sidebar_width);
        let mut state = Self {
            params,
            engine,
            settings,
            dropdowns: DropdownState::default(),
            user_preset_name,
            sound_preset_active: None,
            deck_playing,
            deck_loading,
            pitch_repeat: [None; 2],
            pitch_bend: [false; 2],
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
            crate_load_failed,
            deck_load_request_id: [0, 0],
            next_deck_load_id: 1,
            library,
            library_search_edit: TextEdit::default(),
            library_search_pending: false,
            library_focus_pending: false,
            library_view_revision: 0,
            library_view_cache: crate::track_meta::LibraryViewCache::default(),
            library_selection: crate::track_meta::LibrarySidebarSelection::AllTracks,
            library_sort_column: crate::track_meta::LibrarySortColumn::Default,
            library_sort_direction: crate::track_meta::SortDirection::Asc,
            library_anchor: None,
            library_selected_paths: HashSet::new(),
            library_menu: None,
            smart_crate_modal: None,
            track_tag_modal: None,
            smart_crate_counts: HashMap::new(),
            library_renaming: None,
            library_new_tracks: Vec::new(),
            library_selected_row: None,
            library_key_match_only: false,
            library_bpm_window_active: false,
            library_creating_crate: false,
            library_new_crate_edit: TextEdit::default(),
            library_visible: true,
            master_side_mode: [initial_side_mode; 2],
            hamburger_open: false,
            hamburger_anchor: [0.0; 4],
            sampler_drawer: false,
            crate_deck: 0,
            crate_scanning: [false; 2],
            scanning_root: [None, None],
            crate_scan: [None, None],
            crate_scan_queue: std::array::from_fn(|_| VecDeque::new()),
            analysis_cache,
            analysis_worker: AnalysisWorker::new(),
            art_worker: None,
            persistence: LibraryIo {
                store,
                ..LibraryIo::default()
            },
            ipc,
            art_pending: HashSet::new(),
            art_negative: HashSet::new(),
            analysis_seen: HashMap::new(),
            analysis_backlog: VecDeque::new(),
            manual_analysis_edits: HashMap::new(),
            analysis_cache_dirty: false,
            last_analysis_save: 0.0,
            import_busy: false,
            import_rx: None,
            pending_import_deck: 0,
            relink_job: None,
            bulk_analysis: None,
            pending_virtual_load: [None, None],
            pending_analysis_path: [None, None],
            deck_track_paths: [None, None],
            drag_hover: DropHover::default(),
            pending_crate_load: [None, None],
            input_devices,
            deck_input_status,
            deck_input_underruns: [0; 2],
            deck_input_overruns: [0; 2],
            live_input_stats: std::array::from_fn(|_| LiveText::new("UR 0 · OR 0")),
            deck_live_enabled: [true; 2],
            deck_input_muted: [false; 2],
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
            live_presets: LIVE_INPUT_PRESETS,
            live_preset_active: [Some(3); 2],
            live_preset_save_armed: [false; 2],
            live_clock_bpm: std::array::from_fn(|_| LiveText::new("— BPM")),
            live_beat_phase: Live::new(0.0),
            live_downbeat_pulse: Live::new(0.35),
            live_deck_beat_phase: std::array::from_fn(|_| Live::new(0.0)),
            live_deck_downbeat_pulse: std::array::from_fn(|_| Live::new(0.25)),
            deck_wave_zoom: [DEFAULT_WAVE_ZOOM_SECS; 2],
            deck_quantize: [false; 2],
            loop_beats: [4; 2],
            beat_jump_size: [4, 4],
            instant_double_flash: [0.0, 0.0],
            wide_pitch: [false; 2],
            live_zoom_wave_rev: std::array::from_fn(|_| LiveRev::new()),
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
            pending_modal: None,
            visible_single_deck: 0,
            held_momentary_kills: [None; 4],
            recording: RecordingUi::Idle,
            sample_names,
            sample_paths: std::array::from_fn(|_| None),
            sample_generation,
            sample_loading,
            pending_sample_load: [None; PAD_COUNT],
            sample_kit: None,
            custom_sample_kit_name: None,
            pending_kit: None,
            selected_pad: 0,
            pad_edit_mode: false,
            shift_held: false,
            last_hit_pad: None,
            pad_cue_active: None,
            pad_loop_mask: 0,
            live_pad_playhead: Live::new(0.0),
            pad_playhead_visible: false,
            midi: MidiHub::new(),
            midi_batch: Vec::with_capacity(128),
            live_text_buffer: String::with_capacity(48),
            mapping,
            learn: LearnSession::new(),
            module_presets: [None; 4],
            live_meters: std::array::from_fn(|_| Live::new(0.0)),
            live_meters_b: std::array::from_fn(|_| Live::new(0.0)),
            live_pad_meters: std::array::from_fn(|_| Live::new(0.0)),
            live_siren: Live::new(0.0),
            live_peak_l: Live::new(0.0),
            live_peak_r: Live::new(0.0),
            live_rms_l: Live::new(0.0),
            live_rms_r: Live::new(0.0),
            live_gr: LiveText::new("GR 0.0 dB"),
            live_gr_segment: SegmentMeter::new(),
            live_gr_cells: std::array::from_fn(|_| Live::new(0.0)),
            live_master_segments: std::array::from_fn(|_| SegmentMeter::new()),
            live_band_segments: std::array::from_fn(|_| {
                std::array::from_fn(|_| SegmentMeter::new())
            }),
            live_echo_return: Live::new(0.0),
            live_reverb_return: Live::new(0.0),
            live_echo_return_segment: SegmentMeter::new(),
            live_reverb_return_segment: SegmentMeter::new(),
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
            clip_until: 0.0,
            clip_until_lr: [0.0; 2],
            last_poll: -1.0,
            last_gr_tenths: i32::MIN,
            last_elapsed_secs: [i64::MIN; 2],
            last_remaining_secs: [i64::MIN; 2],
            last_elapsed_tenths: [i64::MIN; 2],
            last_remaining_tenths: [i64::MIN; 2],
            autodj: Default::default(),
            autodj_clock: 0.0,
            header_popover: HeaderPopover::None,
            auto_popover_anchor: [0.; 4],
            mix_popover_anchor: [0.; 4],
            auto_crossfade: AutoCrossfade::default(),
            queue_panel_open: true,
            sidebar_width: initial_sidebar_width,
            queue_width,
            fx_visible: true,
            reset_library_confirm: false,
        };
        if std::env::args().any(|argument| argument == "--autoplay") {
            state.engine.play_deck(0);
            state.deck_playing[0] = true;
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
            staging::apply_smart_crate_stage_env(&mut state);
            staging::apply_footer_stage_env(&mut state);
        }
        // A missing device or an unavailable phone route is normalised to a valid fallback at
        // boot; write that back only when normalisation changed the persisted selection.
        if settings_normalized {
            let _ = preset::save_settings(&state.settings);
        }
        state.sync_single_deck_audio();
        state.rebuild_library_cache();
        state
    }

    pub fn param(&self, id: ParamId) -> f32 {
        self.params.get(id)
    }

    fn arm_learn(&mut self, id: ParamId) -> bool {
        if !self.learn.arm(id) {
            return false;
        }
        self.status = format!(
            "MIDI learn: {} armed. Move a control or send CC/Note. Backspace clears.",
            id.name()
        );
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
        if self.arm_learn(id) {
            return;
        }
        self.sound_preset_active = None;
        self.params.set_bool(id, !self.params.get_bool(id));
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
            format!("{} is the master clock.", deck_label(deck))
        } else {
            "Master clock released.".to_owned()
        };
    }

    pub fn fx_hold_active(&self, deck: usize) -> bool {
        self.fx_hold[deck.min(1)]
    }

    /// Applies a runtime FX HOLD state. This never touches `ParamStore`, presets or crate files.
    pub fn set_fx_hold(&mut self, deck: usize, held: bool) {
        let deck = deck.min(1);
        if self.fx_hold[deck] == held {
            self.engine.set_deck_fx_hold(deck, held);
            return;
        }
        self.fx_hold[deck] = held;
        self.engine.set_deck_fx_hold(deck, held);
        self.status = if held {
            format!(
                "{} FX HOLD: {}.",
                deck_label(deck),
                if self.params.get_bool(ParamId::DECK_FX_ENABLED[deck]) {
                    "clean dry punch"
                } else {
                    "wet FX punch"
                }
            )
        } else {
            format!("{} FX HOLD released.", deck_label(deck))
        };
    }

    /// UI paddle entry point: while learn is active, the press arms the momentary action instead
    /// of holding the FX gate.
    pub fn hold_fx(&mut self, deck: usize, held: bool) {
        let deck = deck.min(1);
        let action = MidiAction::DeckFxHold(deck);
        if held && self.learn.active() {
            self.learn.arm_action(action);
            self.status = format!(
                "MIDI learn: {} armed. Send a Note On or CC.",
                action_label(action)
            );
            return;
        }
        // The release half of the click that armed Learn must not erase the armed status or
        // write a hold state.
        if !held && self.learn.active() && self.learn.armed() == Some(LearnTarget::Action(action)) {
            return;
        }
        self.set_fx_hold(deck, held);
    }

    pub fn toggle_midi_learn(&mut self) {
        if self.learn.toggle() {
            self.status =
                "MIDI learn on. Click a control, then move a controller or send a note.".into();
        } else {
            self.status = "MIDI learn off.".into();
        }
    }

    pub fn clear_armed_mapping(&mut self) {
        let Some(target) = self.learn.selected() else {
            self.status = "MIDI learn: no control is armed.".into();
            return;
        };
        let name = match target {
            LearnTarget::Param(id) => {
                self.mapping.clear_param(id);
                id.name().to_owned()
            }
            LearnTarget::Action(action) => {
                self.mapping.clear_action(action);
                action_label(action).to_owned()
            }
        };
        self.learn.clear_armed();
        match preset::save_default_mapping(&self.mapping) {
            Ok(()) => self.status = format!("Cleared MIDI bindings for {name}."),
            Err(error) => {
                self.status = format!("Cleared in memory; could not save mapping: {error}")
            }
        }
    }

    pub fn toggle_play(&mut self, deck: usize) {
        self.disengage_manual_override();
        self.engine.toggle_play_deck(deck);
        self.deck_playing[deck] = self.engine.is_playing_deck(deck);
        let label = deck_label(deck);
        self.status = if self.deck_playing[deck] {
            format!("{label} playing. Cut the bands, then throw a hit into echo.")
        } else {
            format!("{label} paused. The echo and reverb tails keep running.")
        };
    }

    pub fn show_exit_confirm(&self) -> bool {
        matches!(self.pending_modal, Some(PendingModal::Exit))
    }

    pub fn stop_pending(&self) -> bool {
        matches!(self.pending_modal, Some(PendingModal::Stop))
    }

    pub fn pending_deck_drop(&self) -> Option<&PendingDeckDrop> {
        match self.pending_modal.as_ref() {
            Some(PendingModal::DeckDrop(pending)) => Some(pending),
            _ => None,
        }
    }

    pub fn pending_source_switch(&self) -> Option<&PendingSourceSwitch> {
        match self.pending_modal.as_ref() {
            Some(PendingModal::SourceSwitch(pending)) => Some(pending),
            _ => None,
        }
    }

    /// Global Stop / Panic: pauses both decks, stops the sampler, silences active live inputs,
    /// releases FX holds and clears runaway echo/reverb tails. User settings, presets, gains,
    /// isolators, crossfader, master and recorded takes are left untouched. Idempotent and safe
    /// during MIDI learn (it writes parameters directly and never arms learn).
    fn request_stop(&mut self) {
        self.pending_modal = Some(PendingModal::Stop);
    }
    fn resolve_stop(&mut self, confirmed: bool) {
        if matches!(self.pending_modal, Some(PendingModal::Stop)) {
            self.pending_modal = None;
            if confirmed {
                self.global_stop();
            }
        }
    }
    pub fn global_stop(&mut self) {
        self.disengage_manual_override();
        for deck in 0..2 {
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
        let live = [
            self.deck_source_live(0) || self.engine.deck_source_live(0),
            self.deck_source_live(1) || self.engine.deck_source_live(1),
        ];
        let next_muted = global_stop_params_and_mutes(&self.params, live, self.deck_input_muted);
        for deck in 0..2 {
            if next_muted[deck] != self.deck_input_muted[deck] || live[deck] {
                self.deck_input_muted[deck] = next_muted[deck];
                self.engine.set_deck_live_muted(deck, next_muted[deck]);
            }
            self.engine.set_deck_fx_hold(deck, false);
            self.fx_hold[deck] = false;
        }
        self.engine.clear_fx_tails();
        self.status =
            "GLOBAL STOP — decks paused, sampler stopped, live inputs muted, FX tails cleared."
                .into();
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
        close_activity_reasons_for(playing, live, looping_pads, recording)
    }

    /// Status lines shown by the custom exit confirmation modal. Empty for a clean close.
    pub(crate) fn exit_confirm_reasons(&self) -> Vec<&'static str> {
        self.close_activity_reasons()
    }

    /// Opens the custom in-app exit modal unless the exit has already been confirmed.
    pub fn request_exit_confirmation(&mut self) {
        if !self.exit_confirmed {
            self.pending_modal = Some(PendingModal::Exit);
        }
    }

    /// Cancels the exit confirmation modal and keeps the app running.
    pub fn cancel_exit_confirmation(&mut self) {
        if matches!(self.pending_modal, Some(PendingModal::Exit)) {
            self.pending_modal = None;
        }
    }

    /// Confirms exiting: hides the modal and allows the pending close to proceed.
    pub fn confirm_exit_confirmation(&mut self) {
        if matches!(self.pending_modal, Some(PendingModal::Exit)) {
            self.pending_modal = None;
        }
        self.exit_confirmed = true;
    }

    pub fn toggle_kill(&mut self, index: usize) {
        self.toggle_band_kill(0, index);
    }

    pub fn set_momentary_kill(&mut self, index: usize, active: bool) {
        self.set_band_momentary_kill(0, index, active);
    }

    pub fn toggle_band_kill(&mut self, deck: usize, index: usize) {
        self.disengage_manual_override();
        let id = ParamId::BAND_KILLS[deck][index];
        if self.arm_learn(id) {
            return;
        }
        self.params.set_bool(id, !self.params.get_bool(id));
    }

    pub fn set_band_momentary_kill(&mut self, deck: usize, index: usize, active: bool) {
        self.disengage_manual_override();
        let id = ParamId::BAND_KILL_MOMENTARIES[deck][index];
        if self.arm_learn(id) {
            return;
        }
        self.params.set_bool(id, active);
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
            let active_deck = match self.autodj.phase {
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
            Ok(()) => format!("Console layout: {}.", layout.label()),
            Err(error) => format!("Could not save settings: {error}"),
        };
    }

    pub fn toggle_layout(&mut self) {
        self.set_layout(self.settings.layout.toggled());
    }

    pub fn console_mode(&self) -> ConsoleMode {
        self.settings.console_mode
    }

    pub fn set_console_mode(&mut self, mode: ConsoleMode) {
        self.header_popover = HeaderPopover::None;
        self.close_dropdown();
        self.settings.console_mode = mode;
        self.master_side_mode = [MasterSideMode::for_console_mode(mode); 2];
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => format!("Console mode: {}.", mode.label()),
            Err(error) => format!("Could not save settings: {error}"),
        };
    }

    pub fn master_side_mode(&self, deck: usize) -> MasterSideMode {
        self.master_side_mode[deck.min(1)]
    }

    pub fn set_master_side_mode(&mut self, deck: usize, mode: MasterSideMode) {
        let deck = deck.min(1);
        self.master_side_mode[deck] = mode;
        self.status = format!(
            "{} master bank: {}.",
            deck_label(deck),
            match mode {
                MasterSideMode::Fx => "FX",
                MasterSideMode::Iso => "ISO",
            }
        );
    }

    pub fn toggle_console_mode(&mut self) {
        self.set_console_mode(self.settings.console_mode.toggled());
    }

    pub fn toggle_dj_library(&mut self) {
        self.header_popover = HeaderPopover::None;
        self.library_visible = !self.library_visible;
        self.library_menu = None;
        self.library_cancel_create_crate();
        if self.library_visible {
            self.queue_panel_open = true;
            self.status = "Library view active.".to_owned();
        } else {
            self.status = "Isolators visible.".to_owned();
        }
    }

    pub fn toggle_fx_console(&mut self) {
        self.fx_visible = !self.fx_visible;
    }

    pub fn deck_artist(&self, deck: usize) -> &str {
        &self.deck_artists[deck.min(1)]
    }

    fn bump_deck_load_request(&mut self, deck: usize) -> u64 {
        let deck = deck.min(1);
        let id = self.next_deck_load_id;
        self.next_deck_load_id = self.next_deck_load_id.wrapping_add(1).max(1);
        self.deck_load_request_id[deck] = id;
        id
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
        if let Err(error) = preset::save_settings(&self.settings) {
            self.status = format!("Could not save sampler preference: {error}");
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
        self.library_search_pending = false;
        self.library_view_revision = self.library_view_revision.wrapping_add(1);
        self.refresh_smart_crate_counts();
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

    pub fn smart_crate_count(&self, id: &str) -> usize {
        self.smart_crate_counts.get(id).copied().unwrap_or(0)
    }

    pub(crate) fn refresh_smart_crate_counts(&mut self) {
        self.smart_crate_counts =
            smart_crate::evaluate_smart_crate_counts(&self.library, &self.analysis_cache)
                .into_iter()
                .collect();
    }

    pub(crate) fn open_smart_crate_modal_create(&mut self) {
        self.library_menu = None;
        self.track_tag_modal = None;
        self.smart_crate_modal = Some(SmartCrateModal {
            id: None,
            name: TextEdit::default(),
            match_mode: MatchMode::All,
            rules: vec![SmartCrateRuleDraft::default()],
            error: None,
        });
    }

    pub(crate) fn open_smart_crate_modal_edit(&mut self, id: &str) {
        let Some(smart_crate) = self.library.smart_crate(id).cloned() else {
            return;
        };
        self.library_menu = None;
        self.track_tag_modal = None;
        self.smart_crate_modal = Some(SmartCrateModal {
            id: Some(smart_crate.id.clone()),
            name: TextEdit::new(&smart_crate.name),
            match_mode: smart_crate.match_mode,
            rules: smart_crate
                .rules
                .iter()
                .map(SmartCrateRuleDraft::from_rule)
                .collect(),
            error: None,
        });
    }

    pub(crate) fn close_smart_crate_modal(&mut self) {
        self.smart_crate_modal = None;
    }

    pub(crate) fn close_track_tag_modal(&mut self) {
        self.track_tag_modal = None;
    }

    pub(crate) fn close_any_editor_modal(&mut self) {
        self.smart_crate_modal = None;
        self.track_tag_modal = None;
    }

    pub(crate) fn save_smart_crate_modal(&mut self) {
        let Some(modal) = self.smart_crate_modal.as_ref() else {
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
                self.smart_crate_modal = None;
                if editing_id.is_none() {
                    self.library_selection = track_meta::LibrarySidebarSelection::SmartCrate(id);
                    self.clear_library_selection();
                }
                self.library.invalidate_indexes();
                self.rebuild_library_cache();
                self.schedule_library_save();
                self.status = format!("Smart Crate saved: {saved_name}");
            }
            Err(error) => {
                if let Some(modal) = self.smart_crate_modal.as_mut() {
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
            self.status = "Smart Crate deleted.".into();
        }
        removed
    }

    pub(crate) fn delete_smart_crate_from_modal(&mut self) {
        let Some(id) = self
            .smart_crate_modal
            .as_ref()
            .and_then(|modal| modal.id.clone())
        else {
            return;
        };
        self.smart_crate_modal = None;
        if !self.delete_smart_crate(&id) {
            self.status = "Smart Crate no longer exists.".into();
        }
    }

    pub(crate) fn open_track_tag_modal(&mut self, path: PathBuf) {
        self.library_menu = None;
        self.smart_crate_modal = None;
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
        self.track_tag_modal = Some(TrackTagModal {
            path,
            title,
            genre: TextEdit::new(&genre),
            riddim: TextEdit::new(&riddim),
            tags: TextEdit::new(&tags),
            error: None,
        });
    }

    pub(crate) fn save_track_tag_modal(&mut self) {
        let Some(modal) = self.track_tag_modal.as_ref() else {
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
        self.track_tag_modal = None;
        self.save_track_tags(path, genre, riddim, tags);
    }

    pub fn save_track_tags(
        &mut self,
        path: PathBuf,
        genre: String,
        riddim: String,
        tags: Vec<String>,
    ) {
        self.analysis_cache.set_track_tags(
            &path,
            track_meta::normalize_tag_text(&genre),
            track_meta::normalize_tag_text(&riddim),
            tags,
        );
        self.analysis_cache_dirty = true;
        self.library.invalidate_analysis();
        self.republish_analysis_for_path(&path);
        self.rebuild_library_cache();
        self.schedule_library_save();
        let title = self.library.title_for_path(&path);
        self.status = format!("Saved tags: {title}");
    }

    fn begin_crate_edit(&mut self, rename: Option<String>, paths: Vec<PathBuf>) {
        self.library_menu = None;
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
        self.library_menu = None;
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
        use LibraryAction::*;
        use track_meta::LibrarySidebarSelection as Source;
        self.library_menu = None;
        let changed = match action {
            CreateCrate(name) => {
                if !self.library.create_custom_crate(&name) {
                    self.status = "Enter a unique crate name.".into();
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
                    self.status = "Enter a unique crate name.".into();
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
                    self.crate_scan_queue[deck].retain(|p| !p.starts_with(&folder));
                    if self.scanning_root[deck]
                        .as_ref()
                        .is_some_and(|p| p.starts_with(&folder))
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
            self.status = format!("Track missing on disk: {}", row.title);
            return;
        }
        self.load_library_path(deck, row.path);
    }

    /// Unified user-initiated deck load entry point. Guards both playing decks and active
    /// `LIVE` decks consistently across library clicks, queue loads, context menus, file dialogs,
    /// in-app drag-and-drop, and OS file drops.
    pub fn load_track_with_policy(
        &mut self,
        deck: usize,
        path: PathBuf,
        autoplay: bool,
        confirm_if_playing: bool,
    ) {
        let deck = deck.min(1);
        self.library_menu = None;
        let was_live = self.deck_source_live(deck);
        let live_on = self.deck_live_is_on(deck);
        let playing = !was_live && (self.engine.is_playing_deck(deck) || self.deck_playing[deck]);
        if confirm_if_playing && (playing || live_on) {
            let title = self.library.title_for_path(&path);
            self.pending_modal = Some(PendingModal::DeckDrop(PendingDeckDrop {
                deck,
                path,
                title,
                autoplay,
                was_live,
            }));
            return;
        }
        self.execute_track_load(deck, path, autoplay, was_live);
    }

    /// Smart double-click load from the library table: loads paused (`autoplay = false`).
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
                    && !self.deck_loading[d]
                    && !self.engine.deck_loading(d)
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
        self.load_track_with_policy(target, path, false, true);
    }

    fn execute_track_load(&mut self, deck: usize, path: PathBuf, autoplay: bool, was_live: bool) {
        let deck = deck.min(1);
        self.library_menu = None;
        if was_live {
            self.set_deck_source(deck, false);
        }
        if self.autodj.is_busy() {
            self.disengage_manual_override();
        } else {
            self.auto_crossfade.cancel();
            self.autodj.clear_preload_for_deck(deck);
        }
        self.request_external_track(deck, path.clone(), autoplay);
        self.library.mark_played(&path);
        self.schedule_library_save();
        self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
    }

    fn load_library_path(&mut self, deck: usize, path: PathBuf) {
        self.load_track_with_policy(deck, path, true, true);
    }

    pub fn library_toggle_row_prepare(&mut self, index: usize) {
        let Some(row) = self.library_row_view(index) else {
            return;
        };
        let added = self.library.toggle_prepare(&row.path);
        self.status = if added {
            format!("Added to Prepare: {}", row.title)
        } else {
            format!("Removed from Prepare: {}", row.title)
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
        if self.library.move_prepare(index, delta) {
            self.rebuild_library_cache();
            self.schedule_library_save();
        }
    }

    pub fn queue_remove(&mut self, index: usize) {
        if self.library.remove_prepare_at(index) {
            self.rebuild_library_cache();
            self.schedule_library_save();
        }
    }

    pub fn queue_clear(&mut self) {
        if self.library.clear_prepare() {
            self.status = "Cleared Prepare queue.".into();
            self.rebuild_library_cache();
            self.schedule_library_save();
        }
    }

    pub fn queue_load_to_deck(&mut self, index: usize, deck: usize) {
        let Some(path) = self.library.prepare.get(index).cloned() else {
            return;
        };
        self.load_library_path(deck, path);
    }

    pub fn set_track_drag_hover(&mut self, target: Option<TrackDropTarget>) {
        self.track_drag_hover = target;
    }

    pub fn is_deck_track_drag_hovered(&self, deck: usize) -> bool {
        matches!(
            (deck.min(1), self.track_drag_hover),
            (0, Some(TrackDropTarget::DeckA)) | (1, Some(TrackDropTarget::DeckB))
        )
    }

    pub fn queue_drop_insert_index(&self) -> Option<usize> {
        match self.track_drag_hover {
            Some(TrackDropTarget::Queue { insert_index }) => Some(insert_index),
            _ => None,
        }
    }

    pub fn handle_track_drop(&mut self, payload: TrackDragPayload, target: TrackDropTarget) {
        self.track_drag_hover = None;
        match target {
            TrackDropTarget::Queue { insert_index } => {
                let changed = match payload {
                    TrackDragPayload::QueueItem { source_index, .. } => {
                        self.library.reorder_prepare(source_index, insert_index)
                    }
                    TrackDragPayload::LibraryTrack { path, title } => {
                        let ok = self.library.insert_prepare_at(&path, insert_index);
                        if ok {
                            self.status = format!("Queued: {title}");
                        }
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
                self.load_track_with_policy(deck, path, false, true);
            }
        }
    }

    pub fn confirm_pending_deck_drop(&mut self) {
        if let Some(PendingModal::DeckDrop(pending)) = self.pending_modal.take() {
            self.execute_track_load(
                pending.deck,
                pending.path,
                pending.autoplay,
                pending.was_live,
            );
        }
    }

    pub fn cancel_pending_deck_drop(&mut self) {
        if matches!(self.pending_modal, Some(PendingModal::DeckDrop(_))) {
            self.pending_modal = None;
        }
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

    pub fn reset_library(&mut self) {
        self.cancel_bulk_analysis();
        self.analysis_seen.clear();
        for deck in 0..2 {
            self.crate_scan[deck] = None;
            self.crate_scan_queue[deck].clear();
            self.crate_scanning[deck] = false;
            self.scanning_root[deck] = None;
        }
        self.import_rx = None;
        self.import_busy = false;
        self.relink_job = None;
        self.library.reset();
        self.crate_a = CrateList::default();
        self.crate_b = CrateList::default();
        self.analysis_cache = track_meta::TrackAnalysisCache::default();
        self.library_selection = track_meta::LibrarySidebarSelection::AllTracks;
        self.library_search_edit = rune::TextEdit::new("");
        self.library_key_match_only = false;
        self.library_bpm_window_active = false;
        self.library_menu = None;
        self.smart_crate_modal = None;
        self.track_tag_modal = None;
        self.smart_crate_counts.clear();
        self.reset_library_confirm = false;
        self.rebuild_library_cache();
        self.flush_library_save_now();
        self.status = "Library reset.".into();
    }

    fn flush_library_save_now(&mut self) {
        if self.crate_load_failed {
            return;
        }
        self.persistence.pending = None;
        self.persistence.revision = self.persistence.revision.wrapping_add(1);
        let version = self.persistence.revision;
        let snapshot = Box::new(LibrarySnapshot {
            library: self.library.clone(),
            decks: [self.crate_a.clone(), self.crate_b.clone()],
            analysis: self.analysis_cache.clone(),
        });
        if let Err(error) = self.persistence.send(LibraryJob::Save(version, snapshot)) {
            self.status = error;
            return;
        }
        self.persistence.writing = Some(version);
        if self.persistence.send(LibraryJob::Barrier).is_ok()
            && let Some(worker) = self.persistence.worker.take()
        {
            while let Ok(result) = worker.results.recv() {
                if matches!(result, LibraryResult::Barrier) {
                    break;
                }
                self.apply_library_result(result);
            }
            self.persistence.worker = Some(worker);
        }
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
                self.status = format!("Could not save queue width: {error}");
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
                self.status = format!("Could not save sidebar width: {error}");
            }
        }
    }

    pub fn reset_sidebar_width(&mut self) {
        let default = preset::SIDEBAR_WIDTH_DEFAULT;
        self.sidebar_width = f32::from(default);
        if self.settings.library_sidebar_width != default {
            self.settings.library_sidebar_width = default;
            if let Err(error) = preset::save_settings(&self.settings) {
                self.status = format!("Could not save sidebar width: {error}");
            }
        }
        self.status = "Library sidebar width reset.".into();
    }

    pub fn library_relink_row(&mut self, index: usize, tx: &mut Tx) {
        if let Some(row) = self.library_row_view(index) {
            self.status = format!("Choose folder to relink missing track: {}", row.title);
        }
        ui::actions::relink_crate(tx);
    }

    /// High-resolution 128-frame peak envelope for zoomed waveforms, zero-copy shared slice.
    pub fn deck_zoom_peaks(&self, deck: usize) -> Option<Arc<[f32]>> {
        self.engine.track_deck_zoom_peaks(deck)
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
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => format!("Skin: {}.", theme.label()),
            Err(error) => format!("Could not save settings: {error}"),
        };
    }

    pub fn cycle_theme(&mut self) {
        let index = self.settings.theme.index();
        self.set_theme(Theme::ALL[(index + 1) % Theme::ALL.len()]);
    }

    pub fn cycle_input_routing(&mut self) {
        let routing = (self.params.get_choice(ParamId::INPUT_ROUTING) + 1) % 3;
        self.set_param(ParamId::INPUT_ROUTING, routing as f32);
        self.status = format!(
            "Live input routing: {}.",
            ParamId::INPUT_ROUTING.spec().variants[routing]
        );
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
            "Dub filter: music only. FX returns bypass the filter.".into()
        } else {
            "Dub filter: master. FX returns are filtered too.".into()
        };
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
            "Echo time in milliseconds.".into()
        } else {
            "Echo locked to tempo.".into()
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
            "Echo clock lock on: Tape Echo follows the master clock with tempo sync enabled.".into()
        } else {
            "Echo clock lock off; tempo sync unchanged.".into()
        };
    }

    pub fn cycle_echo_division(&mut self) {
        if self.arm_learn(ParamId::ECHO_DIVISION) {
            return;
        }
        let division = (self.params.get_choice(ParamId::ECHO_DIVISION) + 1) % 3;
        self.params.set(ParamId::ECHO_DIVISION, division as f32);
        self.status = format!(
            "Echo division: {}",
            ParamId::ECHO_DIVISION.spec().variants[division]
        );
    }

    pub fn toggle_reverb_type(&mut self) {
        if self.arm_learn(ParamId::REVERB_TYPE) {
            return;
        }
        let spring = self.params.get_choice(ParamId::REVERB_TYPE) == 0;
        self.params
            .set(ParamId::REVERB_TYPE, if spring { 1.0 } else { 0.0 });
        self.status = if spring {
            "Reverb: room (Freeverb).".into()
        } else {
            "Reverb: spring tank.".into()
        };
    }

    pub fn tap_tempo(&mut self) {
        let Some(bpm) = self.tap_tempo.tap() else {
            self.status = "Tap again to set the tempo.".into();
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
        self.status = format!("Tempo {bpm:.1} BPM.");
    }

    pub fn set_punch(&mut self, id: ParamId, active: bool) {
        if self.arm_learn(id) {
            return;
        }
        self.params.set_bool(id, active);
    }

    pub fn siren_press(&mut self) {
        if self.arm_learn(ParamId::SIREN_TRIGGER) {
            return;
        }
        self.params.set_bool(ParamId::SIREN_TRIGGER, true);
    }

    pub fn siren_release(&mut self) {
        if self.learn.active() {
            return;
        }
        if !self.params.get_bool(ParamId::SIREN_LATCH) {
            self.params.set_bool(ParamId::SIREN_TRIGGER, false);
        }
    }

    pub fn siren_fire(&mut self, active: bool) {
        if self.arm_learn(ParamId::SIREN_TRIGGER) {
            return;
        }
        if self.params.get_bool(ParamId::SIREN_LATCH) {
            if active {
                let next = !self.params.get_bool(ParamId::SIREN_TRIGGER);
                self.params.set_bool(ParamId::SIREN_TRIGGER, next);
            }
        } else {
            self.params.set_bool(ParamId::SIREN_TRIGGER, active);
        }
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
            "Siren latch enabled. FIRE toggles the gate.".into()
        } else {
            "Siren latch disabled. Hold FIRE to play.".into()
        };
    }

    pub fn cycle_siren_waveform(&mut self) {
        if self.arm_learn(ParamId::SIREN_WAVEFORM) {
            return;
        }
        let variants = ParamId::SIREN_WAVEFORM.spec().variants;
        let waveform = (self.params.get_choice(ParamId::SIREN_WAVEFORM) + 1) % variants.len();
        self.params.set(ParamId::SIREN_WAVEFORM, waveform as f32);
        self.status = format!("Siren waveform: {}", variants[waveform]);
    }

    pub fn cycle_siren_lfo_shape(&mut self) {
        if self.arm_learn(ParamId::SIREN_LFO_SHAPE) {
            return;
        }
        let variants = ParamId::SIREN_LFO_SHAPE.spec().variants;
        let shape = (self.params.get_choice(ParamId::SIREN_LFO_SHAPE) + 1) % variants.len();
        self.params.set(ParamId::SIREN_LFO_SHAPE, shape as f32);
        self.status = format!("Siren LFO: {}", variants[shape]);
    }

    pub fn toggle_sampler_through_kills(&mut self) {
        self.toggle_param(ParamId::SAMPLER_THROUGH_KILLS);
        self.status = if self.params.get_bool(ParamId::SAMPLER_THROUGH_KILLS) {
            "Sampler routed through the isolator: bands EQ and kill it.".into()
        } else {
            "Sampler direct: it bypasses the isolator kills.".into()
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
            || self.deck_loading[0]
            || self.deck_loading[1]
            || self.engine.deck_loading(0)
            || self.engine.deck_loading(1)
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
        let source_label = deck_label(source_deck);
        let target_label = deck_label(target);
        if self.settings.layout != LayoutMode::DualDeck {
            self.status = "Instant Double is available in 2-Deck mode.".into();
            return false;
        }
        if self.deck_source_live(0) || self.deck_source_live(1) {
            self.status = "Instant Double is available in FILE mode only.".into();
            return false;
        }
        if self.autodj.is_busy() {
            self.status = "Instant Double unavailable during an AutoDJ transition.".into();
            return false;
        }
        if self.deck_loading[0]
            || self.deck_loading[1]
            || self.engine.deck_loading(0)
            || self.engine.deck_loading(1)
        {
            self.status = "Wait for the deck to finish loading before Instant Double.".into();
            return false;
        }
        if self.deck_durations[source_deck] <= 0.0 {
            self.status = format!("Load a track on {source_label} before Instant Double.");
            return false;
        }
        if self.engine.is_playing_deck(target) || self.deck_playing[target] {
            self.status = format!("Pause {target_label} before Instant Double.");
            return false;
        }
        let summary = match self.engine.instant_double(source_deck) {
            Ok(summary) => summary,
            Err(error) => {
                self.status = format!("Instant Double failed: {error}");
                return false;
            }
        };
        self.instant_double_flash[source_deck] = 0.45;
        // A standby preload aimed at the target would otherwise overwrite the mirrored track.
        self.autodj.clear_preload_for_deck(target);
        self.autodj.invalidate_caches();
        let _ = self.engine.take_deck_load_error(target);
        self.pending_crate_load[target] = None;
        self.pending_virtual_load[target] = None;
        self.pending_analysis_path[target] = None;
        self.deck_loading[target] = false;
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
        self.status = format!("Instant Double: Deck {source_label} → Deck {target_label}");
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
            self.status = "Beat Jump requires a BPM or beatgrid.".into();
        }
        jumped
    }

    pub fn beat_loop(&mut self, deck: usize, resize: i8) {
        self.disengage_manual_override();
        let id = ParamId::DECK_LOOP_ABS[deck];
        let active = self.params.get_bool(id);
        if self.arm_learn(id) {
            return;
        }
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
            self.status = "Analyze the track before beat looping".into();
            return;
        };
        if end <= start
            || end > self.deck_durations[deck]
            || end > f64::from(ParamId::DECK_LOOP_ENDS[deck].spec().max)
        {
            self.status = "Loop exceeds the remaining track".into();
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
        self.status = format!("{} cue set at {}", deck_label(deck), format_time(position));
    }

    pub fn jump_to_cue(&mut self, deck: usize) {
        self.disengage_manual_override();
        let cue = f64::from(self.param(ParamId::DECK_CUE_POINTS[deck]));
        self.engine.seek_deck_seconds(deck, cue);
        self.deck_positions[deck] = cue;
        let d = deck.min(1);
        self.live_playhead_seconds[d].store(cue.to_bits(), Ordering::Relaxed);
        self.last_zoom_position[d] = cue;
        self.live_zoom_wave_rev[d].bump();
        self.status = format!("{} jumped to cue {}", deck_label(deck), format_time(cue));
    }

    pub fn set_loop_a(&mut self, deck: usize) {
        let position = self.deck_positions[deck];
        self.set_param(ParamId::DECK_LOOP_STARTS[deck], position as f32);
        self.status = format!("{} loop A at {}", deck_label(deck), format_time(position));
    }

    pub fn set_loop_b(&mut self, deck: usize) {
        let position = self.deck_positions[deck];
        self.set_param(ParamId::DECK_LOOP_ENDS[deck], position as f32);
        self.status = format!("{} loop B at {}", deck_label(deck), format_time(position));
    }

    pub fn toggle_loop_ab(&mut self, deck: usize) {
        self.disengage_manual_override();
        self.toggle_param(ParamId::DECK_LOOP_ABS[deck]);
        self.status = if self.params.get_bool(ParamId::DECK_LOOP_ABS[deck]) {
            format!("{} A/B loop enabled", deck_label(deck))
        } else {
            format!("{} A/B loop disabled", deck_label(deck))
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
            if std::mem::take(&mut self.pitch_bend[deck]) {
                self.params.set(ParamId::DECK_NUDGES[deck], 0.);
            }
        } else if self.shift_held {
            self.pitch_bend[deck] = true;
            self.set_nudge(deck, direction, true);
        } else if !self.arm_learn(ParamId::DECK_PITCHES[deck]) {
            self.step_pitch(deck, direction);
            self.pitch_repeat[deck] =
                Some((direction, Instant::now() + Duration::from_millis(400)));
        }
    }

    pub fn set_nudge(&mut self, deck: usize, direction: i8, active: bool) {
        let id = ParamId::DECK_NUDGES[deck];
        if self.arm_learn(id) {
            return;
        }
        self.disengage_manual_override();
        let value = if active {
            f32::from(direction.signum()) * NUDGE_PERCENT
        } else {
            0.0
        };
        self.params.set(id, value);
    }

    pub fn toggle_headphone_cue(&mut self, deck: usize) {
        self.toggle_param(ParamId::DECK_MONITOR_CUES[deck]);
    }

    pub fn toggle_cue_split(&mut self) {
        self.toggle_param(ParamId::CUE_SPLIT_MONO);
        self.status = if self.params.get_bool(ParamId::CUE_SPLIT_MONO) {
            "Headphone split mono: master left, cue mix right.".into()
        } else {
            "Headphone split off: normal stereo master.".into()
        };
    }

    fn manual_control(id: ParamId) -> bool {
        id == ParamId::CROSSFADER
            || id == ParamId::CROSSFADER_CURVE
            || ParamId::DECK_GAINS.contains(&id)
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
            self.status = "AutoDJ: OFF.".into();
        } else {
            self.auto_crossfade.cancel();
            let mut dj = std::mem::take(&mut self.autodj);
            self.autodj_clock = self.engine.rendered_seconds();
            dj.on_auto_enabled(self);
            self.autodj = dj;
            self.apply_completed_autodj_target();
            if let Some(reason) = self.autodj.block_reason(self) {
                self.status = reason.to_owned();
            } else {
                self.status = "AutoDJ: ON.".into();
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
            self.status = "AUTO: MANUAL TAKEOVER".into();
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
            "AUTO: MANUAL TAKEOVER".into()
        } else {
            "Crossfader centred.".into()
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
                self.status = reason.to_owned();
            }
            self.autodj = dj;
            return;
        }
        self.disengage_manual_override();
        self.auto_crossfade.start(side);
        self.sound_preset_active = None;
        self.status = format!(
            "Auto-crossfade to Deck {}.",
            if side < 0.0 { "A" } else { "B" }
        );
    }

    /// Drives the A/B crossfader buttons: lit while ramping to that side or parked there.
    pub fn crossfader_button_active(&self, side: f32) -> bool {
        if let autodj::AutoDjPhase::Transitioning { target_deck, .. } = self.autodj.phase {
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
            0 => "Crossfader curve: Blend (equal power).".into(),
            1 => "Crossfader curve: Cut (sharp drop).".into(),
            _ => "Crossfader curve: Linear.".into(),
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
                    "MIX: transition already in progress.".into()
                } else if self.deck_source_live(0) || self.deck_source_live(1) {
                    "MIX unavailable while a deck is in LIVE mode.".into()
                } else {
                    "MIX unavailable: load or queue a next track first.".into()
                };
            }
        } else {
            self.toggle_mix_armed();
        }
    }

    pub fn set_automix_type(&mut self, kind: autodj::AutomixType) {
        self.autodj.config.automix_type = kind;
        self.autodj.invalidate_caches();
        self.status = format!("AutoDJ type: {}.", kind.label());
    }

    pub fn set_trim_silence(&mut self, enabled: bool) {
        self.autodj.config.trim_silence = enabled;
        self.autodj.invalidate_caches();
        self.status = if enabled {
            "Trim silence (-48 dB): ON.".into()
        } else {
            "Trim silence (-48 dB): OFF.".into()
        };
    }

    pub fn set_transition_style(&mut self, style: autodj::TransitionStyle) {
        self.autodj.config.style = style;
        self.autodj.invalidate_caches();
        self.status = format!("Mix style: {}.", style.label());
    }

    pub fn set_transition_length(&mut self, length: autodj::TransitionLength) {
        self.autodj.config.length = length;
        self.autodj.invalidate_caches();
        self.status = format!("Mix length: {}.", length.label());
    }

    pub fn set_bpm_match(&mut self, mode: autodj::BpmMatchWindow) {
        self.autodj.config.bpm_window = mode;
        self.autodj.invalidate_caches();
        self.status = format!("BPM match: {}.", mode.label());
    }

    pub fn toggle_mix_armed(&mut self) {
        self.autodj.config.mix_armed = !self.autodj.config.mix_armed;
        self.status = if self.autodj.config.mix_armed {
            format!("Mix armed ({}).", self.autodj.config.style.label())
        } else {
            "Mix disarmed.".into()
        };
    }

    pub fn cycle_mix_style(&mut self) {
        self.autodj.config.style = self.autodj.config.style.next();
        self.status = format!("Mix style: {}.", self.autodj.config.style.label());
    }

    pub fn toggle_header_popover(&mut self, target: HeaderPopover) {
        if self.header_popover == target {
            self.header_popover = HeaderPopover::None;
        } else {
            self.header_popover = target;
            if target != HeaderPopover::None {
                self.close_hamburger();
                self.close_dropdown();
            }
        }
    }

    pub fn close_header_popover(&mut self) {
        self.header_popover = HeaderPopover::None;
    }

    pub fn is_header_popover_open(&self, target: HeaderPopover) -> bool {
        self.header_popover == target
    }

    pub fn dropdown_open(&self) -> Option<DropdownId> {
        self.dropdowns.open()
    }

    pub fn dropdown_is_open(&self, id: DropdownId) -> bool {
        self.dropdowns.is_open(id)
    }

    pub fn toggle_dropdown(&mut self, id: DropdownId) {
        if self.dropdowns.is_open(id) {
            self.dropdowns.dismiss();
            return;
        }
        match id {
            DropdownId::Output => self.output_devices = self.engine.output_devices(),
            DropdownId::PhonesOutput => {
                self.phones_output_devices = self.engine.phones_output_devices();
                self.main_ch34_available = self.engine.main_supports_ch34();
            }
            DropdownId::DeckInput(_) => self.input_devices = self.engine.live_input_devices(),
            _ => {}
        }
        self.dropdowns.show(id);
    }

    pub fn close_dropdown(&mut self) {
        self.dropdowns.dismiss();
    }

    pub fn set_dropdown_anchor(&mut self, id: DropdownId, rect: [f32; 4]) {
        self.dropdowns.set_anchor(id, rect);
    }

    pub fn dropdown_anchor(&self, id: DropdownId) -> [f32; 4] {
        self.dropdowns.anchor(id)
    }

    pub fn toggle_hamburger(&mut self) {
        if self.hamburger_open {
            self.hamburger_open = false;
            return;
        }
        self.dropdowns.dismiss();
        self.output_devices = self.engine.output_devices();
        self.phones_output_devices = self.engine.phones_output_devices();
        self.main_ch34_available = self.engine.main_supports_ch34();
        self.input_devices = self.engine.live_input_devices();
        self.hamburger_open = true;
    }

    pub fn close_hamburger(&mut self) {
        self.hamburger_open = false;
        self.reset_library_confirm = false;
    }

    pub fn set_hamburger_anchor(&mut self, rect: [f32; 4]) {
        self.hamburger_anchor = rect;
    }

    pub fn hamburger_anchor(&self) -> [f32; 4] {
        self.hamburger_anchor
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
            Some(SoundPresetChoice::Factory(index)) => SOUND_PRESET_LABELS
                .get(index)
                .copied()
                .unwrap_or("PRESET")
                .to_owned(),
            Some(SoundPresetChoice::User) => self
                .user_preset_name
                .clone()
                .unwrap_or_else(|| "USER".to_owned()),
            None => "PRESET".to_owned(),
        }
    }

    pub fn select_dropdown(&mut self, action: DropdownAction, tx: &mut rune::Tx) {
        self.close_dropdown();
        match action {
            DropdownAction::SelectSampleKit(index) => {
                if self.pending_kit.is_some()
                    || self.pending_sample_load.iter().any(Option::is_some)
                {
                    self.status = "Wait for sample loading to finish.".into();
                    return;
                }
                match sample_kit::load(index) {
                    Ok(kit) => {
                        self.pending_kit = Some(kit);
                        self.status = format!("Loading {}…", sample_kit::KITS[index].0);
                    }
                    Err(error) => self.status = error,
                }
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
            DropdownAction::SelectSkin(index) => {
                if let Some(theme) = Theme::ALL.get(index) {
                    self.set_theme(*theme);
                }
            }
            DropdownAction::Preset(command) => match command {
                PresetCommand::New => ui::actions::new_preset(tx),
                PresetCommand::Save => self.save_preset_to_config(),
                PresetCommand::Load => self.load_preset_from_config(),
                PresetCommand::Import => ui::actions::import_preset(tx),
                PresetCommand::Export => ui::actions::save_preset_as(self, tx),
                PresetCommand::Reset => self.reset_preset_to_default(),
            },
            DropdownAction::SelectSoundPreset(choice) => match choice {
                SoundPresetChoice::Factory(index) => self.apply_factory_preset(index),
                SoundPresetChoice::User => self.load_preset_from_config(),
            },
            DropdownAction::SelectModulePreset { module, index } => {
                self.apply_module_preset(module, index);
            }
        }
    }

    pub fn output_device_label(&self) -> String {
        self.settings
            .output_device
            .clone()
            .unwrap_or_else(|| "SYSTEM DEFAULT".to_owned())
    }

    pub fn phones_output_label(&self) -> String {
        self.settings.phones_output.label()
    }

    pub fn refresh_output_devices(&mut self) {
        self.output_devices = self.engine.output_devices();
        self.phones_output_devices = self.engine.phones_output_devices();
        self.main_ch34_available = self.engine.main_supports_ch34();
        self.output_status = self.engine.output_status();
        self.status = if self.output_devices.is_empty() {
            "No audio output devices; using silent output.".to_owned()
        } else {
            format!(
                "Found {} OUT and {} PHONES endpoint(s).",
                self.output_devices.len(),
                self.phones_output_devices.len()
            )
        };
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
        let selection = self.engine.switch_output_device(device);
        self.settings.output_device = selection.device;
        self.settings.phones_output = selection.phones_output.clone();
        self.output_devices = self.engine.output_devices();
        self.phones_output_devices = self.engine.phones_output_devices();
        self.main_ch34_available = self.engine.main_supports_ch34();
        self.output_status = selection.note.clone();
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => selection.note,
            Err(error) => format!("{}; could not save settings: {error}", selection.note),
        };
    }

    pub fn set_phones_output(&mut self, phones: PhonesOutput) {
        let requested = phones.clone();
        let selection = self.engine.switch_phones_output(phones);
        let fell_back = selection.phones_output != requested;
        self.settings.phones_output = selection.phones_output.clone();
        self.output_status = selection.note.clone();
        self.phones_output_devices = self.engine.phones_output_devices();
        self.main_ch34_available = self.engine.main_supports_ch34();
        let changed = if fell_back {
            selection.phones_note.clone()
        } else {
            format!("PHONES OUT: {}.", selection.phones_output.label())
        };
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => changed,
            Err(error) => format!("{changed}; could not save settings: {error}"),
        };
    }

    pub fn deck_input_device_name(&self, deck: usize) -> String {
        let saved = if deck == 0 {
            self.settings.deck_a_input_device.clone()
        } else {
            self.settings.deck_b_input_device.clone()
        };
        saved.unwrap_or_else(|| "SYSTEM DEFAULT".to_owned())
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
                if deck == 0 {
                    self.settings.deck_a_input_device = name;
                } else {
                    self.settings.deck_b_input_device = name;
                }
                self.status = match preset::save_settings(&self.settings) {
                    Ok(()) => format!(
                        "{} input: {}",
                        deck_label(deck),
                        self.deck_input_device_name(deck)
                    ),
                    Err(error) => format!("Input changed; could not save settings: {error}"),
                };
                self.deck_input_status[deck] = self.engine.deck_input_status(deck);
            }
            Err(error) => {
                self.deck_input_status[deck] = error.clone();
                self.status = error;
            }
        }
    }

    pub fn deck_source_live(&self, deck: usize) -> bool {
        self.params.get_bool(ParamId::DECK_SOURCES[deck.min(1)])
    }

    /// The decoded peak envelope for the deck waveform, shared with zero audio-thread work.
    pub fn deck_overview(&self, deck: usize) -> Option<std::sync::Arc<[f32]>> {
        self.engine.track_deck_overview(deck)
    }

    /// Returns true when the deck is in LIVE mode and its LIVE ON/OFF power switch is ON.
    pub fn deck_live_is_on(&self, deck: usize) -> bool {
        let deck = deck.min(1);
        self.deck_source_live(deck) && self.deck_live_enabled[deck]
    }

    /// Toggles a LIVE deck between active (`ON`) and standby (`OFF`). Distinct from `MUTE`,
    /// which only silences an active `ON` stream.
    pub fn toggle_live_enabled(&mut self, deck: usize) {
        let deck = deck.min(1);
        if !self.deck_source_live(deck) {
            return;
        }
        let next = !self.deck_live_enabled[deck];
        self.deck_live_enabled[deck] = next;
        if next {
            self.engine
                .set_deck_live_muted(deck, self.deck_input_muted[deck]);
            self.status = format!("{} live input ON.", deck_label(deck));
        } else {
            self.engine.set_deck_live_muted(deck, true);
            self.live_input_waveform[deck].fill(0.0);
            if let Ok(mut shared) = self.live_input_waveform_shared[deck].lock() {
                shared.fill(0.0);
            }
            self.live_input_wave_rev[deck].bump();
            self.status = format!("{} live input OFF (standby).", deck_label(deck));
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
            self.pending_modal = Some(PendingModal::SourceSwitch(PendingSourceSwitch {
                deck,
                target_live: live,
            }));
        } else {
            self.set_deck_source(deck, live);
        }
    }

    pub fn confirm_pending_source_switch(&mut self) {
        if let Some(PendingModal::SourceSwitch(pending)) = self.pending_modal.take() {
            self.set_deck_source(pending.deck, pending.target_live);
        }
    }

    pub fn cancel_pending_source_switch(&mut self) {
        if matches!(self.pending_modal, Some(PendingModal::SourceSwitch(_))) {
            self.pending_modal = None;
        }
    }

    pub fn set_deck_source(&mut self, deck: usize, live: bool) {
        if deck < 2 {
            self.pitch_press(deck, 0, false);
        }
        self.disengage_manual_override();
        self.close_dropdown();
        self.library_view_cache.version = self.library_view_cache.version.wrapping_add(1);
        let result = self.engine.set_deck_source(deck, live);
        // Switching source always starts from an unmuted, powered-on runtime state: LIVE begins
        // audible, and leaving LIVE clears any silence that belonged to the closed capture stream.
        if deck < 2 {
            self.deck_live_enabled[deck] = true;
            self.deck_input_muted[deck] = false;
            self.engine.set_deck_live_muted(deck, false);
        }
        match result {
            Ok(()) => {
                self.deck_input_status[deck] = self.engine.deck_input_status(deck);
                self.status = format!(
                    "{} source: {}",
                    deck_label(deck),
                    if live { "LIVE" } else { "FILE" }
                );
            }
            Err(error) => {
                self.deck_input_status[deck] = error.clone();
                self.status = error;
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
        if self.deck_source_live(deck) && !self.deck_live_enabled[deck] {
            self.status = format!("{} live input is OFF.", deck_label(deck));
            return;
        }
        let is_live = self.deck_live_is_on(deck);
        let mut muted = self.deck_input_muted[deck];
        match toggle_live_mute_state(is_live, &mut muted) {
            Ok(now_muted) => {
                self.deck_input_muted[deck] = now_muted;
                self.engine.set_deck_live_muted(deck, now_muted);
                self.status = if now_muted {
                    format!(
                        "{} live input SILENCED (stream stays warm).",
                        deck_label(deck)
                    )
                } else {
                    format!("{} live input unmuted.", deck_label(deck))
                };
            }
            Err(message) => {
                self.status = message.to_owned();
            }
        }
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
        self.status = format!("{} input health reset.", deck_label(deck));
    }

    /// Active LIVE device label for the deck header: "IN: <device>" or "IN: NO INPUT".
    pub fn live_input_identity(&self, deck: usize) -> String {
        let deck = deck.min(1);
        live_input_identity_from_status(&self.deck_input_status[deck])
            .map_or_else(|| "IN: NO INPUT".to_owned(), |name| format!("IN: {name}"))
    }

    /// Refreshes the live format readout from runtime settings and the open stream format.
    fn refresh_live_input_info(&mut self, deck: usize) {
        let deck = deck.min(1);
        if live_preview_enabled() && deck == 0 {
            let text = live_input_info_text(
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

    /// Recomputes which quick preset slot (if any) matches the current live settings.
    pub fn refresh_live_preset_match(&mut self, deck: usize) {
        let deck = deck.min(1);
        self.live_preset_active[deck] = live_preset_match(
            &self.live_presets[deck],
            self.live_buf_ms[deck],
            self.live_hpf_hz[deck],
            self.live_width_pct[deck],
        );
    }

    /// Arms or disarms quick-preset overwrite mode for one deck. FILE decks cannot arm.
    pub fn toggle_live_preset_save(&mut self, deck: usize) {
        let deck = deck.min(1);
        let live = self.deck_source_live(deck);
        let armed = toggle_live_save_armed(&mut self.live_preset_save_armed[deck], live);
        self.status = if !live {
            format!(
                "{} is in FILE mode; live presets apply in LIVE.",
                deck_label(deck)
            )
        } else if armed {
            format!(
                "{} live preset SAVE armed: click a pad to overwrite it.",
                deck_label(deck)
            )
        } else {
            format!("{} live preset SAVE cancelled.", deck_label(deck))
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
            self.live_preset_active[deck] = Some(slot);
        }
        let verb = if recalled { "recalled" } else { "saved" };
        self.status = format!(
            "{} live preset {} {verb}: {} ({}).",
            deck_label(deck),
            slot + 1,
            preset.label,
            live_preset_values_text(preset.buf_ms, preset.hpf_hz, preset.width_pct)
        );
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
            self.live_preset_active[deck],
        )
    }

    /// Resets this deck's live knobs to flat defaults (GAIN +0.0 dB, HPF OFF, WIDTH 100%,
    /// BUF 25 ms) and clears the active preset selection. Stored preset slots are untouched.
    /// The active selection is not auto-matched again after RESET; all badges stay inactive
    /// until the user clicks a preset pad.
    pub fn reset_live_knobs(&mut self, deck: usize) {
        let deck = deck.min(1);
        let Some((gain, buf_ms, hpf_hz, width_pct, active)) = reset_live_controls_state(
            self.param(ParamId::DECK_GAINS[deck]),
            self.live_buf_ms[deck],
            self.live_hpf_hz[deck],
            self.live_width_pct[deck],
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
        self.live_preset_active[deck] = active;
        self.refresh_live_input_info(deck);
        self.status = format!("{} live controls reset to flat defaults.", deck_label(deck));
    }

    /// Reconciles runtime live mutes with the source parameters after a preset or snapshot
    /// restore. Decks that are no longer LIVE are always unmuted so no stale mute survives.
    fn sync_live_input_mutes(&mut self) {
        for deck in 0..2 {
            if !self.deck_source_live(deck) {
                self.deck_input_muted[deck] = false;
                self.live_preset_save_armed[deck] = false;
            }
            self.engine
                .set_deck_live_muted(deck, self.deck_input_muted[deck]);
        }
    }

    pub fn trigger_backspin(&mut self, deck: usize) {
        self.disengage_manual_override();
        let action = if deck == 0 {
            MidiAction::DeckARewind
        } else {
            MidiAction::DeckBRewind
        };
        if self.learn.active() {
            self.learn.arm_action(action);
            self.status = format!(
                "MIDI learn: {} armed. Send a Note On or CC.",
                action_label(action)
            );
            return;
        }
        if self.deck_source_live(deck) {
            self.status = format!(
                "{} is in LIVE mode; backspin is a FILE action.",
                deck_label(deck)
            );
            return;
        }
        if self.engine.trigger_backspin(deck) {
            self.deck_backspinning[deck] = true;
            self.status = format!("{} backspin / pull-up.", deck_label(deck));
        } else if self.deck_durations[deck] <= 0.0 {
            self.status = format!("Load a track on {} first.", deck_label(deck));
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

    pub fn load_sample_async(&mut self, slot: usize, path: std::path::PathBuf) {
        if self.pending_kit.is_some() {
            self.status = "Wait for the sample preset to finish loading.".into();
            return;
        }
        let path_copy = path.clone();
        match self.engine.load_sample_async(slot, path) {
            Ok(request) => {
                self.sample_paths[slot] = Some(path_copy);
                self.sample_loading[slot] = true;
                self.pending_sample_load[slot] = Some(request);
                self.status = format!("Loading sample {:02}…", slot + 1);
            }
            Err(error) => self.status = format!("Could not load sample: {error}"),
        }
    }

    pub fn clear_sample(&mut self, slot: usize) {
        if self.pending_kit.is_some() {
            self.status = "Wait for the sample preset to finish loading.".into();
            return;
        }
        match self.engine.clear_sample(slot) {
            Ok(()) => {
                self.sample_kit = None;
                self.sample_names[slot].clear();
                self.sample_paths[slot] = None;
                self.pending_sample_load[slot] = None;
                self.sample_loading[slot] = false;
                self.status = format!("Sample {:02} cleared.", slot + 1);
            }
            Err(error) => self.status = format!("Could not clear sample: {error}"),
        }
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
            "Pad edit armed — touch any pad to select silently.".into()
        } else {
            "Pad edit off — pads ready to play.".into()
        };
    }

    pub fn stop_all_samples(&mut self) {
        self.engine.stop_all_samples();
        self.status = "Stopped all sample pads.".into();
    }

    pub fn toggle_pad_cue(&mut self, slot: usize) {
        let slot = slot.min(PAD_COUNT - 1);
        if self.sample_names[slot].is_empty() {
            self.status = format!("Pad {:02} is empty. Load a sound to cue.", slot + 1);
            return;
        }
        let started = self.engine.toggle_cue_sample(slot);
        self.status = if started {
            format!(
                "Headphone CUE pad {:02}: {} (headphones only)",
                slot + 1,
                self.sample_names[slot]
            )
        } else {
            format!("Stopped headphone CUE pad {:02}.", slot + 1)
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
            self.status = format!("Editing pad {:02}.", slot + 1);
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
        if self.pending_kit.is_some() {
            self.status = "Wait for the current sample preset to finish loading.".into();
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
        if let Err(error) = self
            .engine
            .install_sample_bank(audio::sampler::SampleBank::empty())
        {
            self.status = format!("Could not clear pads: {error}");
            return;
        }
        self.sample_kit = None;
        self.custom_sample_kit_name = Some(name.clone());
        self.sample_names = std::array::from_fn(|_| String::new());
        self.sample_paths = std::array::from_fn(|_| None);
        self.sample_generation = self.engine.sample_generation();
        self.selected_pad = 0;
        self.last_hit_pad = None;
        self.reset_pad_params_to_defaults();
        let kit_file = self.snapshot_sample_kit(name.clone());
        self.status = match sample_kit::save_file(path, &kit_file) {
            Ok(()) => format!(
                "Created blank sample preset \"{name}\" at {}",
                path.display()
            ),
            Err(error) => format!("Blank kit active; could not save: {error}"),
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
                self.status = format!("Sample preset \"{name}\" saved to {}", path.display());
            }
            Err(error) => self.status = format!("Could not save sample preset: {error}"),
        }
    }

    pub fn load_sample_kit_from(&mut self, path: PathBuf) {
        if self.pending_kit.is_some() || self.sample_loading.iter().any(|&busy| busy) {
            self.status = "Wait for current sample loads to finish.".into();
            return;
        }
        match sample_kit::load_file(path) {
            Ok(kit) => {
                self.pending_kit = Some(kit);
                self.status = "Loading sample preset…".into();
            }
            Err(error) => self.status = format!("Could not load sample preset: {error}"),
        }
    }

    pub fn reset_sample_kit(&mut self) {
        if self.pending_kit.is_some() {
            self.status = "Wait for the current sample preset to finish loading.".into();
            return;
        }
        self.engine.stop_all_samples();
        self.reset_pad_params_to_defaults();
        if let Some(index) = self.sample_kit {
            match sample_kit::load(index) {
                Ok(kit) => {
                    self.pending_kit = Some(kit);
                    self.status = format!("Resetting {}…", sample_kit::KITS[index].0);
                }
                Err(error) => self.status = error,
            }
        } else {
            let _ = self
                .engine
                .install_sample_bank(audio::sampler::SampleBank::empty());
            self.custom_sample_kit_name = None;
            self.sample_names = std::array::from_fn(|_| String::new());
            self.sample_paths = std::array::from_fn(|_| None);
            self.sample_generation = self.engine.sample_generation();
            self.selected_pad = 0;
            self.last_hit_pad = None;
            self.status = "Sample preset reset to empty defaults.".into();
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
            format!("Sample {:02} is empty. Load a sound first.", slot + 1)
        } else if self.pad_play_mode(slot) == PadPlayMode::Loop {
            if was_looping {
                format!("Stopped loop {:02}: {name}", slot + 1)
            } else {
                format!("Looping sample {:02}: {name}", slot + 1)
            }
        } else {
            format!("Fired sample {:02}: {name}", slot + 1)
        };
    }

    /// The active module preset's display name, with a tweak marker when its parameters drifted.
    pub fn module_preset_label(&self, module: ModuleKind) -> String {
        let Some(index) = self.module_presets[module.index()] else {
            return "PRESET".to_owned();
        };
        let Some(preset) = module.presets().get(index) else {
            return "PRESET".to_owned();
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
        self.status = format!("{} preset: {name}", module.label());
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
        self.selected_pad = snapshot.selected_pad.min(PAD_COUNT - 1);
        self.sampler_drawer = snapshot.sampler_drawer;
        self.library_visible = snapshot.library_visible;
        self.crate_deck = snapshot.crate_deck.min(1);
        match restore_dev_preset(&self.params, &snapshot.preset) {
            Ok(()) => {
                self.module_presets = [None; 4];
                // The persisted layout owns the unseen-crossfader override.
                self.sync_single_deck_audio();
                self.engine.sync_deck_sources();
                self.sync_live_input_mutes();
                for deck in 0..2 {
                    self.deck_input_status[deck] = self.engine.deck_input_status(deck);
                }
                self.status = format!("Preset loaded: {}", snapshot.preset.name);
            }
            Err(error) => self.status = format!("Could not apply preset: {error}"),
        }
        if let Some(kit_index) = snapshot.sample_kit
            && let Ok(kit) = sample_kit::load(kit_index)
        {
            self.pending_kit = Some(kit);
        }
    }

    fn apply_preset(&mut self, preset: &SoundPreset) {
        match preset.apply(&self.params) {
            Ok(()) => {
                self.module_presets = [None; 4];
                // The persisted layout owns the unseen-crossfader override.
                self.sync_single_deck_audio();
                self.engine.sync_deck_sources();
                self.sync_live_input_mutes();
                for deck in 0..2 {
                    self.deck_input_status[deck] = self.engine.deck_input_status(deck);
                }
                self.status = format!("Preset loaded: {}", preset.name);
            }
            Err(error) => self.status = format!("Could not apply preset: {error}"),
        }
    }

    pub fn apply_factory_preset(&mut self, index: usize) {
        if let Some(preset) = factory_presets().into_iter().nth(index) {
            // Sound preset recall is FX-scoped, so monitoring and deck controls stay untouched.
            self.apply_preset(&preset);
            self.sound_preset_active = Some(SoundPresetChoice::Factory(index));
        }
    }

    pub fn save_preset_to_config(&mut self) {
        let preset = SoundPreset::from_store(&self.params, "User");
        match preset::save_default_preset(&preset) {
            Ok(()) => {
                self.user_preset_name = Some(preset.name.clone());
                self.sound_preset_active = Some(SoundPresetChoice::User);
                self.status = format!("Preset saved to {}", preset::preset_path().display());
            }
            Err(error) => self.status = format!("Could not save preset: {error}"),
        }
    }

    pub fn load_preset_from_config(&mut self) {
        match preset::load_default_preset() {
            Ok(Some(preset)) => {
                self.apply_preset(&preset);
                self.user_preset_name = Some(preset.name);
                self.sound_preset_active = Some(SoundPresetChoice::User);
            }
            Ok(None) => self.status = "No saved preset yet.".into(),
            Err(error) => self.status = format!("Could not load preset: {error}"),
        }
    }

    pub fn suggested_preset_filename(&self) -> String {
        let base = match self.sound_preset_active {
            Some(SoundPresetChoice::User) => {
                self.user_preset_name.as_deref().unwrap_or("slktr-preset")
            }
            Some(SoundPresetChoice::Factory(index)) => SOUND_PRESET_LABELS
                .get(index)
                .copied()
                .unwrap_or("slktr-preset"),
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
                let _ = preset::save_default_preset(&preset);
                self.user_preset_name = Some(name.clone());
                self.sound_preset_active = Some(SoundPresetChoice::User);
                self.status = format!("Created new preset \"{name}\" at {}", path.display());
            }
            Err(error) => self.status = format!("Could not create preset: {error}"),
        }
    }

    pub fn reset_preset_to_default(&mut self) {
        self.apply_factory_preset(0);
        self.status = "Preset reset to Default.".into();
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
                let _ = preset::save_default_preset(&preset);
                self.user_preset_name = Some(name.clone());
                self.sound_preset_active = Some(SoundPresetChoice::User);
                self.status = format!("Preset \"{name}\" saved to {}", path.display());
            }
            Err(error) => self.status = format!("Could not save preset: {error}"),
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
                self.user_preset_name = Some(preset.name.clone());
                self.apply_preset(&preset);
                self.sound_preset_active = Some(SoundPresetChoice::User);
            }
            Err(error) => self.status = format!("Could not load preset: {error}"),
        }
    }

    pub fn reset_mapping_to_builtin(&mut self) {
        self.learn.clear_armed();
        self.mapping = MappingTable::builtin();
        match preset::save_default_mapping(&self.mapping) {
            Ok(()) => self.status = "Built-in Akai mapping restored.".into(),
            Err(error) => {
                self.status = format!("Built-in mapping restored; could not save: {error}")
            }
        }
    }

    pub fn save_mapping_to_config(&mut self) {
        self.learn.clear_armed();
        match preset::save_default_mapping(&self.mapping) {
            Ok(()) => {
                self.status = format!("Mapping saved to {}", preset::mapping_path().display())
            }
            Err(error) => self.status = format!("Could not save mapping: {error}"),
        }
    }

    pub fn load_mapping_from_config(&mut self) {
        self.learn.clear_armed();
        match preset::load_default_mapping() {
            Ok(Some(mapping)) => {
                self.mapping = mapping;
                self.status = "Mapping profile loaded.".into();
            }
            Ok(None) => self.status = "No saved mapping profile yet.".into(),
            Err(error) => self.status = format!("Could not load mapping: {error}"),
        }
    }

    pub fn export_mapping_to(&mut self, path: &std::path::Path) {
        self.learn.clear_armed();
        match preset::export_mapping(path, &self.mapping) {
            Ok(()) => self.status = format!("Mapping exported to {}", path.display()),
            Err(error) => self.status = format!("Could not export mapping: {error}"),
        }
    }

    pub fn import_mapping_from(&mut self, path: &std::path::Path) {
        self.learn.clear_armed();
        match preset::import_mapping(path) {
            Ok(mapping) => {
                self.mapping = mapping;
                let _ = preset::save_default_mapping(&self.mapping);
                self.status = "Mapping profile imported.".into();
            }
            Err(error) => self.status = format!("Could not import mapping: {error}"),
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

    /// In 1 DECK mode the only visible deck (and therefore crate) is `visible_single_deck`.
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
            (true, Some(key)) => format!(
                "Key match filter on: {} relative, compatible keys.",
                key.notation(self.settings.key_notation)
            ),
            (true, None) => "Key match filter on; load a reference track with a key.".into(),
            (false, _) => "Key match filter off.".into(),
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
            (true, Some(bpm)) => format!(
                "BPM ±{DEFAULT_BPM_WINDOW_PCT:.0}% window on around {bpm:.1} BPM (half/double aware)."
            ),
            (true, None) => "BPM window on; load a reference track with a BPM.".into(),
            (false, _) => "BPM window off.".into(),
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
        self.status = format!("Crate sort: {}.", crate_sort_description(sort));
    }

    pub fn crate_scanning_deck(&self, deck: usize) -> bool {
        self.crate_scanning[deck.min(1)]
    }

    /// The flat entry index currently decoding for this deck, so the crate row can show a
    /// LOADING state without waiting for the completion poll.
    pub fn crate_loading_index(&self, deck: usize) -> Option<usize> {
        self.pending_crate_load[deck.min(1)]
            .as_ref()
            .map(|(index, _)| *index)
    }

    // ── Shared analysis cache and virtual metadata ───────────────────────────────────────

    /// Pure in-memory analysis lookup. Never stats the file; fingerprint validation happens at
    /// scan, import and track-load boundaries.
    pub fn analysis_for_path(&self, path: &Path) -> Option<&TrackAnalysis> {
        self.analysis_cache.get(path)
    }

    /// Every path referenced by either crate or loaded on a deck.
    pub fn referenced_analysis_paths(&self) -> Vec<PathBuf> {
        referenced_paths_for_cache(&self.crate_a, &self.crate_b, &self.deck_track_paths)
    }

    /// Pure cache-pruning path. Removes entries not referenced by either crate's local entries,
    /// either crate's virtual crates, or a deck's currently loaded file track. Also drops
    /// manual-edit bookkeeping and queued/in-flight tracking for unreferenced paths so a late
    /// worker result cannot resurrect an orphan.
    pub fn prune_analysis_cache(&mut self) -> usize {
        let (removed, keep) = prune_cache_for_references(
            &mut self.analysis_cache,
            &self.crate_a,
            &self.crate_b,
            &self.deck_track_paths,
        );
        self.manual_analysis_edits
            .retain(|key, _| keep.contains(key));
        self.analysis_backlog
            .retain(|request| keep.contains(&path_cache_key(&request.path)));
        let seen_before = self.analysis_seen.len();
        self.analysis_seen.retain(|key, _| keep.contains(key));
        let seen_changed = self.analysis_seen.len() != seen_before;
        if removed > 0 {
            self.library.invalidate_indexes();
        }
        if removed > 0 || seen_changed {
            self.analysis_cache_dirty = true;
            for (deck, loaded) in self.deck_track_paths.iter().enumerate() {
                if let Some(path) = loaded {
                    self.publish_deck_analysis(deck, path);
                }
            }
        }
        removed
    }

    /// Latest master-clock snapshot for the deck readouts.
    pub fn clock_frame(&self) -> ClockFrame {
        self.staged_clock.unwrap_or_else(|| self.engine.clock())
    }

    /// Tells the engine's clock which analysis belongs to a deck. Pure cache read + Arc clone.
    pub(crate) fn publish_deck_analysis(&self, deck: usize, path: &Path) {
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
            self.deck_loading[deck],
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

    fn editable_deck_path(&self, deck: usize) -> Result<PathBuf, String> {
        let deck = deck.min(1);
        let label = deck_label(deck);
        if self.deck_source_live(deck) {
            return Err(format!(
                "{label} is in LIVE mode; hot cues and beat-grid edits apply to file tracks."
            ));
        }
        if self.deck_loading[deck] {
            return Err(format!("{label} is still loading."));
        }
        if self.engine.duration_deck_seconds(deck) <= 0.0 {
            return Err(format!("Load a file track on {label} first."));
        }
        self.deck_track_paths[deck]
            .clone()
            .ok_or_else(|| format!("{label} has no file-backed track to edit."))
    }

    /// Returns the loaded deck's cache path, creating an analysis entry from the file
    /// fingerprint at this user-action boundary when none exists yet.
    fn ensure_deck_analysis_entry(&mut self, deck: usize) -> Result<PathBuf, String> {
        let path = self.editable_deck_path(deck)?;
        if self.analysis_cache.get(&path).is_none() {
            let fingerprint = FileFingerprint::from_path(&path)
                .ok_or_else(|| format!("Could not read {} for analysis.", path.display()))?;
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
        message: String,
    ) {
        let entry = self
            .manual_analysis_edits
            .entry(path_cache_key(path))
            .or_default();
        entry.grid |= edits.grid;
        entry.downbeat |= edits.downbeat;
        entry.hot_cues |= edits.hot_cues;
        self.republish_analysis_for_path(path);
        self.analysis_cache_dirty = false;
        self.status = message;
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
            self.status = format!("Could not set {} downbeat.", deck_label(deck));
            return;
        }
        self.mark_manual_analysis_edit(
            &path,
            ManualAnalysisEdits {
                grid: had_grid,
                downbeat: true,
                hot_cues: false,
            },
            format!(
                "{} downbeat set at {}.",
                deck_label(deck),
                format_time(playhead)
            ),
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
            self.status = format!("No beat grid is available on {}.", deck_label(deck));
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
            self.status = format!("No beat grid is available on {}.", deck_label(deck));
            return;
        };
        let message = if applied.abs() < 1.0e-9 {
            format!("{} beat grid is already at 0:00.", deck_label(deck))
        } else {
            format!(
                "{} beat grid nudged {:+.0} ms.",
                deck_label(deck),
                applied * 1_000.0
            )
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
            self.status = format!("Hot cue slots are 1–{HOT_CUE_SLOTS}.");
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
            self.status = format!("{} hot cue {} is empty.", deck_label(deck), slot + 1);
            return;
        };
        let duration = self.engine.duration_deck_seconds(deck).max(0.0);
        let target = position.clamp(0.0, duration);
        if self.engine.seek_deck_smoothed(deck, target) {
            self.deck_positions[deck] = target;
            self.status = format!(
                "{} hot cue {} at {}{}.",
                deck_label(deck),
                slot + 1,
                format_time(target),
                if self.engine.is_playing_deck(deck) {
                    ""
                } else {
                    " (paused)"
                }
            );
        } else {
            self.status = format!(
                "Could not jump {} to hot cue {}.",
                deck_label(deck),
                slot + 1
            );
        }
    }

    /// Stores the current playhead as a new hot cue in an empty slot and persists it.
    pub fn place_hot_cue(&mut self, deck: usize, slot: usize) {
        let deck = deck.min(1);
        if slot >= HOT_CUE_SLOTS as usize {
            self.status = format!("Hot cue slots are 1–{HOT_CUE_SLOTS}.");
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
            self.status = format!(
                "{} hot cue {} already has a cue.",
                deck_label(deck),
                slot + 1
            );
            return;
        }
        self.mark_manual_analysis_edit(
            &path,
            ManualAnalysisEdits {
                grid: false,
                downbeat: false,
                hot_cues: true,
            },
            format!(
                "{} hot cue {} set at {}.",
                deck_label(deck),
                slot + 1,
                format_time(playhead)
            ),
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
            format!("{} hot cue {} cleared.", deck_label(deck), slot + 1),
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

    /// Analysis for the drawer's selected row. Pure; safe during rendering.
    pub fn selected_analysis(&self, deck: usize) -> Option<&TrackAnalysis> {
        let deck = self.crate_deck_target(deck);
        let list = self.crate_for(deck);
        let reference = self.crate_reference_for(deck);
        let row = list
            .visible_rows_with(&self.analysis_cache, reference)
            .get(list.selected_row)?
            .clone();
        self.analysis_for_row(list, &row)
    }

    /// The selected row's BPM override for the drawer button. Pure.
    pub fn selected_bpm_multiplier(&self, deck: usize) -> BpmMultiplier {
        self.selected_analysis(deck)
            .map_or(BpmMultiplier::Normal, |analysis| analysis.bpm_multiplier)
    }

    /// Cycles the selected track's 0.5x / 1x / 2x override in the shared cache. This is a user
    /// action, so reading the fingerprint here is allowed.
    pub fn cycle_selected_bpm_multiplier(&mut self, deck: usize) {
        let deck = deck.min(1);
        let Some((path, virtual_id, missing)) = self.selected_crate_target(deck) else {
            self.status = "Select a track before changing its BPM multiplier.".into();
            return;
        };
        if missing {
            self.status = "Can't change BPM for a missing file.".into();
            return;
        }
        if self.analysis_cache.get(&path).is_none() {
            let Some(fingerprint) = FileFingerprint::from_path(&path) else {
                self.status = format!("Could not read {} for BPM analysis.", path.display());
                return;
            };
            let mut analysis = virtual_id
                .as_ref()
                .and_then(|id| self.crate_for(deck).virtual_track_analysis(id).cloned())
                .unwrap_or_default();
            analysis.fingerprint = fingerprint;
            self.analysis_cache
                .insert(path.clone(), fingerprint, analysis);
        }
        if let Some(analysis) = self.analysis_cache.get_mut(&path) {
            let multiplier = analysis.cycle_bpm_multiplier();
            let bpm = analysis.bpm_text();
            self.republish_analysis_for_path(&path);
            self.library.invalidate_indexes();
            self.analysis_cache_dirty = true;
            self.save_crate();
            self.status = if bpm == "—" {
                format!("BPM multiplier: {}.", multiplier.label())
            } else {
                format!("BPM multiplier: {} ({bpm} BPM).", multiplier.label())
            };
            return;
        }
        if let Some(id) = virtual_id {
            let multiplier = self
                .crate_for_mut(deck)
                .virtual_track_analysis_mut(&id)
                .map(TrackAnalysis::cycle_bpm_multiplier);
            if let Some(multiplier) = multiplier {
                self.library.invalidate_indexes();
                self.save_crate();
                self.status = format!("BPM multiplier: {}.", multiplier.label());
                return;
            }
        }
        self.status = "No analysis is available for this track yet.".into();
    }

    pub fn cycle_key_notation(&mut self) {
        self.settings.key_notation = self.settings.key_notation.next();
        let label = self.settings.key_notation.label();
        self.status = match preset::save_settings(&self.settings) {
            Ok(()) => format!("Key notation: {label}."),
            Err(error) => format!("Key notation: {label}; could not save settings: {error}"),
        };
    }

    /// Drawer status line: import first, then bulk-analysis progress and queue/worker state.
    pub fn analysis_status_text(&self) -> String {
        format_analysis_status(
            self.import_busy,
            self.bulk_analysis.as_ref(),
            self.analysis_seen.len(),
            self.analysis_worker.pending(),
            self.analysis_worker.busy(),
        )
    }

    pub fn crate_import_busy(&self) -> bool {
        self.import_busy
    }

    pub fn relink_busy(&self) -> bool {
        self.relink_job.is_some()
    }

    pub fn bulk_analysis_active(&self) -> bool {
        self.bulk_analysis.is_some()
    }

    /// Drawer RELINK entry point: searches every virtual crate in the active deck's crate for
    /// missing tracks below `root` on a worker thread, then applies results on the UI thread.
    pub fn relink_active_crate_missing(&mut self, root: PathBuf) {
        if self.relink_job.is_some() {
            self.status = "Wait for the current relink to finish.".into();
            return;
        }
        let deck = self.active_crate_deck();
        if !self.crate_for(deck).has_missing_virtual_tracks() {
            self.status = format!(
                "Crate {} has no missing virtual tracks to relink.",
                if deck == 0 { "A" } else { "B" }
            );
            return;
        }
        let snapshots = self.crate_for(deck).virtual_relink_snapshots();
        let (sender, receiver) = mpsc::channel();
        self.relink_job = Some(RelinkJob { deck, receiver });
        self.library_visible = true;
        self.crate_deck = deck;
        self.status = format!("Relinking missing tracks below {}…", root.display());
        let spawned = std::thread::Builder::new()
            .name("slktr-relink".to_owned())
            .spawn(move || {
                let mut relinked = Vec::with_capacity(snapshots.len());
                let mut fingerprints = HashMap::new();
                for (crate_id, mut imported) in snapshots {
                    let missing: Vec<_> = imported.all_tracks().iter().map(|t| t.missing).collect();
                    importers::relink_missing_tracks(&mut imported, Some(&root));
                    for (was_missing, track) in missing.into_iter().zip(imported.all_tracks()) {
                        if was_missing
                            && !track.missing
                            && let Some(fp) = FileFingerprint::from_path(&track.path)
                        {
                            fingerprints.insert(track.path.clone(), fp);
                        }
                    }
                    relinked.push((crate_id, imported));
                }
                let _ = sender.send(Ok(RelinkResult {
                    crates: relinked,
                    fingerprints,
                }));
            });
        if spawned.is_err() {
            self.relink_job = None;
            self.status = "Could not start the relink worker.".into();
        }
    }

    fn poll_relink(&mut self) -> bool {
        let event = self
            .relink_job
            .as_ref()
            .and_then(|job| match job.receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("relink worker stopped unexpectedly".to_owned()))
                }
            });
        let Some(result) = event else {
            return false;
        };
        let job = self.relink_job.take().expect("relink job exists");
        let deck = job.deck.min(1);
        match result {
            Ok(relinked) => {
                let resolved = self
                    .crate_for_mut(deck)
                    .apply_relinked_virtual_crates(relinked.crates);
                let still_missing = self.crate_for(deck).missing_virtual_track_count();
                let mut queued = 0;
                for path in &resolved {
                    if let Some(&fingerprint) = relinked.fingerprints.get(path)
                        && self.queue_analysis(path.clone(), fingerprint, None)
                    {
                        queued += 1;
                    }
                    self.republish_analysis_for_path(path);
                }
                if !resolved.is_empty() {
                    self.save_crate();
                }
                let mut status = format!(
                    "Relinked {} track(s); {} still missing.",
                    resolved.len(),
                    still_missing
                );
                if queued > 0 {
                    status.push_str(&format!(" Queued {queued} for analysis."));
                }
                self.status = status;
            }
            Err(error) => self.status = format!("Relink failed: {error}"),
        }
        true
    }

    fn cancel_bulk_analysis(&mut self) {
        if self.bulk_analysis.take().is_none() {
            return;
        }
        self.analysis_worker.cancel_bulk();
        self.status = "Library analysis cancelled.".into();
    }

    fn start_library_analysis(&mut self, paths: Vec<PathBuf>) {
        self.cancel_bulk_analysis();
        let total_hint = paths.len();
        if paths.is_empty() {
            self.status = "No tracks to analyze.".into();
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
                        }) {
                            return;
                        }
                        total += 1;
                    }
                }
                let _ = sender.send(total);
            });
        if spawned.is_err() {
            self.status = "Could not start the bulk analysis worker.".into();
            return;
        }
        self.bulk_analysis = Some(BulkAnalysisJob {
            deck: self.active_crate_deck(),
            receiver: Some(receiver),
            total_hint,
            total: 0,
            completed: 0,
            collector_done: false,
        });
        self.status = format!("Checking {total_hint} tracks for analysis.");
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
                "No tracks need analysis.".into()
            } else {
                format!("Library analysis finished for {} tracks.", job.completed)
            };
            self.rebuild_library_cache();
            return true;
        }
        self.bulk_analysis = Some(job);
        false
    }

    fn selected_crate_target(
        &self,
        deck: usize,
    ) -> Option<(PathBuf, Option<VirtualTrackId>, bool)> {
        let deck = self.crate_deck_target(deck);
        let list = self.crate_for(deck);
        let reference = self.crate_reference_for(deck);
        let row = list
            .visible_rows_with(&self.analysis_cache, reference)
            .get(list.selected_row)?
            .clone();
        match row.kind {
            CrateRowKind::Track { index } => list
                .entries
                .get(index)
                .map(|entry| (entry.path.clone(), None, false)),
            CrateRowKind::VirtualTrack { id } => list
                .virtual_track(&id)
                .map(|track| (track.path.clone(), Some(id), track.missing)),
            _ => None,
        }
    }

    /// Imports a Rekordbox XML, Serato crate or M3U on a worker thread. The file dialog and
    /// parser stay outside the hot-reloaded UI; only the result is applied on the UI thread.
    pub fn import_crate_file(&mut self, path: PathBuf) {
        if self.import_busy {
            self.status = "Wait for the current crate import to finish.".into();
            return;
        }
        let deck = self.active_crate_deck();
        let display = path.display().to_string();
        let (sender, receiver) = mpsc::channel();
        self.import_rx = Some(receiver);
        self.import_busy = true;
        self.pending_import_deck = deck;
        self.library_visible = true;
        self.crate_deck = deck;
        self.status = format!("Importing {display}…");
        let spawned = std::thread::Builder::new()
            .name("slktr-import".to_owned())
            .spawn(move || {
                let result = importers::import_file(&path).map(|mut imported| {
                    let relinked = importers::relink_missing_tracks(&mut imported, None);
                    if relinked > 0 {
                        imported
                            .warnings
                            .push(format!("Relinked {relinked} missing track(s)."));
                    }
                    fingerprint_import(&mut imported.playlists);
                    imported
                });
                let _ = sender.send(result);
            });
        if spawned.is_err() {
            self.import_rx = None;
            self.import_busy = false;
            self.status = "Could not start the crate import worker.".into();
        }
    }

    /// Seeds the shared cache from imported metadata and queues audio analysis only for tracks
    /// still missing BPM, key or a beat grid. Runs on the UI thread but only at the import
    /// boundary.
    fn prepare_imported_analysis(&mut self, imported: &ImportedCrate) {
        for track in imported.all_tracks() {
            if track.missing || !crate_list::is_supported_audio(&track.path) {
                continue;
            }
            let fingerprint = track.analysis.fingerprint;
            if fingerprint.is_empty() {
                continue;
            }
            if self.analysis_cache.is_current(&track.path, fingerprint) {
                if let Some(existing) = self.analysis_cache.get_mut(&track.path) {
                    existing.fill_missing_from(&track.analysis);
                }
            } else {
                self.manual_analysis_edits
                    .remove(&path_cache_key(&track.path));
                // Keep the user's riddim and tags when a changed file replaces its entry.
                self.analysis_cache.invalidate(&track.path);
                self.analysis_cache.merge_analysis(
                    track.path.clone(),
                    fingerprint,
                    track.analysis.clone(),
                );
            }
            self.republish_analysis_for_path(&track.path);
            if self
                .analysis_cache
                .get(&track.path)
                .is_some_and(TrackAnalysis::needs_analysis)
            {
                self.queue_analysis(track.path.clone(), fingerprint, None);
            }
        }
        // Cached analysis fields (BPM/key/artist) feed library filters, sorting and search.
        self.library.invalidate_indexes();
    }

    /// Queues one path for background analysis. Returns true when this call added a new
    /// outstanding request; duplicates and already-complete cache entries return false.
    fn queue_analysis(
        &mut self,
        path: PathBuf,
        fingerprint: FileFingerprint,
        pcm: Option<Arc<[f32]>>,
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
        let request = AnalysisRequest {
            path,
            fingerprint,
            pcm,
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

    fn poll_analysis(&mut self, time: f64) -> bool {
        let mut changed = false;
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
                self.analysis_cache_dirty = true;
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
                    self.analysis_cache_dirty = true;
                    changed = true;
                }
                Err(error) => {
                    self.status =
                        format!("Analysis failed for {}: {error}", outcome.path.display());
                    changed = true;
                }
            }
        }
        self.drain_analysis_backlog();
        if self.poll_bulk_analysis() {
            changed = true;
        }
        if self.analysis_cache_dirty
            && ((self.analysis_seen.is_empty() && self.bulk_analysis.is_none())
                || time - self.last_analysis_save >= 2.0)
        {
            self.schedule_library_save();
            self.analysis_cache_dirty = false;
            self.last_analysis_save = time;
        }
        changed
    }

    /// The decoded length of `path`, when a deck has finished loading it.
    fn loaded_duration(&self, path: &Path) -> Option<f64> {
        (0..2)
            .find(|&deck| {
                self.deck_track_paths[deck].as_deref() == Some(path)
                    && !self.deck_loading[deck]
                    && !self.engine.deck_loading(deck)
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

    fn poll_import(&mut self) -> bool {
        let event = self
            .import_rx
            .as_ref()
            .and_then(|receiver| match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("crate import worker stopped unexpectedly".to_owned()))
                }
            });
        let Some(result) = event else {
            return false;
        };
        self.import_rx = None;
        self.import_busy = false;
        let deck = self.pending_import_deck.min(1);
        match result {
            Ok(imported) => {
                let warning_count = imported.warnings.len();
                let first_warning = imported.warnings.first().cloned();
                self.prepare_imported_analysis(&imported);
                let summary = self.crate_for_mut(deck).add_imported_crate(imported);
                self.library_visible = true;
                self.crate_deck = deck;
                self.save_crate();
                let mut status = if summary.tracks == 0 {
                    format!("Imported {}: no supported tracks.", summary.name)
                } else {
                    format!(
                        "Imported {}: {} track(s), {} playlist(s).",
                        summary.name, summary.tracks, summary.playlists
                    )
                };
                if summary.missing > 0 {
                    status.push_str(&format!(
                        " {} missing file(s); use RELINK in the library to restore them.",
                        summary.missing
                    ));
                }
                if summary.skipped > 0 {
                    status.push_str(&format!(" Skipped {} unsupported.", summary.skipped));
                }
                if summary.replaced {
                    status.push_str(" Replaced the previous import.");
                }
                if warning_count > 0 {
                    status.push_str(&format!(" {warning_count} warning(s)."));
                    if let Some(warning) = first_warning {
                        status.push(' ');
                        status.push_str(&warning);
                    }
                }
                self.status = status;
                true
            }
            Err(error) => {
                self.status = format!("Crate import failed: {error}");
                true
            }
        }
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
            self.status = error;
        }
    }

    fn apply_library_result(&mut self, result: LibraryResult) -> bool {
        match result {
            LibraryResult::Loaded(deck, id, path, fingerprint) => {
                if self.deck_load_request_id[deck] != id
                    || self.deck_track_paths[deck].as_ref() != Some(&path)
                {
                    return false;
                }
                let mut invalidated = false;
                // An entry holding only tags has an empty fingerprint: nothing to invalidate.
                if self
                    .analysis_cache
                    .fingerprint(&path)
                    .is_some_and(|stored| !stored.is_empty() && Some(stored) != fingerprint)
                {
                    self.analysis_cache.invalidate(&path);
                    self.manual_analysis_edits.remove(&path_cache_key(&path));
                    self.library.invalidate_indexes();
                    self.analysis_cache_dirty = true;
                    invalidated = true;
                }
                self.publish_deck_analysis(deck, &path);
                if let Some(fingerprint) = fingerprint {
                    let pcm = self.engine.track_deck_samples(deck);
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
                }
                self.analysis_cache_dirty |= changed;
                changed
            }
            LibraryResult::Saved(version, result) => {
                if self.persistence.writing == Some(version) {
                    self.persistence.writing = None;
                }
                if let Err(error) = result {
                    self.status = format!("Could not save library: {error}");
                    return true;
                }
                false
            }
            LibraryResult::Reloaded(token, result) => self.ipc_reload_finished(token, result),
            LibraryResult::Barrier => false,
        }
    }

    fn poll_library_io(&mut self) -> bool {
        let mut changed = false;
        while let Some(result) = self
            .persistence
            .worker
            .as_ref()
            .and_then(|w| w.results.try_recv().ok())
        {
            changed |= self.apply_library_result(result);
        }
        if self.persistence.writing.is_none()
            && self
                .persistence
                .pending
                .is_some_and(|since| since.elapsed() >= Duration::from_millis(200))
        {
            let version = self.persistence.revision;
            self.persistence.pending = None;
            let snapshot = Box::new(LibrarySnapshot {
                library: self.library.clone(),
                decks: [self.crate_a.clone(), self.crate_b.clone()],
                analysis: self.analysis_cache.clone(),
            });
            match self.persistence.send(LibraryJob::Save(version, snapshot)) {
                Ok(()) => self.persistence.writing = Some(version),
                Err(error) => {
                    self.status = error;
                    changed = true;
                }
            }
        }
        changed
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
        self.bump_deck_load_request(deck);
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
        self.pending_crate_load[deck] = None;
        self.pending_virtual_load[deck] = Some(id);
        self.pending_analysis_path[deck] = Some(path.clone());
        self.deck_track_paths[deck] = Some(path.clone());
        self.deck_artists[deck] = artist;
        self.engine.set_deck_analysis(deck, None);
        self.crate_for_mut(deck).loaded = None;
        self.crate_for_mut(deck).loaded_virtual = None;
        let art_path = path.clone();
        match self.engine.load_deck_async(deck, path) {
            Ok(()) => {
                self.deck_loading[deck] = true;
                self.request_art_for_path(&art_path);
                self.status = format!("Loading imported track on {}: {title}", deck_label(deck));
            }
            Err(error) => {
                self.pending_virtual_load[deck] = None;
                self.pending_analysis_path[deck] = None;
                self.deck_track_paths[deck] = None;
                self.deck_artists[deck].clear();
                self.engine.set_deck_analysis(deck, None);
                self.status = format!("Could not load imported track: {error}");
            }
        }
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
            self.status = format!(
                "Missing imported file: {} (use RELINK in the library to restore it).",
                path.display()
            );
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
        self.header_popover = HeaderPopover::None;
        self.library_visible = true;
        self.library_focus_pending = true;
        self.crate_deck = self.crate_deck_target(deck);
        self.library_menu = None;
    }

    /// Set the destination deck for keyboard and MIDI loads.
    pub fn select_crate_deck(&mut self, deck: usize) {
        self.close_dropdown();
        self.crate_deck = self.crate_deck_target(deck);
        self.library_visible = true;
        self.sync_crate_query_selection(self.crate_deck);
        self.status = format!(
            "Crate {} active. Loads go to {}.",
            if self.crate_deck == 0 { "A" } else { "B" },
            deck_label(self.crate_deck)
        );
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

    /// Returns true when the row produced an action (folder toggle or track load).
    pub fn activate_crate_row(&mut self, deck: usize, row: usize) -> bool {
        let deck = deck.min(1);
        let reference = self.crate_reference_for(deck);
        let activation = {
            let Self {
                crate_a,
                crate_b,
                analysis_cache,
                ..
            } = self;
            let list = if deck == 0 { crate_a } else { crate_b };
            list.activate_visible_with(row, analysis_cache, reference)
        };
        match activation {
            Some(CrateActivation::Folder { path, expanded }) => {
                self.library_visible = true;
                self.crate_deck = deck;
                let state = if expanded { "expanded" } else { "collapsed" };
                self.status = format!(
                    "Crate {} folder {state}: {}",
                    if deck == 0 { "A" } else { "B" },
                    path.display()
                );
                true
            }
            Some(CrateActivation::Track { index, .. }) => {
                self.load_crate_index_for(deck, index);
                true
            }
            Some(CrateActivation::VirtualFolder {
                crate_id,
                playlist,
                expanded,
            }) => {
                self.library_visible = true;
                self.crate_deck = deck;
                let name = self.crate_for(deck).virtual_crate(&crate_id).map_or_else(
                    || crate_id.clone(),
                    |virtual_crate| virtual_crate.name.clone(),
                );
                let state = if expanded { "expanded" } else { "collapsed" };
                self.status = format!(
                    "Imported crate {name} {state} (playlist {}).",
                    if playlist.is_empty() {
                        "root".to_owned()
                    } else {
                        playlist
                            .iter()
                            .map(usize::to_string)
                            .collect::<Vec<_>>()
                            .join(".")
                    }
                );
                true
            }
            Some(CrateActivation::VirtualTrack {
                id,
                path,
                title,
                missing,
            }) => {
                self.library_visible = true;
                self.crate_deck = deck;
                if missing {
                    self.status = format!(
                        "Missing imported file: {} (use RELINK in the library to restore it).",
                        path.display()
                    );
                    true
                } else {
                    self.load_virtual_track_for(deck, id, path, title);
                    true
                }
            }
            None => false,
        }
    }

    /// Step from the loaded crate track, wrapping at either end. With no track loaded from
    /// the crate, start playback from its selection.
    pub fn step_crate_playback(&mut self, deck: usize, delta: i8) {
        if self.deck_source_live(deck) {
            self.status = format!(
                "{} is in LIVE mode; track stepping is a FILE action.",
                deck_label(deck)
            );
            return;
        }
        if self.deck_loading[deck] {
            self.status = format!("{} is already loading.", deck_label(deck));
            return;
        }
        let virtual_active = self.crate_for(deck).loaded_virtual.is_some()
            || self.crate_for(deck).selected_virtual.is_some();
        if virtual_active {
            let next = self.crate_for(deck).active_virtual_neighbor(delta);
            if let Some(id) = next {
                self.load_virtual_neighbor_for(deck, id);
            } else {
                self.status = format!(
                    "No playable imported track next to the current selection on {}.",
                    deck_label(deck)
                );
            }
            return;
        }
        let crate_list = self.crate_for(deck);
        let len = crate_list.entries.len();
        if len == 0 {
            self.status = format!("Crate {} is empty.", if deck == 0 { "A" } else { "B" });
            return;
        }
        let target = crate_list.loaded.map_or(crate_list.selected, |loaded| {
            if delta < 0 {
                (loaded + len - 1) % len
            } else {
                (loaded + 1) % len
            }
        });
        self.load_crate_index_for(deck, target);
    }

    /// Loads a flat entry index. Kept for direct entry loads (auto-next, tests and the
    /// external API); tree rows go through [`Self::activate_crate_row`].
    pub fn load_crate_index(&mut self, index: usize) {
        let deck = self.active_crate_deck();
        self.load_crate_index_for(deck, index);
    }

    pub fn load_crate_index_for(&mut self, deck: usize, index: usize) {
        self.disengage_manual_override();
        let deck = deck.min(1);
        let Some(entry) = self.crate_for(deck).entries.get(index).cloned() else {
            self.status = format!("Crate {} is empty.", if deck == 0 { "A" } else { "B" });
            return;
        };
        self.bump_deck_load_request(deck);
        // Reveal the row before loading so a track inside a closed folder is visible.
        let reference = self.crate_reference_for(deck);
        {
            let Self {
                crate_a,
                crate_b,
                analysis_cache,
                ..
            } = self;
            let list = if deck == 0 { crate_a } else { crate_b };
            list.reveal_entry_with(index, analysis_cache, reference);
        }
        self.pending_crate_load[deck] = Some((index, entry.path.clone()));
        self.pending_virtual_load[deck] = None;
        self.pending_analysis_path[deck] = Some(entry.path.clone());
        self.deck_track_paths[deck] = Some(entry.path.clone());
        self.deck_artists[deck] = self.resolve_artist_for_path(deck, &entry.path);
        self.engine.set_deck_analysis(deck, None);
        self.crate_for_mut(deck).loaded_virtual = None;
        let art_path = entry.path.clone();
        match self.engine.load_deck_async(deck, entry.path) {
            Ok(()) => {
                self.deck_loading[deck] = true;
                self.request_art_for_path(&art_path);
                self.status = format!(
                    "Loading crate {} track on {}: {}",
                    if deck == 0 { "A" } else { "B" },
                    deck_label(deck),
                    entry.title
                );
            }
            Err(error) => {
                self.pending_crate_load[deck] = None;
                self.pending_analysis_path[deck] = None;
                self.deck_track_paths[deck] = None;
                self.deck_artists[deck].clear();
                self.engine.set_deck_analysis(deck, None);
                self.status = format!("Could not load crate track: {error}");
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
            "No new supported audio files were added.".into()
        } else {
            format!(
                "Added {added} track(s) to crate {}.",
                if deck == 0 { "A" } else { "B" }
            )
        };
        added
    }

    // ── Desktop drag and drop ──────────────────────────────────────────────────────────────

    pub fn drag_hover_target(&self, target: DropTarget) -> bool {
        match target.normalized() {
            DropTarget::Deck(deck) => self.drag_hover.deck(deck),
            DropTarget::Crate(_) => self.drag_hover.library(),
            DropTarget::SamplePad(pad) => self.drag_hover.pad(pad),
        }
    }

    pub fn set_drag_hover(&mut self, target: DropTarget, over: bool) {
        self.drag_hover.set(target, over);
    }

    pub fn handle_file_drop(&mut self, target: DropTarget, paths: &[PathBuf]) {
        self.drag_hover.clear();
        match plan_drop(target, paths) {
            DropAction::Deck { deck, batch } => self.drop_batch_on_deck(deck, batch),
            DropAction::Crate { deck, batch } => self.drop_batch_on_crate(deck, batch),
            DropAction::Pad { pad, batch } => self.drop_batch_on_pad(pad, batch),
        }
    }

    /// A drag with no supported files is claimed by the target so the footer can explain why
    /// it landed nowhere. Nothing is loaded and no target stays highlighted.
    pub fn handle_rejected_drop(&mut self, target: DropTarget, paths: &[PathBuf]) {
        self.drag_hover.clear();
        let names = summarize_paths(paths);
        let accepted = match target.normalized() {
            DropTarget::SamplePad(_) => "one supported audio file",
            _ => "supported audio files or a folder",
        };
        self.status = format!(
            "Can't drop {names} on {}: expected {accepted} ({SUPPORTED_AUDIO_LABEL}).",
            target_label(target)
        );
    }

    fn drop_batch_on_deck(&mut self, deck: usize, batch: DropBatch) {
        let deck = deck.min(1);
        if batch.is_empty() {
            self.status = format!("Nothing was loaded on {}.", deck_label(deck));
            return;
        }
        let crate_name = if deck == 0 { "A" } else { "B" };
        let mut notes = Vec::new();

        if let Some(first) = batch.audio.first().cloned() {
            let added = self.crate_for_mut(deck).add_paths(batch.audio.clone());
            if added > 0 {
                notes.push(format!("added {added} to crate {crate_name}"));
                self.save_crate();
            }
            if let Some(index) = self
                .crate_for(deck)
                .entries
                .iter()
                .position(|entry| entry.path == first)
            {
                self.crate_for_mut(deck).reveal_entry(index);
            }
            self.load_track_with_policy(deck, first, true, true);
            if batch.audio.len() > 1 {
                notes.push(format!(
                    "ignored {} extra file(s) (one deck loads one track)",
                    batch.audio.len() - 1
                ));
            }
        }

        for folder in batch.folders {
            self.queue_crate_folder(deck, folder);
            self.library_visible = true;
            self.crate_deck = deck;
            notes.push("indexing folder".to_owned());
        }
        if !batch.unsupported.is_empty() {
            notes.push(format!(
                "ignored {} unsupported file(s)",
                batch.unsupported.len()
            ));
        }
        if !notes.is_empty() {
            self.status = format!("{} · {}", self.status, notes.join(" · "));
        } else if batch.audio.is_empty() {
            // An existing crate track still loads even when `add_paths` added nothing; only
            // report an empty drop when no audio file was present at all.
            self.status = format!("Nothing was loaded on {}.", deck_label(deck));
        }
    }

    fn drop_batch_on_crate(&mut self, deck: usize, batch: DropBatch) {
        let deck = self.crate_deck_target(deck);
        self.library_visible = true;
        self.crate_deck = deck;
        let crate_name = if deck == 0 { "A" } else { "B" };
        if batch.is_empty() {
            self.status = format!("Nothing was added to crate {crate_name}.");
            return;
        }
        let mut notes = Vec::new();

        if !batch.audio.is_empty() {
            let added = self.crate_for_mut(deck).add_paths(batch.audio.clone());
            if let Some(index) = batch.audio.iter().find_map(|path| {
                self.crate_for(deck)
                    .entries
                    .iter()
                    .position(|entry| &entry.path == path)
            }) {
                self.crate_for_mut(deck).reveal_entry(index);
            }
            notes.push(format!("added {added} track(s)"));
            if added > 0 {
                self.save_crate();
            }
        }
        let folder_count = batch.folders.len();
        for folder in batch.folders {
            self.queue_crate_folder(deck, folder);
        }
        if folder_count > 0 {
            notes.push(format!("indexing {folder_count} folder(s)"));
        }
        if !batch.unsupported.is_empty() {
            notes.push(format!(
                "ignored {} unsupported file(s)",
                batch.unsupported.len()
            ));
        }
        self.status = if notes.is_empty() {
            format!("Nothing was added to crate {crate_name}.")
        } else {
            format!("Crate {crate_name}: {}.", notes.join(" · "))
        };
    }

    fn drop_batch_on_pad(&mut self, pad: usize, batch: DropBatch) {
        let pad = pad.min(PAD_COUNT - 1);
        let mut notes = Vec::new();
        if let Some(first) = batch.audio.first().cloned() {
            self.load_sample_async(pad, first);
            if batch.audio.len() > 1 {
                notes.push(format!(
                    "ignored {} extra file(s) (one file per pad)",
                    batch.audio.len() - 1
                ));
            }
        }
        if !batch.folders.is_empty() {
            notes.push("folders cannot load a sample pad".to_owned());
        }
        if !batch.unsupported.is_empty() {
            notes.push(format!(
                "ignored {} unsupported file(s)",
                batch.unsupported.len()
            ));
        }
        if !notes.is_empty() {
            self.status = format!("{} · {}", self.status, notes.join(" · "));
        }
    }

    /// Queues a folder scan on the deck's worker. One scan runs per deck; extra dropped
    /// folders wait their turn so a multi-folder drop is not silently discarded.
    fn queue_crate_folder(&mut self, deck: usize, path: PathBuf) {
        let deck = deck.min(1);
        self.crate_scan_queue[deck].push_back(path.clone());
        if let Some(started) = self.begin_next_crate_scan(deck) {
            self.status = format!(
                "Scanning crate {} folder: {}",
                if deck == 0 { "A" } else { "B" },
                started.display()
            );
        } else {
            self.status = format!(
                "Queued crate {} folder: {}",
                if deck == 0 { "A" } else { "B" },
                path.display()
            );
        }
    }

    fn begin_next_crate_scan(&mut self, deck: usize) -> Option<PathBuf> {
        let deck = deck.min(1);
        if self.crate_scan[deck].is_some() {
            return None;
        }
        let path = self.crate_scan_queue[deck].pop_front()?;
        let (sender, receiver) = mpsc::channel();
        self.scanning_root[deck] = Some(path.clone());
        self.crate_scan[deck] = Some(receiver);
        self.crate_scanning[deck] = true;
        let scan_path = path.clone();
        std::thread::spawn(move || {
            let result = Ok(scan_folder(&scan_path));
            let _ = sender.send(result);
        });
        Some(path)
    }

    pub fn clear_crate(&mut self) {
        let deck = self.active_crate_deck();
        self.crate_scan[deck] = None;
        self.crate_scan_queue[deck].clear();
        self.crate_scanning[deck] = false;
        if self
            .bulk_analysis
            .as_ref()
            .is_some_and(|job| job.deck == deck)
        {
            self.cancel_bulk_analysis();
        }
        if self.relink_job.as_ref().is_some_and(|job| job.deck == deck) {
            self.relink_job = None;
        }
        self.crate_for_mut(deck).clear();
        self.crate_search_edits[deck] = TextEdit::default();
        let pruned = self.prune_analysis_cache();
        self.analysis_cache_dirty = false;
        self.save_crate();
        self.status = if pruned > 0 {
            format!(
                "Crate {} cleared; pruned {pruned} unused analysis cache entr{}.",
                if deck == 0 { "A" } else { "B" },
                if pruned == 1 { "y" } else { "ies" }
            )
        } else {
            format!("Crate {} cleared.", if deck == 0 { "A" } else { "B" })
        };
    }

    pub fn toggle_crate_auto_next(&mut self) {
        let deck = self.active_crate_deck();
        let list = self.crate_for_mut(deck);
        list.auto_next = !list.auto_next;
        let on = list.auto_next;
        self.schedule_library_save();
        self.status = if on {
            format!(
                "Crate {} auto-next on: its next track loads when {} ends.",
                if deck == 0 { "A" } else { "B" },
                deck_label(deck)
            )
        } else {
            format!("Crate {} auto-next off.", if deck == 0 { "A" } else { "B" })
        };
    }

    fn save_crate(&mut self) {
        self.sync_crates_into_library();
        self.rebuild_library_cache();
        self.schedule_library_save();
    }

    fn schedule_library_save(&mut self) {
        if self.crate_load_failed {
            return;
        }
        self.persistence.schedule();
    }

    pub fn load_external_track_to(&mut self, deck: usize, path: std::path::PathBuf) {
        self.load_track_with_policy(deck, path, true, true);
    }

    // Preloads must publish paused, even if the UI is delayed by a slow frame.
    fn load_track_internal(&mut self, deck: usize, path: PathBuf) {
        self.request_external_track(deck, path, false);
    }

    fn request_external_track(&mut self, deck: usize, path: PathBuf, autoplay: bool) {
        let deck = deck.min(1);
        let _req = self.bump_deck_load_request(deck);
        self.pending_crate_load[deck] = None;
        self.pending_virtual_load[deck] = None;
        self.pending_analysis_path[deck] = Some(path.clone());
        self.deck_track_paths[deck] = Some(path.clone());
        self.deck_artists[deck] = self.resolve_artist_for_path(deck, &path);
        self.engine.set_deck_analysis(deck, None);
        self.crate_for_mut(deck).loaded = None;
        self.crate_for_mut(deck).loaded_virtual = None;
        let label = path.display().to_string();
        let art_path = path.clone();
        match self.engine.request_deck_load(deck, path, autoplay) {
            Ok(()) => {
                self.deck_loading[deck] = true;
                self.request_art_for_path(&art_path);
                self.status = format!("Loading {label} on {}…", deck_label(deck));
            }
            Err(error) => {
                self.pending_analysis_path[deck] = None;
                self.deck_track_paths[deck] = None;
                self.deck_artists[deck].clear();
                self.engine.set_deck_analysis(deck, None);
                self.deck_loading[deck] = false;
                self.status = format!("Could not load that file: {error}");
            }
        }
    }

    pub fn rescan_midi(&mut self) {
        self.midi.rescan();
        self.status = self.midi.status().to_owned();
    }

    fn perform_midi_action(&mut self, action: MidiAction, tx: &mut Tx) {
        match action {
            MidiAction::PlayPause => self.toggle_play(0),
            MidiAction::DeckPlayPause(deck) => self.toggle_play(deck.min(1)),
            MidiAction::DeckCue(deck) => self.jump_to_cue(deck.min(1)),
            MidiAction::DeckARewind => self.trigger_backspin(0),
            MidiAction::DeckBRewind => self.trigger_backspin(1),
            MidiAction::ToggleRecord => self.toggle_recording(tx),
            MidiAction::TapTempo => self.tap_tempo(),
            MidiAction::TriggerPad(slot) if slot < PAD_COUNT => self.trigger_sample(slot),
            MidiAction::TriggerPad(_) => {}
            MidiAction::CycleFilterMode => self.toggle_filter_mode(),
            MidiAction::CratePrev => self.crate_step(-1, tx),
            MidiAction::CrateNext => self.crate_step(1, tx),
            MidiAction::CrateLoadSelected => self.load_crate_selected(),
            MidiAction::CrateToggle => self.toggle_crate(self.active_crate_deck()),
            MidiAction::GlobalStop => self.global_stop(),
            // Momentary actions normally arrive through `Dispatch::ActionHold`; a one-shot
            // press here still punches the hold on so a legacy/odd controller cannot stick off.
            MidiAction::DeckFxHold(deck) => self.set_fx_hold(deck, true),
            MidiAction::HotCue { deck, slot } if deck < 2 && slot < HOT_CUE_SLOTS as usize => {
                self.trigger_hot_cue(deck, slot);
            }
            MidiAction::HotCue { .. } => {}
        }
    }

    /// One dispatch path for the built-in profile, learned bindings and imported profiles.
    fn apply_midi_override_for_event(&mut self, event: MidiEvent) {
        if let Some(mapped) = self.mapping.mapped_param(event) {
            if mapped == ParamId::CROSSFADER {
                self.handle_manual_crossfader_touch();
            } else if (self.autodj.config.auto_enabled
                || matches!(self.autodj.phase, autodj::AutoDjPhase::Transitioning { .. })
                || self.auto_crossfade.target().is_some())
                && Self::manual_control(mapped)
            {
                self.disengage_manual_override();
            }
        }
    }

    fn handle_midi(&mut self, event: MidiEvent, tx: &mut Tx) -> bool {
        let mut learned = false;
        if self.learn.active()
            && let Some(target) = self.learn.armed()
        {
            if matches!(event, MidiEvent::Note { velocity: 0, .. }) {
                return true;
            }
            let name = match target {
                LearnTarget::Param(id) => {
                    self.mapping.learn_binding(id, event);
                    id.name().to_owned()
                }
                LearnTarget::Action(action) => {
                    self.mapping.learn_action_binding(action, event);
                    action_label(action).to_owned()
                }
            };
            let saved = preset::save_default_mapping(&self.mapping);
            self.learn.confirm(event, saved.is_ok());
            self.status = match saved {
                Ok(()) => format!("MIDI bound to {name}."),
                Err(error) => format!("MIDI bound to {name}; could not save mapping: {error}"),
            };
            learned = true;
        }

        self.apply_midi_override_for_event(event);
        match self.mapping.dispatch(event, &self.params) {
            Dispatch::Handled => true,
            Dispatch::Action(action) => {
                self.perform_midi_action(action, tx);
                true
            }
            Dispatch::ActionHold(action, held) => {
                if let MidiAction::DeckFxHold(deck) = action {
                    self.set_fx_hold(deck, held);
                }
                true
            }
            Dispatch::Unhandled => learned,
        }
    }

    pub fn toggle_recording(&mut self, tx: &mut Tx) {
        match self.recording {
            RecordingUi::Idle => match self.engine.start_recording() {
                Ok(()) => {
                    self.recording = RecordingUi::Capturing(0);
                    self.status = "Recording the master bus to WAV…".into();
                }
                Err(error) => self.status = format!("Could not start recording: {error}"),
            },
            RecordingUi::Capturing(_) => self.finish_capture(),
            RecordingUi::Pending(id) => self.save_take(id, tx),
            RecordingUi::ChoosingPath(_) | RecordingUi::Writing(_) => {}
        }
    }

    fn discard_take(&mut self, id: u64) {
        if self.recording == RecordingUi::Pending(id) && self.engine.discard_recording(id) {
            self.recording = RecordingUi::Idle;
            self.status = "Recording discarded.".into();
        }
    }

    fn finish_capture(&mut self) {
        match self.engine.stop_recording() {
            Some(take) => {
                self.recording = RecordingUi::Pending(take.id);
                let reason = if take.full {
                    "Recording limit reached"
                } else {
                    "Recording stopped"
                };
                self.status = format!("{reason} ({:.1}s) — SAVE or × to discard.", take.seconds);
            }
            None => {
                self.recording = RecordingUi::Idle;
                self.status = "Recording stopped: no audio was captured.".into();
            }
        }
    }

    fn save_take(&mut self, id: u64, tx: &mut Tx) {
        self.recording = RecordingUi::ChoosingPath(id);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        let options = FileDialogOptions {
            title: "Save dub recording".into(),
            file_name: Some(format!("slktr-{stamp}.wav")),
            filters: vec![("WAV audio".into(), vec!["wav".into()])],
            ..Default::default()
        };
        tx.save_file(options, move |state: &mut State, result, _| {
            if state.recording != RecordingUi::ChoosingPath(id) {
                return;
            }
            let outcome = match result {
                Ok(Some(path)) => state.engine.write_recording(id, path),
                Ok(None) => Err("Save cancelled".into()),
                Err(error) => Err(format!("Save dialog error: {error}")),
            };
            match outcome {
                Ok(()) => {
                    state.recording = RecordingUi::Writing(id);
                    state.status = "Saving recording…".into();
                }
                Err(error) => {
                    state.recording = RecordingUi::Pending(id);
                    state.status = format!("{error}. Recording retained; press SAVE to retry.");
                }
            }
        });
    }

    /// Advances the UI-only CDJ-style title marquees on the poll clock and publishes their
    /// horizontal scroll offset through `Live` bindings without rebuilding the view tree.
    fn poll_title_marquees(&mut self, elapsed: f32) -> bool {
        let window_width = self.window_size()[0];
        let headless = rune::is_headless();
        let mut reset_any = false;
        for deck in 0..2 {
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
                reset_any = true;
            } else {
                self.deck_title_marquees[deck].advance(elapsed, headless);
            }
            let offset = self.deck_title_marquees[deck].offset(headless);
            let x = if offset > 0.0 { -offset } else { 0.0 };
            self.live_deck_title_offset[deck].set([x, 0.0]);
        }
        reset_any
    }

    fn poll(&mut self, time: f64, tx: &mut Tx) -> bool {
        use std::fmt::Write as _;
        // A shown window only runs `poll` again when a wake is armed. Re-arm at ~30 Hz to match
        // the meter/housekeeping cadence without spinning at full display refresh rate.
        tx.wake_after(Duration::from_millis(33));
        // Before the gate so a wake from an IPC client is answered at once.
        let ipc_changed = self.drain_ipc();
        if !poll_due(time, self.last_poll) {
            return ipc_changed;
        }
        let elapsed = if self.last_poll < 0.0 {
            0.0
        } else {
            (time - self.last_poll) as f32
        };
        self.last_poll = time;

        let midi_health_changed = self.midi.poll_health();
        let crossfader_before_midi = self.params.get(ParamId::CROSSFADER);
        let mut midi_changed = false;
        self.midi.drain_into(&mut self.midi_batch);
        for index in 0..self.midi_batch.len() {
            let event = self.midi_batch[index];
            midi_changed |= self.handle_midi(event, tx);
        }
        // A handled CC requests a redraw, but must not consume the housekeeping tick.
        let mut changed = ipc_changed || midi_health_changed || midi_changed;
        for flash in &mut self.instant_double_flash {
            if *flash > 0.0 {
                *flash = (*flash - elapsed).max(0.0);
                changed = true;
            }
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
        if std::mem::take(&mut self.library_focus_pending)
            && self.library_visible
            && !self.library_creating_crate
            && self.smart_crate_modal.is_none()
            && self.track_tag_modal.is_none()
        {
            tx.focus("library-search-input", true);
            changed = true;
        }
        if self.library_search_pending {
            self.rebuild_library_cache();
            changed = true;
        }
        changed |= self.poll_library_io();
        changed |= self
            .auto_crossfade
            .after_midi(&self.params, crossfader_before_midi, elapsed);
        if let RecordingUi::Capturing(previous) = self.recording {
            let seconds = self.engine.recorded_seconds();
            if seconds >= audio::engine::RECORD_MAX_SECONDS {
                self.finish_capture();
                changed = true;
            } else if seconds != previous {
                self.recording = RecordingUi::Capturing(seconds);
                changed = true;
            }
        }
        if let RecordingUi::Writing(id) = self.recording
            && let Some(result) = self.engine.poll_recording_write()
        {
            self.status = match result {
                Ok(path) => {
                    self.recording = RecordingUi::Idle;
                    format!("Saved {}", path.display())
                }
                Err(error) => {
                    self.recording = RecordingUi::Pending(id);
                    format!("Could not save recording: {error}. Press SAVE to retry.")
                }
            };
            changed = true;
        }

        changed |= self.poll_import();
        let analysis_changed = !self.ipc_reload_in_flight() && self.poll_analysis(time);
        changed |= analysis_changed;
        if analysis_changed {
            for deck in 0..2 {
                if self.crate_for(deck).query.is_active() {
                    self.sync_crate_query_selection(deck);
                }
            }
            self.rebuild_library_cache();
        }
        changed |= self.poll_relink();
        changed |= !self.ipc_reload_in_flight() && self.poll_art();

        for deck in 0..2 {
            let scan_event =
                self.crate_scan[deck]
                    .as_ref()
                    .and_then(|receiver| match receiver.try_recv() {
                        Ok(result) => Some(result),
                        Err(TryRecvError::Empty) => None,
                        Err(TryRecvError::Disconnected) => {
                            Some(Err("crate scan worker stopped unexpectedly".to_owned()))
                        }
                    });
            if let Some(result) = scan_event {
                self.scanning_root[deck] = None;
                self.crate_scan[deck] = None;
                match result {
                    Ok(scan) => {
                        let crate_name = if deck == 0 { "A" } else { "B" };
                        let folder = scan.folder.clone();
                        let had_tracks = !scan.entries.is_empty();
                        let truncated = scan.truncated;
                        let skipped = scan.skipped;
                        let root_error = scan.root_error.clone();
                        if let Some(error) = root_error {
                            self.status = format!(
                                "Crate {crate_name} scan could not read {}: {error}",
                                folder.display()
                            );
                        } else {
                            self.validate_analysis_cache_under(&folder);
                            if had_tracks {
                                self.library.restore_folder(&folder);
                            }
                            let added = self.crate_for_mut(deck).add_scan(scan);
                            self.save_crate();
                            let mut status = if had_tracks {
                                format!("Crate {crate_name} scan complete: {added} new track(s).")
                            } else {
                                // An explicitly dropped empty folder must not add a dead
                                // `0 TRK` root; explain why the library stayed unchanged.
                                format!(
                                    "Crate {crate_name}: no supported audio in {}; nothing added ({SUPPORTED_AUDIO_LABEL}).",
                                    folder.display()
                                )
                            };
                            if had_tracks && truncated {
                                status.push_str(" Folder is very large; results were capped.");
                            }
                            if skipped > 0 {
                                status.push_str(&format!(
                                    " Skipped {skipped} unreadable entr{}.",
                                    if skipped == 1 { "y" } else { "ies" }
                                ));
                            }
                            self.status = status;
                        }
                    }
                    Err(error) => {
                        self.status = format!(
                            "Crate {} scan failed: {error}",
                            if deck == 0 { "A" } else { "B" }
                        );
                    }
                }
                if let Some(next) = self.begin_next_crate_scan(deck) {
                    self.status = format!(
                        "{} Next: {}",
                        self.status,
                        next.file_name().map_or_else(
                            || next.display().to_string(),
                            |name| { name.to_string_lossy().into_owned() }
                        )
                    );
                }
                self.crate_scanning[deck] =
                    self.crate_scan[deck].is_some() || !self.crate_scan_queue[deck].is_empty();
                changed = true;
            }
        }

        let ended = [
            self.engine.take_deck_ended(0),
            self.engine.take_deck_ended(1),
        ];
        changed |= ended[0] || ended[1];
        for (deck, &deck_ended) in ended.iter().enumerate() {
            if self.autodj.config.auto_enabled
                || matches!(self.autodj.phase, autodj::AutoDjPhase::Transitioning { .. })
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
                        self.status = format!(
                            "Auto-next: no playable imported track follows on {}.",
                            deck_label(deck)
                        );
                    }
                }
                changed = true;
                continue;
            }
            if self.crate_for(deck).entries.is_empty() {
                self.status = format!(
                    "Auto-next: crate {} is empty.",
                    if deck == 0 { "A" } else { "B" }
                );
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

        for deck in 0..2 {
            let loading = self.engine.deck_loading(deck);
            if loading != self.deck_loading[deck] {
                self.deck_loading[deck] = loading;
                changed = true;
            }
            if let Some(error) = self.engine.take_deck_load_error(deck) {
                self.deck_loading[deck] = false;
                self.pending_crate_load[deck] = None;
                self.pending_virtual_load[deck] = None;
                self.pending_analysis_path[deck] = None;
                self.deck_track_paths[deck] = None;
                self.deck_artists[deck].clear();
                self.engine.set_deck_analysis(deck, None);
                self.crate_for_mut(deck).loaded = None;
                self.crate_for_mut(deck).loaded_virtual = None;
                self.status = format!("Could not load that file on {}: {error}", deck_label(deck));
                changed = true;
            }
            let generation = self.engine.deck_load_generation(deck);
            if generation != self.deck_generations[deck] {
                self.deck_generations[deck] = generation;
                self.deck_names[deck] = self.engine.track_deck_name(deck);
                if self.deck_names[deck].eq_ignore_ascii_case("SLKTR demo riddim") {
                    self.deck_artists[deck] = "SLKTR".to_owned();
                } else if self.deck_names[deck].is_empty()
                    || self.deck_names[deck] == "No track loaded"
                {
                    self.deck_artists[deck].clear();
                }
                self.params.set_bool(ParamId::DECK_LOOP_ABS[deck], false);
                self.params.set(ParamId::DECK_LOOP_STARTS[deck], 0.0);
                self.params.set(ParamId::DECK_LOOP_ENDS[deck], 0.0);
                self.deck_durations[deck] = self.engine.duration_deck_seconds(deck);
                self.deck_positions[deck] = self.engine.position_deck_seconds(deck);
                self.live_playhead_seconds[deck]
                    .store(self.deck_positions[deck].to_bits(), Ordering::Relaxed);
                self.last_zoom_position[deck] = self.deck_positions[deck];
                self.live_zoom_wave_rev[deck].bump();
                if let Some((index, path)) = self.pending_crate_load[deck].take() {
                    let resolved = if self
                        .crate_for(deck)
                        .entries
                        .get(index)
                        .is_some_and(|entry| entry.path == path)
                    {
                        Some(index)
                    } else {
                        self.crate_for(deck)
                            .entries
                            .iter()
                            .position(|entry| entry.path == path)
                    };
                    if let Some(index) = resolved {
                        let duration = self.deck_durations[deck];
                        let list = self.crate_for_mut(deck);
                        list.selected = index;
                        list.mark_loaded(index, Some(duration));
                        self.save_crate();
                    }
                }
                if let Some(id) = self.pending_virtual_load[deck].take() {
                    self.crate_for_mut(deck).mark_loaded_virtual(id);
                    self.save_crate();
                }
                // Not while a newer load is under way: the path would be that track's.
                if !self.engine.deck_loading(deck)
                    && let Some(path) = self.deck_track_paths[deck].clone()
                    && self.store_duration(&path, self.deck_durations[deck])
                {
                    self.schedule_library_save();
                    self.rebuild_library_cache();
                }
                if let Some(path) = self.pending_analysis_path[deck].take() {
                    let id = self.deck_load_request_id[deck];
                    if let Err(error) = self.persistence.send(LibraryJob::Loaded(deck, id, path)) {
                        self.status = error;
                    }
                } else if let Some(path) = self.deck_track_paths[deck].as_deref() {
                    self.publish_deck_analysis(deck, path);
                }
                let name = self.deck_names[deck].clone();
                if !name.is_empty() && name != "No track loaded" {
                    self.status = format!(
                        "{} loaded: {} ({})",
                        deck_label(deck),
                        name,
                        format_time(self.deck_durations[deck])
                    );
                }
                changed = true;
            }
        }

        self.engine.drain_retired_pcm();
        if self
            .pending_kit
            .as_ref()
            .is_some_and(|kit| kit.worker.is_finished())
            && let Some(kit) = self.pending_kit.take()
        {
            let loaded = kit
                .worker
                .join()
                .unwrap_or_else(|_| Err("Sample preset worker stopped".into()));
            self.status = match loaded {
                Ok(loaded_kit) => match self.engine.install_sample_bank(loaded_kit.bank) {
                    Ok(()) => {
                        self.sample_kit = loaded_kit.bundled_index;
                        self.custom_sample_kit_name = if loaded_kit.bundled_index.is_some() {
                            None
                        } else {
                            Some(loaded_kit.name.clone())
                        };
                        self.sample_paths = loaded_kit.paths;
                        if let Some(entries) = loaded_kit.pad_params {
                            self.reset_pad_params_to_defaults();
                            for entry in entries {
                                if entry.slot < PAD_COUNT {
                                    self.params
                                        .set(ParamId::SAMPLE_GAIN[entry.slot], entry.gain);
                                    self.params
                                        .set(ParamId::SAMPLE_START[entry.slot], entry.start);
                                    self.params.set(
                                        ParamId::SAMPLE_ECHO_SEND[entry.slot],
                                        entry.echo_send,
                                    );
                                    self.params.set(
                                        ParamId::SAMPLE_REVERB_SEND[entry.slot],
                                        entry.reverb_send,
                                    );
                                    self.params.set(
                                        ParamId::SAMPLE_PLAY_MODE[entry.slot],
                                        if entry.loop_mode { 1.0 } else { 0.0 },
                                    );
                                }
                            }
                        }
                        self.selected_pad = 0;
                        format!("Loaded {} · {PAD_COUNT} pads", loaded_kit.name)
                    }
                    Err(error) => format!("Could not load sample preset: {error}"),
                },
                Err(error) => format!("Could not load sample preset: {error}"),
            };
            changed = true;
        }
        let sample_generation = self.engine.sample_generation();
        let sample_loading = self.engine.sample_loading_slots();
        if sample_generation != self.sample_generation {
            self.sample_generation = sample_generation;
            self.sample_names = self.engine.sample_names();
            self.sample_loading = sample_loading;
            self.selected_pad = self
                .selected_pad
                .min(self.sample_names.len().saturating_sub(1));
            changed = true;
        }
        if sample_loading != self.sample_loading {
            self.sample_loading = sample_loading;
            changed = true;
        }
        let mut sample_messages = Vec::new();
        for completion in self.engine.take_sample_results().into_iter().flatten() {
            let slot = completion.slot;
            if self.pending_sample_load[slot] != Some(completion.request) {
                continue;
            }
            self.pending_sample_load[slot] = None;
            sample_messages.push(match completion.result {
                Ok(name) => {
                    self.sample_kit = None;
                    format!("Sample {:02} loaded: {name}", slot + 1)
                }
                Err(error) => format!("Could not load sample {:02}: {error}", slot + 1),
            });
        }
        if !sample_messages.is_empty() {
            self.status = sample_messages.join("; ");
            changed = true;
        }

        if let Some((failure, selection)) = self.engine.poll_output() {
            self.settings.output_device = selection.device;
            self.settings.phones_output = selection.phones_output;
            if failure.pauses_transport() {
                self.disengage_manual_override();
                self.output_devices = self.engine.output_devices();
            }
            self.phones_output_devices = self.engine.phones_output_devices();
            self.main_ch34_available = self.engine.main_supports_ch34();
            self.output_status = selection.note;
            self.status = failure.message();
            if failure.pauses_transport() {
                self.status
                    .insert_str(0, "OUTPUT LOST / Playback paused — ");
                self.status.push_str("; ");
                self.status.push_str(&self.output_status);
            }
            if let Err(error) = preset::save_settings(&self.settings) {
                self.status
                    .push_str(&format!("; could not save settings: {error}"));
            }
            changed = true;
        }

        let preview_deck0 = live_preview_enabled();
        let lost_inputs = if self.source_override {
            [None, None]
        } else {
            self.engine.poll_live_inputs()
        };
        for (deck, message) in lost_inputs.into_iter().enumerate() {
            let lost = message.is_some();
            if !(preview_deck0 && deck == 0) {
                if let Some(message) = message {
                    self.status = format!("{} {message}; switched to FILE.", deck_label(deck));
                    self.deck_input_status[deck] = message;
                    changed = true;
                } else {
                    changed |= self
                        .engine
                        .refresh_input_status(deck, &mut self.deck_input_status[deck]);
                }
                let live = self.deck_source_live(deck) && !lost;
                let live_on = live && self.deck_live_enabled[deck];
                if !live {
                    if !self.deck_live_enabled[deck] {
                        self.deck_live_enabled[deck] = true;
                        changed = true;
                    }
                    if self.deck_input_muted[deck] {
                        // Leaving LIVE or losing the stream must not leave a stale runtime mute.
                        self.deck_input_muted[deck] = false;
                        self.engine.set_deck_live_muted(deck, false);
                        changed = true;
                    }
                }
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
                    let held =
                        live_input_meter_decay(self.live_input_meter_hold[deck][channel], peak);
                    self.live_input_meter_hold[deck][channel] = held;
                    self.live_input_meters[deck][channel].set(held);
                    let peak_in = if peak.is_finite() {
                        peak.clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let peak_held =
                        decay_meter(self.live_input_peak_hold[deck][channel], peak_in, 0.90)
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
                self.sync_crate_query_selection(deck);
                changed = true;
            }
        }

        let block = self.staged_meters.unwrap_or_else(|| self.engine.meters());
        for (index, value) in block.bands.into_iter().enumerate() {
            self.meter_hold[index] = decay_meter(self.meter_hold[index], value, 0.82);
            self.live_meters[index].set(self.meter_hold[index] * 200.0);
            let level = meter_px(self.meter_hold[index]) / 96.0;
            self.live_band_segments[0][index].update(level, level);
        }
        for (index, value) in block.bands_b.into_iter().enumerate() {
            self.meter_hold_b[index] = decay_meter(self.meter_hold_b[index], value, 0.82);
            self.live_meters_b[index].set(self.meter_hold_b[index] * 200.0);
            let level = meter_px(self.meter_hold_b[index]) / 96.0;
            self.live_band_segments[1][index].update(level, level);
        }
        for (index, value) in block.pads.into_iter().enumerate() {
            self.pad_meter_hold[index] = decay_meter(self.pad_meter_hold[index], value, 0.85);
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
        self.siren_meter_hold = decay_meter(self.siren_meter_hold, block.siren, 0.85);
        self.live_siren.set(self.siren_meter_hold * 180.0);

        self.peak_hold_l = decay_meter(self.peak_hold_l, block.peak_l, 0.82);
        self.peak_hold_r = decay_meter(self.peak_hold_r, block.peak_r, 0.82);
        self.rms_hold_l = decay_meter(self.rms_hold_l, block.rms_l, 0.9);
        self.rms_hold_r = decay_meter(self.rms_hold_r, block.rms_r, 0.9);
        self.live_peak_l.set(meter_px(self.peak_hold_l));
        self.live_peak_r.set(meter_px(self.peak_hold_r));
        self.live_rms_l.set(meter_px(self.rms_hold_l));
        self.live_rms_r.set(meter_px(self.rms_hold_r));
        let master_l = meter_px(self.rms_hold_l) / 96.0;
        let master_r = meter_px(self.rms_hold_r) / 96.0;
        self.live_master_segments[0].update(master_l, meter_px(self.peak_hold_l) / 96.0);
        self.live_master_segments[1].update(master_r, meter_px(self.peak_hold_r) / 96.0);

        self.echo_return_hold = decay_meter(self.echo_return_hold, block.echo_return, 0.82);
        self.reverb_return_hold = decay_meter(self.reverb_return_hold, block.reverb_return, 0.82);
        let echo_level = meter_px(self.echo_return_hold) / 96.0;
        let reverb_level = meter_px(self.reverb_return_hold) / 96.0;
        self.live_echo_return.set(echo_level);
        self.live_reverb_return.set(reverb_level);
        self.live_echo_return_segment.update(echo_level, echo_level);
        self.live_reverb_return_segment
            .update(reverb_level, reverb_level);

        self.gr_hold = decay_meter(self.gr_hold, block.gain_reduction_db, 0.85);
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
            self.deck_positions[deck] = position;
            self.deck_durations[deck] = duration;
            self.live_playhead_seconds[deck].store(position.to_bits(), Ordering::Relaxed);
            if (position - self.last_zoom_position[deck]).abs() > 1.0e-5 {
                self.last_zoom_position[deck] = position;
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

            let playing = self.engine.is_playing_deck(deck);
            changed |= playing != self.deck_playing[deck];
            self.deck_playing[deck] = playing;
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
        // Dispatch only after MIDI, load completions and both audio playheads are current.
        let clock = self.engine.rendered_seconds();
        let audio_elapsed = (clock - self.autodj_clock).max(0.0) as f32;
        self.autodj_clock = clock;
        changed |= self.step_autodj(audio_elapsed, ended);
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

impl State {
    // Native shutdown can end the process before Drop. Run the barrier from
    // Rune's close hook and keep Drop as a fallback without saving twice.
    fn finish_library_save(&mut self) {
        // Release IPC callers before the state they read is moved into the final save.
        self.stop_ipc();
        if self.persistence.finalized || self.crate_load_failed {
            return;
        }
        self.persistence.finalized = true;
        // Finish outstanding validation before moving the final state into the writer.
        if let Some(worker) = self.persistence.worker.take() {
            if worker.jobs.send(LibraryJob::Barrier).is_ok() {
                while let Ok(result) = worker.results.recv() {
                    if matches!(result, LibraryResult::Barrier) {
                        break;
                    }
                    self.apply_library_result(result);
                }
            }
            self.persistence.worker = Some(worker);
        }
        // Move the latest state rather than cloning a large analysis cache on exit.
        let snapshot = Box::new(LibrarySnapshot {
            library: std::mem::take(&mut self.library),
            decks: [
                std::mem::take(&mut self.crate_a),
                std::mem::take(&mut self.crate_b),
            ],
            analysis: std::mem::take(&mut self.analysis_cache),
        });
        let version = self.persistence.revision.wrapping_add(1);
        if let Err(error) = self.persistence.send(LibraryJob::Save(version, snapshot)) {
            eprintln!("slktr library: could not queue final save: {error}");
        }
        if let Some(worker) = self.persistence.worker.take() {
            drop(worker.jobs);
            if let Ok(LibraryResult::Saved(_, Err(error))) = worker.results.recv() {
                eprintln!("slktr library: could not save on exit: {error}");
            }
            if worker.handle.join().is_err() {
                eprintln!("slktr library: final writer stopped unexpectedly");
            }
        }
    }
}

/// The poll hook samples audio and advances meter decay at 30 Hz. Frames themselves are
/// re-armed at display cadence, so the meter loop keeps running without input.
pub(crate) const POLL_HZ: f64 = 30.0;

/// Whether a poll is due at `time`, given the last sampled poll. The first poll always runs.
/// A small tolerance keeps display-frame spacing (two 1/60 s frames) from drifting just under
/// the 1/30 s threshold and silently dropping a sample.
pub(crate) fn poll_due(time: f64, last_poll: f64) -> bool {
    time - last_poll >= 1.0 / POLL_HZ - 1.0e-6
}

/// A peak-hold meter: fall by `decay` toward zero, but never below the current sample.
pub(crate) fn decay_meter(hold: f32, value: f32, decay: f32) -> f32 {
    (hold * decay).max(value)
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

fn crate_sort_description(sort: CrateSort) -> &'static str {
    match sort {
        CrateSort::CrateOrder => "Crate Order",
        CrateSort::BpmAscending => "BPM ascending",
        CrateSort::BpmDescending => "BPM descending",
        CrateSort::KeyCamelot => "Camelot key order",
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

/// A persisted crate row belongs to the previous session; the deck starts on the generated
/// demo, so clear the LOADED marker until this session loads a track.
fn clear_session_crate_markers(crate_a: &mut CrateList, crate_b: &mut CrateList) {
    crate_a.loaded = None;
    crate_b.loaded = None;
}

/// Path set protected from shared analysis-cache pruning.
fn referenced_paths_for_cache(
    crate_a: &CrateList,
    crate_b: &CrateList,
    loaded: &[Option<PathBuf>; 2],
) -> Vec<PathBuf> {
    let mut paths = crate_a.referenced_analysis_paths();
    paths.extend(crate_b.referenced_analysis_paths());
    paths.extend(loaded.iter().flatten().cloned());
    paths
}

/// Prunes shared-cache entries to the reference set and returns `(removed, keep_keys)`.
fn prune_cache_for_references(
    cache: &mut TrackAnalysisCache,
    crate_a: &CrateList,
    crate_b: &CrateList,
    loaded: &[Option<PathBuf>; 2],
) -> (usize, HashSet<String>) {
    let referenced = referenced_paths_for_cache(crate_a, crate_b, loaded);
    let keep = referenced
        .iter()
        .map(|path| path_cache_key(path))
        .collect::<HashSet<_>>();
    let removed = cache.prune_unreferenced(referenced.iter().map(PathBuf::as_path));
    (removed, keep)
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
    import_busy: bool,
    bulk: Option<&BulkAnalysisJob>,
    pending: usize,
    worker_pending: usize,
    worker_busy: bool,
) -> String {
    if import_busy {
        return "IMPORTING…".to_owned();
    }
    if let Some(job) = bulk {
        if !job.collector_done {
            return format!("QUEUED {}", job.total_hint);
        }
        if job.total > 0 {
            return format!("ANALYZING {}/{}", job.completed, job.total);
        }
    }
    if pending == 0 {
        return String::new();
    }
    if worker_busy {
        format!("ANALYZING {worker_pending}/{pending}")
    } else {
        format!("QUEUED {pending}")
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

/// Toggles runtime live-input silence for one deck. FILE decks reject the action so their
/// normal playback mute rules are never confused with live-input silence.
fn toggle_live_mute_state(is_live: bool, muted: &mut bool) -> Result<bool, &'static str> {
    if !is_live {
        return Err("LIVE input only.");
    }
    *muted = !*muted;
    Ok(*muted)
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
pub(crate) fn live_preset_values_text(buf_ms: f32, hpf_hz: f32, width_pct: f32) -> String {
    format!(
        "{:.0} ms · {} · {:.0}%",
        sanitize_live_buf_ms(buf_ms),
        live_hpf_text(hpf_hz),
        sanitize_live_width_pct(width_pct)
    )
}

/// Extracts the active device name from a live input status line. Non-active statuses
/// ("Input off", errors, lost/stopped/no-device states) return None.
pub(crate) fn live_input_identity_from_status(status: &str) -> Option<&str> {
    let mut name = status.strip_prefix("Input: ")?.trim();
    loop {
        if let Some(stripped) = name.strip_suffix(" (shared)") {
            name = stripped;
        } else if let Some(stripped) = name.strip_suffix(" (fallback)") {
            name = stripped;
        } else {
            break;
        }
    }
    (!name.is_empty()).then_some(name)
}

/// Index of the preset slot matching the current live values, if any.
fn live_preset_match(
    presets: &[LiveInputPreset; 4],
    buf_ms: f32,
    hpf_hz: f32,
    width_pct: f32,
) -> Option<usize> {
    presets.iter().position(|preset| {
        (buf_ms - preset.buf_ms).abs() <= LIVE_PRESET_MATCH_EPSILON
            && (hpf_hz - preset.hpf_hz).abs() <= LIVE_PRESET_MATCH_EPSILON
            && (width_pct - preset.width_pct).abs() <= LIVE_PRESET_MATCH_EPSILON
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
    current: (f32, f32, f32),
) -> Option<LivePresetPress> {
    let preset = presets.get_mut(slot)?;
    if *save_armed {
        let (buf_ms, hpf_hz, width_pct) = current;
        preset.buf_ms = sanitize_live_buf_ms(buf_ms);
        preset.hpf_hz = sanitize_live_hpf_hz(hpf_hz);
        preset.width_pct = sanitize_live_width_pct(width_pct);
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
    active: Option<usize>,
) -> bool {
    active.is_some() || !live_knobs_are_flat(gain_db, buf_ms, hpf_hz, width_pct)
}

/// Pure RESET transition: restores flat knob defaults and clears the active preset selection.
/// Returns `None` when RESET is already disabled.
#[allow(clippy::type_complexity)]
fn reset_live_controls_state(
    gain_db: f32,
    buf_ms: f32,
    hpf_hz: f32,
    width_pct: f32,
    active: Option<usize>,
) -> Option<(f32, f32, f32, f32, Option<usize>)> {
    live_reset_available_state(gain_db, buf_ms, hpf_hz, width_pct, active).then_some((
        LIVE_FLAT_GAIN_DB,
        LIVE_FLAT_BUF_MS,
        LIVE_FLAT_HPF_HZ,
        LIVE_FLAT_WIDTH_PCT,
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
fn live_input_meter_decay(hold: f32, peak: f32) -> f32 {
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
    decay_meter(hold, peak, 0.82).clamp(0.0, 1.0)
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
    live: bool,
    stream: Option<(u32, u16)>,
    buffer_ms: f32,
    width_pct: f32,
) -> String {
    if !live {
        return "—".to_owned();
    }
    let Some((sample_rate, channels)) = stream else {
        return "NO INPUT".to_owned();
    };
    let mode = if channels <= 1 || width_pct <= 0.0 {
        "MONO"
    } else {
        "STEREO"
    };
    let mut text = format!("{} kHz · {mode}", format_khz(sample_rate));
    if buffer_ms.is_finite() && buffer_ms > 0.0 {
        text.push_str(&format!(" · {:.0} ms", buffer_ms));
    }
    text
}

/// Applies the parameter and mute part of Global Stop. Returns the next runtime mute flags:
/// live decks become muted; FILE decks keep whatever flag they already had.
fn global_stop_params_and_mutes(
    params: &ParamStore,
    live: [bool; 2],
    muted: [bool; 2],
) -> [bool; 2] {
    params.set_bool(ParamId::SIREN_TRIGGER, false);
    params.set_bool(ParamId::SIREN_LATCH, false);
    params.set_bool(ParamId::ECHO_PUNCH, false);
    params.set_bool(ParamId::REVERB_PUNCH, false);
    [muted[0] || live[0], muted[1] || live[1]]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseRecordingState {
    Idle,
    Capturing,
    Unsaved,
}

impl CloseRecordingState {
    fn from_ui(recording: &RecordingUi) -> Self {
        match recording {
            RecordingUi::Idle => Self::Idle,
            RecordingUi::Capturing(_) => Self::Capturing,
            RecordingUi::Pending(_) | RecordingUi::ChoosingPath(_) | RecordingUi::Writing(_) => {
                Self::Unsaved
            }
        }
    }
}

/// Lists what would be interrupted by closing. Recording wording is explicit: an active
/// capture is stopped; a finished/pending/writing take is unsaved and would be lost.
fn close_activity_reasons_for(
    playing: [bool; 2],
    live: [bool; 2],
    looping_pads: bool,
    recording: CloseRecordingState,
) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    if playing[0] {
        reasons.push("Deck A is playing.");
    }
    if playing[1] {
        reasons.push("Deck B is playing.");
    }
    if live[0] {
        reasons.push("Deck A live input is active.");
    }
    if live[1] {
        reasons.push("Deck B live input is active.");
    }
    if looping_pads {
        reasons.push("Sampler loops are playing.");
    }
    match recording {
        CloseRecordingState::Idle => {}
        CloseRecordingState::Capturing => {
            reasons.push("A recording is actively capturing and will be stopped.");
        }
        CloseRecordingState::Unsaved => {
            reasons.push("A recording is unsaved and will be lost.");
        }
    }
    reasons
}

/// Clean status line or interrupted-activity lines for the custom exit confirm modal.
pub(crate) fn exit_confirm_detail(reasons: &[&'static str]) -> String {
    if reasons.is_empty() {
        EXIT_CONFIRM_CLEAN.to_owned()
    } else {
        reasons.join("\n")
    }
}

/// Whether a key event is the modified Global Stop chord. Plain Backspace/Delete must not
/// trigger panic, and Ctrl/Cmd/Alt combinations belong to other shortcuts.
fn global_stop_shortcut(event: &KeyEvent) -> bool {
    matches!(&event.key, Key::Backspace)
        && event.mods.shift
        && !event.mods.ctrl
        && !event.mods.cmd
        && !event.mods.alt
        && !event.mods.logo
}

#[cfg(any(debug_assertions, test))]
fn restore_dev_preset(params: &ParamStore, preset: &SoundPreset) -> Result<(), String> {
    preset.apply_full(params)
}

fn action_label(action: MidiAction) -> &'static str {
    match action {
        MidiAction::DeckARewind => "Deck A rewind",
        MidiAction::DeckBRewind => "Deck B rewind",
        MidiAction::PlayPause => "Play / pause",
        MidiAction::DeckPlayPause(0) => "Deck A play / pause",
        MidiAction::DeckPlayPause(_) => "Deck B play / pause",
        MidiAction::DeckCue(0) => "Deck A cue",
        MidiAction::DeckCue(_) => "Deck B cue",
        MidiAction::ToggleRecord => "Record",
        MidiAction::TapTempo => "Tap tempo",
        MidiAction::TriggerPad(_) => "Sample pad",
        MidiAction::CycleFilterMode => "Filter mode",
        MidiAction::CratePrev => "Crate previous",
        MidiAction::CrateNext => "Crate next",
        MidiAction::CrateLoadSelected => "Load crate selection",
        MidiAction::CrateToggle => "Crate toggle",
        MidiAction::GlobalStop => "Global stop / panic",
        MidiAction::DeckFxHold(0) => "Deck A FX hold",
        MidiAction::DeckFxHold(_) => "Deck B FX hold",
        MidiAction::HotCue { deck: 0, slot: 0 } => "Deck A hot cue 1",
        MidiAction::HotCue { deck: 0, slot: 1 } => "Deck A hot cue 2",
        MidiAction::HotCue { deck: 0, slot: 2 } => "Deck A hot cue 3",
        MidiAction::HotCue { deck: 0, slot: 3 } => "Deck A hot cue 4",
        MidiAction::HotCue { deck: 1, slot: 0 } => "Deck B hot cue 1",
        MidiAction::HotCue { deck: 1, slot: 1 } => "Deck B hot cue 2",
        MidiAction::HotCue { deck: 1, slot: 2 } => "Deck B hot cue 3",
        MidiAction::HotCue { deck: 1, slot: 3 } => "Deck B hot cue 4",
        MidiAction::HotCue { .. } => "Hot cue",
    }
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
    if let Ok(theme) = std::env::var("SLKTR_THEME") {
        settings.theme = match theme.to_ascii_lowercase().as_str() {
            "matte" => Theme::Matte,
            "rasta" | "pitch_black" => Theme::Rasta,
            "preamp" => Theme::Preamp,
            "vintage" | "vintage_rasta" | "roots" => Theme::VintageRasta,
            _ => settings.theme,
        };
    }
    settings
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
            Ok((bank, paths)) => match state.engine.install_sample_bank(bank) {
                Ok(()) => {
                    state.sample_kit = Some(index);
                    state.custom_sample_kit_name = None;
                    state.sample_paths = paths;
                    state.sample_generation = state.engine.sample_generation();
                    state.sample_names = state.engine.sample_names();
                    state.selected_pad = 0;
                    state.status = format!("Loaded {label} · {PAD_COUNT} pads");
                }
                Err(error) => state.status = format!("Could not load sample preset: {error}"),
            },
            Err(error) => state.status = format!("Could not load sample preset: {error}"),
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

fn on_key_capture(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if state.smart_crate_modal.is_some() || state.track_tag_modal.is_some() {
        if matches!(&event.key, Key::Escape) {
            state.close_any_editor_modal();
            tx.blur();
            return true;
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
    if let Some(modal) = state.pending_modal.clone() {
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
                }
                return true;
            }
            Key::Tab | Key::Enter => return false,
            Key::Text(t) if t == " " => return false,
            _ => return true,
        }
    }
    if state.header_popover != HeaderPopover::None && matches!(event.key, Key::Escape) {
        state.close_header_popover();
        return true;
    }
    if matches!(event.key, Key::Function(11))
        && !event.mods.ctrl
        && !event.mods.cmd
        && !event.mods.alt
        && !tx.key_repeat()
    {
        tx.toggle_full_screen();
        state.hamburger_open = false;
        return true;
    }
    if state.library_visible
        && !tx.key_repeat()
        && (matches!(event.key, Key::Command('f'))
            || matches!(&event.key, Key::Text(t) if t.eq_ignore_ascii_case("f") && (event.mods.ctrl || event.mods.cmd)))
    {
        tx.focus("library-search-input", true);
        return true;
    }
    if event.mods.ctrl || event.mods.cmd || event.mods.alt {
        return false;
    }
    if state.dropdowns.dismiss_on_escape(&event.key) {
        return true;
    }
    if matches!(event.key, Key::Escape) && state.library_menu.take().is_some() {
        return true;
    }
    if state.library_creating_crate {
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
    if let Key::Function(key) = event.key
        && !tx.key_repeat()
        && !event.mods.shift
    {
        match key {
            1 => state.toggle_fx_console(),
            2 => state.toggle_sampler_panel(),
            3 => {
                let deck = if state.settings.layout == LayoutMode::SingleDeck {
                    state.visible_single_deck
                } else {
                    0
                };
                state.deck_next_press(deck);
            }
            4 if state.settings.layout == LayoutMode::DualDeck => state.deck_next_press(1),
            5 => state.trigger_autodj_next(),
            6 => state.toggle_midi_learn(),
            7 => state.toggle_dropdown(DropdownId::SoundPreset),
            8 if state.library_visible => ui::actions::choose_crate_folder(tx),
            9 if state.library_visible => ui::actions::import_crate(tx),
            10 if state.library_visible => state.toggle_analysis(),
            12 if state.library_visible => state.toggle_queue_panel(),
            _ => return false,
        }
        return true;
    }
    match &event.key {
        Key::Tab => {
            state.toggle_dj_library();
            true
        }
        Key::Up | Key::Down if state.library_visible => {
            state.crate_step(if matches!(event.key, Key::Up) { -1 } else { 1 }, tx);
            true
        }
        Key::Enter if state.library_visible && !tx.key_repeat() => {
            state.load_crate_selected();
            true
        }
        Key::Escape if state.hamburger_open => {
            state.close_hamburger();
            true
        }
        Key::Escape if state.sampler_drawer => {
            state.sampler_drawer = false;
            true
        }
        _ => false,
    }
}

fn on_key(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if state.smart_crate_modal.is_some() || state.track_tag_modal.is_some() {
        if matches!(&event.key, Key::Escape) {
            state.close_any_editor_modal();
            tx.blur();
            return true;
        }
        return false;
    }
    if tx.text_focused() {
        return false;
    }
    let arrow_key = matches!(event.key, Key::Left | Key::Right);
    if (event.mods.ctrl || event.mods.cmd || event.mods.alt) && !arrow_key {
        return false;
    }
    match &event.key {
        Key::Escape => {
            if state.learn.active() {
                state.toggle_midi_learn();
                true
            } else if state.pad_edit_mode {
                state.toggle_pad_edit_mode();
                true
            } else {
                false
            }
        }
        Key::Backspace | Key::Delete => {
            if state.learn.active() {
                // MIDI learn keeps plain/Shift Backspace for clearing the armed mapping.
                state.clear_armed_mapping();
                true
            } else if global_stop_shortcut(event) {
                state.request_stop();
                true
            } else {
                false
            }
        }
        Key::Text(text) if text == " " => {
            let deck = if state.settings.layout == LayoutMode::SingleDeck {
                state.visible_single_deck
            } else {
                0
            };
            state.toggle_play(deck);
            true
        }
        Key::Text(text) if matches!(text.as_str(), "1" | "2" | "3" | "4") => {
            let index = text.parse::<usize>().unwrap_or(1) - 1;
            let deck = if state.settings.layout == LayoutMode::SingleDeck {
                state.visible_single_deck
            } else {
                0
            };
            state.toggle_band_kill(deck, index);
            true
        }
        Key::Text(text) if matches!(text.as_str(), "5" | "6" | "7" | "8") => {
            if state.settings.layout == LayoutMode::SingleDeck {
                state.status = "Deck B band kills are hidden in 1-Deck mode.".into();
            } else {
                let index = text.parse::<usize>().unwrap_or(5) - 5;
                state.toggle_band_kill(1, index);
            }
            true
        }
        Key::Text(text) if text == "\\" => {
            state.toggle_layout();
            true
        }
        Key::Text(text) if text == "/" => {
            state.cycle_theme();
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("s") => {
            state.siren_press();
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("m") => {
            state.toggle_recording(tx);
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("b") => {
            state.tap_tempo();
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("k") => {
            state.toggle_play(1);
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("p") => {
            state.trigger_backspin(if event.mods.shift { 1 } else { 0 });
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("l") => {
            if event.mods.shift {
                state.toggle_loop_ab(0);
            } else {
                state.toggle_deck_loop(0);
            }
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("o") => {
            if event.mods.shift {
                state.toggle_loop_ab(1);
            } else {
                state.toggle_deck_loop(1);
            }
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("a") => {
            state.set_cue(0);
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("g") => {
            state.jump_to_cue(0);
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("h") => {
            state.set_cue(1);
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("j") => {
            state.jump_to_cue(1);
            true
        }
        Key::Text(text) if text == "[" => {
            state.set_nudge(0, -1, true);
            true
        }
        Key::Text(text) if text == "]" => {
            state.set_nudge(0, 1, true);
            true
        }
        Key::Text(text) if text == "-" => {
            state.set_nudge(1, -1, true);
            true
        }
        Key::Text(text) if text == "=" => {
            state.set_nudge(1, 1, true);
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("d") => {
            state.set_punch(ParamId::ECHO_PUNCH, true);
            true
        }
        Key::Text(text) if text.eq_ignore_ascii_case("f") => {
            state.set_punch(ParamId::REVERB_PUNCH, true);
            true
        }
        Key::Text(text) if text.len() == 1 => {
            let character = text.chars().next().unwrap_or(' ').to_ascii_lowercase();
            if let Some(slot) = "qwertyui".find(character) {
                state.trigger_sample(slot + if event.mods.shift { PAD_COUNT / 2 } else { 0 });
                true
            } else if let Some(index) = "zxcv".find(character) {
                let deck = if state.settings.layout == LayoutMode::SingleDeck {
                    state.visible_single_deck.min(1)
                } else if event.mods.shift {
                    1
                } else {
                    0
                };
                state.held_momentary_kills[index] = Some(deck);
                state.set_band_momentary_kill(deck, index, true);
                true
            } else {
                false
            }
        }
        Key::Left if event.mods.alt => {
            state.instant_double(1);
            true
        }
        Key::Right if event.mods.alt => {
            state.instant_double(0);
            true
        }
        Key::Left if event.mods.ctrl || event.mods.cmd => {
            let deck = if event.mods.shift { 1 } else { 0 };
            let beats = state.beat_jump_size[deck];
            state.beat_jump(deck, -beats);
            true
        }
        Key::Right if event.mods.ctrl || event.mods.cmd => {
            let deck = if event.mods.shift { 1 } else { 0 };
            let beats = state.beat_jump_size[deck];
            state.beat_jump(deck, beats);
            true
        }
        Key::Left => {
            let deck = if event.mods.shift { 1 } else { 0 };
            state.seek_relative(deck, -5.0);
            true
        }
        Key::Right => {
            let deck = if event.mods.shift { 1 } else { 0 };
            state.seek_relative(deck, 5.0);
            true
        }
        _ => false,
    }
}

fn on_key_up(state: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if state.pending_modal.is_some() {
        for index in 0..4 {
            if let Some(deck) = state.held_momentary_kills[index].take() {
                state.set_band_momentary_kill(deck, index, false);
            }
        }
        return true;
    }
    if event.mods.ctrl || event.mods.cmd || event.mods.alt || tx.text_focused() {
        return false;
    }
    if let Key::Text(text) = &event.key
        && text.len() == 1
    {
        let character = text.chars().next().unwrap_or(' ').to_ascii_lowercase();
        if let Some(index) = "zxcv".find(character) {
            let deck = state.held_momentary_kills[index]
                .take()
                .unwrap_or(if event.mods.shift { 1 } else { 0 });
            state.set_band_momentary_kill(deck, index, false);
            return true;
        }
        if character == 's' {
            state.siren_release();
            return true;
        }
        if character == 'd' {
            state.set_punch(ParamId::ECHO_PUNCH, false);
            return true;
        }
        if character == 'f' {
            state.set_punch(ParamId::REVERB_PUNCH, false);
            return true;
        }
        match character {
            '[' => {
                state.set_nudge(0, -1, false);
                return true;
            }
            ']' => {
                state.set_nudge(0, 1, false);
                return true;
            }
            '-' => {
                state.set_nudge(1, -1, false);
                return true;
            }
            '=' => {
                state.set_nudge(1, 1, false);
                return true;
            }
            _ => {}
        }
    }
    false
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
        state.pending_modal = Some(PendingModal::Exit);
    }
    response
}

fn on_quit_request(state: &mut State, _tx: &mut Tx) -> QuitResponse {
    let mut show = state.show_exit_confirm();
    let response = quit_request_response(state.exit_confirmed, &mut show);
    if show {
        state.pending_modal = Some(PendingModal::Exit);
    }
    response
}

const MIN_WINDOW_SIZE: (f32, f32) = (1360.0, 720.0);

fn main() {
    #[cfg(windows)]
    rune::set_app_icon_resource(1); // winres's application icon in build.rs
    #[cfg(not(windows))]
    if let Err(error) =
        rune::set_app_icon(include_bytes!("../../../assets/slktr-icon.png").as_slice())
    {
        eprintln!("Could not load the SLKTR app icon: {error}");
    }

    let spec = AppSpec::<State> {
        fonts: &[include_bytes!(
            "../../../assets/fonts/OpenMono-CondensedBlack.ttf"
        )],
        scenes: &[("killed", |state| {
            state.params.set_bool(ParamId::BAND_KILL[1], true);
            state.status = "Bass cut. This is the space where a dub lives.".into();
        })],
        poll: Some(State::poll),
        on_key: Some(on_key),
        min_size: Some(MIN_WINDOW_SIZE),
        ..AppSpec::new("SLKTR", (1_600.0, 960.0), State::new, view::view)
    };
    let app = rune::App::new(spec)
        .window_options(rune::WindowOptions::default().borderless(true))
        .on_key_capture(on_key_capture)
        .on_key_up_capture(on_key_up)
        .on_modifiers(|state: &mut State, mods: rune::Mods, _| {
            state.shift_held = mods.shift;
        })
        .on_close_request(on_close_request)
        .on_close(|state, _| state.finish_library_save())
        .on_quit_request(on_quit_request);
    #[cfg(debug_assertions)]
    let app = app.dev_state(State::save_dev_state, State::restore_dev_state);
    let handle = app.handle();
    ipc_host::set_waker(move || handle.wake());
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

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
            analysis_progressed |= state.poll_analysis(0.);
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
                analysis_progressed |= state.poll_analysis(0.);
                std::thread::sleep(Duration::from_millis(2));
            }
            for (deck, generation) in generations.into_iter().enumerate() {
                assert_eq!(state.engine.take_deck_load_error(deck), None);
                assert!(state.engine.deck_load_generation(deck) > generation);
            }
        }
        assert!(state.library_visible && state.library_menu.is_none());
        while state.analysis_progress().active && state.analysis_progress().done == 0 {
            assert!(Instant::now() < deadline);
            analysis_progressed |= state.poll_analysis(0.);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            state.analysis_progress().done > 0 || analysis_progressed,
            "bulk analysis neither reported progress nor completed (status: {})",
            state.status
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
        assert!(state.persistence.pending.is_some());
        state.persistence.pending = Some(std::time::Instant::now() - Duration::from_secs(1));
        state.poll_library_io();
        while state.persistence.writing.is_some() {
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
    fn library_edits_share_one_snapshot_deadline() {
        let mut io = LibraryIo::default();
        io.schedule();
        let deadline = io.pending;
        for _ in 0..100 {
            io.schedule();
        }
        assert_eq!(io.pending, deadline);
        assert_eq!(io.revision, 101);
        assert!(io.worker.is_none());
    }

    #[test]
    fn closing_library_queue_flushes_latest_version() {
        let file =
            std::env::temp_dir().join(format!("slktr-library-flush-{}.db", std::process::id()));
        let (db, baseline) = open_library(Some(file.clone())).unwrap();
        let worker = LibraryWorker::start(Some(LibraryStore { db, baseline })).unwrap();
        for version in [1, 17] {
            let mut library = library::LibraryState::new();
            library
                .prepare
                .push(PathBuf::from(format!("{version}.wav")));
            let snapshot = LibrarySnapshot {
                library,
                ..Default::default()
            };
            worker
                .jobs
                .send(LibraryJob::Save(version, Box::new(snapshot)))
                .unwrap();
        }
        drop(worker.jobs);
        worker.handle.join().unwrap();
        for expected in [1, 17] {
            assert!(
                matches!(worker.results.recv(),Ok(LibraryResult::Saved(version,Ok(()))) if version == expected)
            );
        }
        let library = LibraryDb::open(&file).unwrap().load().unwrap().library;
        for suffix in ["", "-wal", "-shm"] {
            let mut name = file.clone().into_os_string();
            name.push(suffix);
            let _ = std::fs::remove_file(name);
        }
        assert_eq!(library.prepare, [PathBuf::from("17.wav")]);
    }

    #[test]
    fn validation_finishes_before_shutdown_barrier() {
        let worker = LibraryWorker::start(None).unwrap();
        let path = PathBuf::from("Cargo.toml");
        let expected = FileFingerprint::from_path(&path).unwrap();
        let missing = PathBuf::from("target/nonexistent-validation-test-track.flac");
        worker
            .jobs
            .send(LibraryJob::Validate(vec![
                (path, expected),
                (missing.clone(), expected),
            ]))
            .unwrap();
        worker.jobs.send(LibraryJob::Barrier).unwrap();
        let LibraryResult::Invalid(invalid) = worker.results.recv().unwrap() else {
            panic!()
        };
        assert_eq!(invalid, vec![(missing, expected)]);
        assert!(matches!(worker.results.recv(), Ok(LibraryResult::Barrier)));
        drop(worker.jobs);
        worker.handle.join().unwrap();
    }

    #[test]
    fn loading_a_tagged_unanalyzed_track_keeps_its_tags_and_queues_analysis() {
        let mut state = State::new();
        let path = PathBuf::from("Cargo.toml");
        let fingerprint = FileFingerprint::from_path(&path).unwrap();
        state.save_track_tags(
            path.clone(),
            String::new(),
            "Steppa".into(),
            vec!["dub".into()],
        );
        state.deck_load_request_id[0] = 7;
        state.deck_track_paths[0] = Some(path.clone());
        state.analysis_cache_dirty = false;
        assert!(state.apply_library_result(LibraryResult::Loaded(
            0,
            7,
            path.clone(),
            Some(fingerprint)
        )));
        let kept = state.analysis_cache.get(&path).unwrap();
        assert_eq!(kept.riddim.as_deref(), Some("Steppa"));
        assert_eq!(kept.tags, ["dub"]);
        // A tags-only entry is not stale, so loading it must not mark the cache dirty.
        assert!(!state.analysis_cache_dirty);
        assert!(state.analysis_seen.contains_key(&path_cache_key(&path)));
    }

    #[test]
    fn meter_poll_and_decay_advance_without_pointer_events() {
        // 120 display frames at 60 Hz = 2 s. Without any pointer/key input, the poll throttle
        // still samples at 30 Hz, so meter holds decay on their own.
        let mut last_poll = -1.0;
        let mut hold = 1.0_f32;
        let mut polls = 0_u32;
        let mut decayed = 0_u32;
        for frame in 0..120 {
            let now = frame as f64 / 60.0;
            if !poll_due(now, last_poll) {
                continue;
            }
            last_poll = now;
            polls += 1;
            let next = decay_meter(hold, 0.0, 0.82);
            if next < hold {
                decayed += 1;
            }
            hold = next;
        }
        assert!(
            polls >= 55,
            "expected a continuous ~30 Hz poll, got {polls} samples"
        );
        assert!(decayed >= 55, "meter hold should decay every poll");
        assert!(hold < 1.0e-4, "meter hold should reach silence: {hold}");

        // The 30 Hz throttle boundary is exact and never permanently stops being due.
        let mut last = -1.0;
        assert!(poll_due(0.0, last), "first poll must be due");
        last = 0.0;
        assert!(!poll_due(0.010, last), "10 ms after a poll is too early");
        assert!(!poll_due(0.033, last), "33 ms after a poll is too early");
        assert!(poll_due(0.034, last), "34 ms after a poll must be due");
        assert!(poll_due(1.0, last), "a stale poll must still become due");

        // A new higher input jumps the hold to the peak; without input the peak decays.
        let held = decay_meter(0.1, 0.8, 0.82);
        assert!(
            (held - 0.8).abs() < f32::EPSILON,
            "new peak should snap the hold to 0.8, got {held}"
        );
        let fallen = decay_meter(0.8, 0.0, 0.82);
        assert!(
            (fallen - 0.8 * 0.82).abs() < f32::EPSILON,
            "held peak should decay by 0.82, got {fallen}"
        );
    }

    #[test]
    fn auto_crossfade_ramp_is_smooth_reaches_ends_and_yields_to_manual_writes() {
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
        ramp.start(1.0);
        let mut value = -1.0;
        let mut ticks = 0;
        while let Some(next) = ramp.update(value, 1.0 / 30.0) {
            assert!(
                next > value,
                "ramp should advance toward B: {value} -> {next} (tick {ticks})"
            );
            assert!(next - value <= 0.2, "ramp should be a smooth step");
            value = next;
            ticks += 1;
            assert!(ticks < 100, "ramp should finish");
        }
        assert_eq!(value, 1.0, "ramp should park exactly on Deck B");
        assert_eq!(ramp.target(), None);
        assert!((40..=50).contains(&ticks), "1.5 s at 30 Hz, got {ticks}");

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

    #[test]
    fn worker_merge_preserves_manual_grid_downbeat_and_hot_cues_but_fills_missing_metadata() {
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

    #[test]
    fn cache_pruning_keeps_other_crate_virtual_and_loaded_tracks() {
        let fingerprint = FileFingerprint {
            size: 1,
            modified_unix_ms: None,
        };
        let local_a = PathBuf::from("C:/Music/local-a.wav");
        let virtual_path = PathBuf::from("C:/Music/virtual.wav");
        let local_b = PathBuf::from("C:/Music/local-b.wav");
        let loaded = PathBuf::from("C:/Music/currently-loaded.wav");
        let orphan = PathBuf::from("C:/Music/orphan.wav");

        let mut crate_a = CrateList::new();
        crate_a
            .entries
            .push(CrateEntry::from_path(local_a.clone()).unwrap());
        let mut playlist = ImportedPlaylist::new("Set");
        let mut track = ImportedTrack::new(virtual_path.clone());
        track.missing = true;
        playlist.tracks.push(track);
        let mut imported = ImportedCrate::new("Import", ImportSource::M3u);
        imported.playlists.push(playlist);
        crate_a.add_imported_crate(imported);
        let mut crate_b = CrateList::new();
        crate_b
            .entries
            .push(CrateEntry::from_path(local_b.clone()).unwrap());

        let mut cache = TrackAnalysisCache::new();
        for path in [&local_a, &virtual_path, &local_b, &loaded, &orphan] {
            cache.insert(path.clone(), fingerprint, TrackAnalysis::new(fingerprint));
        }

        // Clearing Deck A's crate removes its local and virtual references; Deck B and the
        // currently loaded track stay protected.
        crate_a.clear();
        let loaded_slots = [Some(loaded.clone()), None];
        let (removed, keep) =
            prune_cache_for_references(&mut cache, &crate_a, &crate_b, &loaded_slots);
        assert_eq!(removed, 3);
        assert!(cache.get(&local_a).is_none());
        assert!(cache.get(&virtual_path).is_none());
        assert!(cache.get(&orphan).is_none());
        assert!(cache.get(&local_b).is_some());
        assert!(cache.get(&loaded).is_some());
        assert!(!keep.contains(&path_cache_key(&orphan)));
    }

    #[test]
    fn bulk_analysis_status_and_candidate_filter() {
        let mut job = BulkAnalysisJob {
            deck: 0,
            receiver: None,
            total_hint: 7,
            total: 0,
            completed: 0,
            collector_done: false,
        };
        assert_eq!(
            format_analysis_status(false, Some(&job), 0, 0, false),
            "QUEUED 7"
        );
        job.collector_done = true;
        job.total = 5;
        job.completed = 2;
        assert_eq!(
            format_analysis_status(false, Some(&job), 3, 1, true),
            "ANALYZING 2/5"
        );
        assert_eq!(
            format_analysis_status(true, Some(&job), 3, 1, true),
            "IMPORTING…"
        );
        assert_eq!(
            format_analysis_status(false, None, 3, 1, true),
            "ANALYZING 1/3"
        );
        assert_eq!(format_analysis_status(false, None, 3, 0, false), "QUEUED 3");
        assert_eq!(format_analysis_status(false, None, 0, 0, false), "");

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

    #[test]
    fn file_controls_available_keeps_file_mode_cues_enabled_and_gates_only_live_or_missing() {
        assert!(file_controls_available(false, false, 180.0, true));
        assert!(!file_controls_available(true, false, 180.0, true));
        assert!(!file_controls_available(false, true, 180.0, true));
        assert!(!file_controls_available(false, false, 0.0, true));
        assert!(!file_controls_available(false, false, 180.0, false));
    }

    #[test]
    fn global_stop_clears_runaway_fx_and_mutes_only_live_decks() {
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

        // Only the LIVE deck is muted; the FILE deck stays untouched.
        let muted = global_stop_params_and_mutes(&store, [false, true], [false, false]);
        assert_eq!(muted, [false, true]);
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

        // Idempotent: a second Global Stop keeps the same mute mask and leaves everything off.
        let again = global_stop_params_and_mutes(&store, [false, true], muted);
        assert_eq!(again, [false, true]);
        for id in [
            ParamId::SIREN_TRIGGER,
            ParamId::SIREN_LATCH,
            ParamId::ECHO_PUNCH,
            ParamId::REVERB_PUNCH,
        ] {
            assert!(!store.get_bool(id));
        }
        assert_eq!(store.get(ParamId::CROSSFADER), 0.25);

        // With no LIVE decks, Global Stop never mutes a FILE deck.
        assert_eq!(
            global_stop_params_and_mutes(&store, [false, false], [false, false]),
            [false, false]
        );
    }

    #[test]
    fn close_guard_is_quiet_when_idle_and_lists_every_active_source() {
        let idle =
            close_activity_reasons_for([false; 2], [false; 2], false, CloseRecordingState::Idle);
        assert!(idle.is_empty());
        assert_eq!(exit_confirm_detail(&idle), EXIT_CONFIRM_CLEAN);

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
            let reasons = close_activity_reasons_for(playing, live, loops, recording);
            assert_eq!(reasons, vec![expected]);
            let detail = exit_confirm_detail(&reasons);
            assert_eq!(detail, expected);
            assert_ne!(detail, EXIT_CONFIRM_CLEAN);
        }

        // Recording wording is explicit and distinct between active capture and unsaved take.
        let capturing = close_activity_reasons_for(
            [false; 2],
            [false; 2],
            false,
            CloseRecordingState::Capturing,
        );
        assert_eq!(capturing.len(), 1);
        assert!(capturing[0].contains("actively capturing"));
        assert!(capturing[0].contains("will be stopped"));
        assert!(!capturing[0].contains("unsaved"));
        let unsaved =
            close_activity_reasons_for([false; 2], [false; 2], false, CloseRecordingState::Unsaved);
        assert_eq!(unsaved.len(), 1);
        assert!(unsaved[0].contains("unsaved"));
        assert!(unsaved[0].contains("will be lost"));
        assert!(!unsaved[0].contains("capturing"));

        // Every non-idle recording UI state maps to the right warning class.
        assert_eq!(
            CloseRecordingState::from_ui(&RecordingUi::Idle),
            CloseRecordingState::Idle
        );
        assert_eq!(
            CloseRecordingState::from_ui(&RecordingUi::Capturing(7)),
            CloseRecordingState::Capturing
        );
        for ui in [
            RecordingUi::Pending(1),
            RecordingUi::ChoosingPath(2),
            RecordingUi::Writing(3),
        ] {
            let state = CloseRecordingState::from_ui(&ui);
            assert_eq!(state, CloseRecordingState::Unsaved);
            let reasons = close_activity_reasons_for([false; 2], [false; 2], false, state);
            assert_eq!(reasons, vec!["A recording is unsaved and will be lost."]);
        }

        // Combined: every active reason appears in one dialog body.
        let combined = close_activity_reasons_for(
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
            "A recording is actively capturing and will be stopped.",
        ] {
            assert!(
                combined.contains(&expected),
                "missing {expected}: {combined:?}"
            );
        }
        let detail = exit_confirm_detail(&combined);
        assert_eq!(detail.lines().count(), 6);
        assert!(detail.contains("actively capturing"));
        assert_eq!(EXIT_CONFIRM_TITLE, "EXIT SLKTR?");
        assert_eq!(EXIT_CONFIRM_CLEAN, "Close SLKTR and stop the audio engine?");
    }

    #[test]
    fn close_and_quit_requests_defer_to_exit_modal_until_confirmed() {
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

    #[test]
    fn live_input_toggle_requires_live_source_and_reset_zeroes_health() {
        let mut muted = false;
        assert_eq!(
            toggle_live_mute_state(false, &mut muted),
            Err("LIVE input only.")
        );
        assert!(!muted, "FILE decks must not flip the runtime mute flag");

        assert_eq!(toggle_live_mute_state(true, &mut muted), Ok(true));
        assert!(muted);
        assert_eq!(toggle_live_mute_state(true, &mut muted), Ok(false));
        assert!(!muted);

        let mut underruns = 7;
        let mut overruns = 3;
        let mut clip = true;
        reset_live_input_counters(&mut underruns, &mut overruns, &mut clip);
        assert_eq!((underruns, overruns, clip), (0, 0, false));
    }

    #[test]
    fn live_input_identity_strips_shared_fallback_and_hides_inactive_statuses() {
        assert_eq!(
            live_input_identity_from_status("Input: CABLE-B Output (VB-Audio Cable B)"),
            Some("CABLE-B Output (VB-Audio Cable B)")
        );
        assert_eq!(
            live_input_identity_from_status("Input: Mic (shared)"),
            Some("Mic")
        );
        assert_eq!(
            live_input_identity_from_status("Input: Mic (fallback)"),
            Some("Mic")
        );
        assert_eq!(
            live_input_identity_from_status("Input: Mic (shared) (fallback)"),
            Some("Mic")
        );
        assert_eq!(
            live_input_identity_from_status("Input: Mic (fallback) (shared)"),
            Some("Mic")
        );
        for inactive in [
            "Input off",
            "Input error: denied",
            "Input lost: unplugged",
            "Input stopped",
            "Input unavailable",
            "No audio input devices",
            "Input: ",
            "",
        ] {
            assert_eq!(
                live_input_identity_from_status(inactive),
                None,
                "{inactive}"
            );
        }
        assert_eq!(
            live_input_identity_from_status("Input off")
                .map_or_else(|| "IN: NO INPUT".to_owned(), |name| format!("IN: {name}")),
            "IN: NO INPUT"
        );
        assert_eq!(
            live_input_identity_from_status("Input: Line In (shared)")
                .map_or_else(|| "IN: NO INPUT".to_owned(), |name| format!("IN: {name}")),
            "IN: Line In"
        );
    }

    #[test]
    fn live_quick_preset_recall_save_and_reset_transitions() {
        for deck_presets in &LIVE_INPUT_PRESETS {
            let presets = *deck_presets;
            assert_eq!(presets[0].label, "STREAM / CABLE");
            assert_eq!(
                (presets[0].buf_ms, presets[0].hpf_hz, presets[0].width_pct),
                (45.0, 0.0, 100.0)
            );
            assert_eq!(presets[1].label, "VINYL / DECK");
            assert_eq!(
                (presets[1].buf_ms, presets[1].hpf_hz, presets[1].width_pct),
                (20.0, 35.0, 100.0)
            );
            assert_eq!(presets[2].label, "MIC / MC");
            assert_eq!(
                (presets[2].buf_ms, presets[2].hpf_hz, presets[2].width_pct),
                (15.0, 100.0, 0.0)
            );
            assert_eq!(presets[3].label, "RAW / LINE");
            assert_eq!(
                (presets[3].buf_ms, presets[3].hpf_hz, presets[3].width_pct),
                (25.0, 0.0, 100.0)
            );
            for (slot, preset) in presets.iter().enumerate() {
                assert_eq!(
                    live_preset_match(&presets, preset.buf_ms, preset.hpf_hz, preset.width_pct),
                    Some(slot)
                );
            }
            assert_eq!(
                live_preset_match(&presets, 25.0, 0.0, 100.0),
                Some(3),
                "the default settings activate RAW / LINE"
            );
            assert_eq!(live_preset_match(&presets, 45.0, 35.0, 100.0), None);
            assert_eq!(live_preset_match(&presets, 45.0, 0.0, 0.0), None);
        }
        assert_eq!(
            live_preset_values_text(45.0, 0.0, 100.0),
            "45 ms · OFF · 100%"
        );
        assert_eq!(
            live_preset_values_text(20.0, 35.0, 100.0),
            "20 ms · 35 Hz · 100%"
        );
        assert_eq!(
            live_preset_values_text(15.0, 100.0, 0.0),
            "15 ms · 100 Hz · 0%"
        );

        let mut presets = LIVE_INPUT_PRESETS[0];
        let mut active = Some(3);
        let mut armed = false;
        let recalled =
            press_live_preset_state(&mut presets, &mut active, &mut armed, 1, (25.0, 0.0, 100.0))
                .unwrap();
        assert_eq!(
            recalled,
            LivePresetPress::Recalled(LiveInputPreset {
                label: "VINYL / DECK",
                buf_ms: 20.0,
                hpf_hz: 35.0,
                width_pct: 100.0,
            })
        );
        assert_eq!(active, Some(1));
        assert!(!armed);

        assert!(toggle_live_save_armed(&mut armed, true));
        assert!(armed);
        let stored =
            press_live_preset_state(&mut presets, &mut active, &mut armed, 0, (70.0, 120.0, 0.0))
                .unwrap();
        assert_eq!(
            stored,
            LivePresetPress::Stored(LiveInputPreset {
                label: "STREAM / CABLE",
                buf_ms: 70.0,
                hpf_hz: 120.0,
                width_pct: 0.0,
            })
        );
        assert_eq!(presets[0].label, "STREAM / CABLE");
        assert_eq!(active, Some(0));
        assert!(!armed, "saving disarms overwrite mode");
        assert_eq!(live_preset_match(&presets, 70.0, 120.0, 0.0), Some(0));

        assert!(toggle_live_save_armed(&mut armed, true));
        let sanitized =
            press_live_preset_state(&mut presets, &mut active, &mut armed, 2, (5.0, 5.0, 999.0))
                .unwrap();
        assert_eq!(
            sanitized,
            LivePresetPress::Stored(LiveInputPreset {
                label: "MIC / MC",
                buf_ms: 15.0,
                hpf_hz: 20.0,
                width_pct: 100.0,
            })
        );
        assert_eq!(
            press_live_preset_state(&mut presets, &mut active, &mut armed, 4, (25.0, 0.0, 100.0)),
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
                LIVE_FLAT_WIDTH_PCT
            ),
            Some(3)
        );
        let resolved = reset_live_controls_state(0.0, 25.0, 0.0, 100.0, Some(3)).unwrap();
        assert_eq!(resolved, (0.0, 25.0, 0.0, 100.0, None));
        assert_eq!(
            resolved.4, None,
            "RESET must not auto-reselect the matching RAW / LINE preset"
        );

        // Any non-flat knob also resets back to flat defaults and clears selection.
        let custom = reset_live_controls_state(6.0, 45.0, 35.0, 40.0, Some(0)).unwrap();
        assert_eq!(custom, (0.0, 25.0, 0.0, 100.0, None));

        // RESET never mutates stored preset slots.
        let mut presets = LIVE_INPUT_PRESETS[0];
        presets[1] = LiveInputPreset {
            label: "VINYL / DECK",
            buf_ms: 33.0,
            hpf_hz: 50.0,
            width_pct: 65.0,
        };
        let before = presets;
        let _ = reset_live_controls_state(6.0, 45.0, 35.0, 40.0, Some(1)).unwrap();
        assert_eq!(presets, before);

        assert!(!live_reset_available_state(0.0, 25.0, 0.0, 100.0, None));
        assert!(
            live_reset_available_state(0.0, 25.0, 0.0, 100.0, Some(3)),
            "a selected preset enables RESET even at flat knob values"
        );
        for (gain, buf, hpf, width) in [
            (1.0, 25.0, 0.0, 100.0),
            (0.0, 30.0, 0.0, 100.0),
            (0.0, 25.0, 35.0, 100.0),
            (0.0, 25.0, 0.0, 50.0),
        ] {
            assert!(live_reset_available_state(gain, buf, hpf, width, None));
            assert_eq!(
                reset_live_controls_state(gain, buf, hpf, width, None),
                Some((0.0, 25.0, 0.0, 100.0, None))
            );
        }
        assert_eq!(reset_live_controls_state(0.0, 25.0, 0.0, 100.0, None), None);
        assert_eq!(
            reset_live_controls_state(0.0, 25.0, 0.0, 100.0, Some(3)),
            Some((0.0, 25.0, 0.0, 100.0, None))
        );
    }

    #[test]
    fn live_parameter_sanitizers_clamp_ranges() {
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
        assert_eq!(INPUT_WAVEFORM_BINS, 192);
    }

    #[test]
    fn live_input_meter_decay_clamps_and_holds() {
        assert_eq!(live_input_meter_decay(0.0, 1.8), 1.0);
        assert!((live_input_meter_decay(1.0, 0.0) - 0.82).abs() < 1.0e-6);
        assert!((live_input_meter_decay(0.5, f32::NAN) - 0.41).abs() < 1.0e-6);
        assert!((live_input_meter_decay(0.5, -1.0) - 0.41).abs() < 1.0e-6);
        assert_eq!(live_input_meter_decay(0.2, 0.75), 0.75);
    }

    #[test]
    fn global_stop_shortcut_requires_shift_and_plain_backspace_is_free() {
        assert_eq!(GLOBAL_STOP_SHORTCUT, "Shift+Backspace");
        let event = |key: Key, mods: rune::Mods| KeyEvent { key, mods };
        let shift = rune::Mods {
            shift: true,
            ..Default::default()
        };
        assert!(global_stop_shortcut(&event(Key::Backspace, shift)));
        assert!(!global_stop_shortcut(&event(
            Key::Backspace,
            rune::Mods::default()
        )));
        assert!(!global_stop_shortcut(&event(Key::Delete, shift)));
        assert!(!global_stop_shortcut(&event(
            Key::Delete,
            rune::Mods::default()
        )));
        assert!(!global_stop_shortcut(&event(
            Key::Backspace,
            rune::Mods {
                ctrl: true,
                ..shift
            }
        )));
        assert!(!global_stop_shortcut(&event(
            Key::Backspace,
            rune::Mods { alt: true, ..shift }
        )));
        assert!(!global_stop_shortcut(&event(
            Key::Backspace,
            rune::Mods { cmd: true, ..shift }
        )));
    }

    #[test]
    fn dev_state_restore_applies_full_preset_including_deck_sources() {
        let saved = ParamStore::new();
        saved.set(ParamId::DECK_SOURCES[0], 1.0);
        saved.set(ParamId::MASTER_GAIN, 6.0);
        saved.set(ParamId::SIREN_PITCH_HZ, 640.0);
        let pitch = saved.get(ParamId::SIREN_PITCH_HZ);
        let preset = SoundPreset::from_store(&saved, "DevState");

        let target = ParamStore::new();
        target.set(ParamId::DECK_SOURCES[0], 0.0);
        target.set(ParamId::DECK_SOURCES[1], 1.0);
        restore_dev_preset(&target, &preset).unwrap();
        assert_eq!(target.get_choice(ParamId::DECK_SOURCES[0]), 1);
        assert_eq!(target.get_choice(ParamId::DECK_SOURCES[1]), 0);
        assert!((target.get(ParamId::MASTER_GAIN) - 6.0).abs() < 1.0e-4);
        assert_eq!(target.get(ParamId::SIREN_PITCH_HZ), pitch);

        // User-facing FX-only recall leaves deck sources alone; only dev_state uses apply_full.
        target.set(ParamId::DECK_SOURCES[1], 1.0);
        target.set(ParamId::DECK_SOURCES[0], 0.0);
        preset.apply(&target).unwrap();
        assert_eq!(target.get_choice(ParamId::DECK_SOURCES[1]), 1);
        assert_eq!(target.get_choice(ParamId::DECK_SOURCES[0]), 0);
    }

    #[test]
    fn phase3b_autodj_preloads_paused_deck_and_next_triggers_immediately() {
        if std::env::var_os("SLKTR_PHASE3B_AUTODJ_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!(
                "slktr-phase3b-autodj-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let appdata = root.join("appdata");
            std::fs::create_dir_all(&appdata).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::phase3b_autodj_preloads_paused_deck_and_next_triggers_immediately",
                    "--nocapture",
                ])
                .env("SLKTR_PHASE3B_AUTODJ_CHILD", "1")
                .env("APPDATA", &appdata)
                .env("XDG_CONFIG_HOME", &appdata)
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(status.success());
            return;
        }

        let dir =
            std::env::temp_dir().join(format!("slktr-phase3b-autodj-wavs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make_wav = |name: &str, secs: f32| {
            let path = dir.join(name);
            let sr = 44_100u32;
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: sr,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&path, spec).unwrap();
            let frames = (sr as f32 * secs) as usize;
            for _ in 0..frames {
                writer.write_sample(1200i16).unwrap();
                writer.write_sample(1200i16).unwrap();
            }
            writer.finalize().unwrap();
            path
        };
        // Short 2.0 s WAVs sit inside the outro window immediately without waiting for seek.
        let track_a = make_wav("track-a.wav", 2.0);
        let track_b_paused = make_wav("track-b-paused.wav", 2.0);
        let track_next = make_wav("track-next.wav", 2.0);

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
        state.load_library_path(0, track_a.clone());
        state.load_track_internal(1, track_b_paused.clone());
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while state.engine.deck_loading(0) || state.engine.deck_loading(1) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        state.deck_loading = [false, false];
        state.engine.play_deck(0);
        state.engine.pause_deck(1);
        state.deck_playing = [true, false];

        // With LOOP active, AUTO reports the concise block reason instead of failing silently.
        state.toggle_auto_dj();
        assert_eq!(state.autodj.block_reason(&state), Some("AUTO: LOOP ACTIVE"));
        assert_eq!(state.autodj.next_label(&state), "AUTO: LOOP ACTIVE");

        // Disable LOOP: AUTO overwrites paused Deck B and fires automatically before track end.
        state.params.set_bool(ParamId::DECK_LOOPS[0], false);
        state.autodj.config.length = autodj::TransitionLength::Seconds(2.0);
        let mut dj = std::mem::take(&mut state.autodj);
        dj.tick(&mut state, 0.05);
        state.autodj = dj;
        assert_eq!(state.autodj.phase, autodj::AutoDjPhase::Preloading);

        while state.engine.deck_loading(1) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut dj = std::mem::take(&mut state.autodj);
        dj.tick(&mut state, 0.05);
        state.autodj = dj;
        assert!(
            matches!(
                state.autodj.phase,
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
        assert_eq!(state.autodj.phase, autodj::AutoDjPhase::Preloading);
        while state.engine.deck_loading(1) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut dj = std::mem::take(&mut state.autodj);
        dj.tick(&mut state, 0.05);
        state.autodj = dj;
        assert!(
            matches!(
                state.autodj.phase,
                autodj::AutoDjPhase::Transitioning {
                    source_deck: 0,
                    target_deck: 1,
                    ..
                }
            ),
            "NEXT should immediately transition once async preload finishes"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn phase3b_queue_sidebar_folder_prune_and_reset_library_persist() {
        if std::env::var_os("SLKTR_PHASE3B_LIB_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!(
                "slktr-phase3b-lib-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let appdata = root.join("appdata");
            std::fs::create_dir_all(&appdata).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::phase3b_queue_sidebar_folder_prune_and_reset_library_persist",
                    "--nocapture",
                ])
                .env("SLKTR_PHASE3B_LIB_CHILD", "1")
                .env("APPDATA", &appdata)
                .env("XDG_CONFIG_HOME", &appdata)
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(status.success());
            return;
        }

        let dir =
            std::env::temp_dir().join(format!("slktr-phase3b-lib-files-{}", std::process::id()));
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

    #[test]
    fn phase3d_blend_cycle_and_mix_controls() {
        let mut state = State::new();
        assert_eq!(state.params.get_choice(ParamId::CROSSFADER_CURVE), 0);
        assert_eq!(state.crossfader_curve_label(false), "BLEND");

        state.toggle_crossfader_curve();
        assert_eq!(state.params.get_choice(ParamId::CROSSFADER_CURVE), 1);
        assert_eq!(state.crossfader_curve_label(false), "CUT");

        state.toggle_crossfader_curve();
        assert_eq!(state.params.get_choice(ParamId::CROSSFADER_CURVE), 2);
        assert_eq!(state.crossfader_curve_label(false), "LINEAR");
        assert_eq!(state.crossfader_curve_label(true), "LIN");

        state.toggle_crossfader_curve();
        assert_eq!(state.params.get_choice(ParamId::CROSSFADER_CURVE), 0);
        assert_eq!(state.crossfader_curve_label(false), "BLEND");

        // MIX left-click toggles mix_armed without changing style; right-click cycles style.
        let initial_style = state.autodj.config.style;
        assert!(!state.autodj.config.mix_armed);
        state.toggle_mix_armed();
        assert!(state.autodj.config.mix_armed);
        assert_eq!(state.autodj.config.style, initial_style);

        state.cycle_mix_style();
        assert_eq!(state.autodj.config.style, initial_style.next());
        assert!(state.autodj.config.mix_armed);

        state.toggle_mix_armed();
        assert!(!state.autodj.config.mix_armed);
    }

    #[test]
    fn phase3e_autodj_quantized_next_swap_takeover_and_badges() {
        if std::env::var_os("SLKTR_PHASE3E_AUTODJ_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!(
                "slktr-phase3e-autodj-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let appdata = root.join("appdata");
            std::fs::create_dir_all(&appdata).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::phase3e_autodj_quantized_next_swap_takeover_and_badges",
                    "--nocapture",
                ])
                .env("SLKTR_PHASE3E_AUTODJ_CHILD", "1")
                .env("APPDATA", &appdata)
                .env("XDG_CONFIG_HOME", &appdata)
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(status.success());
            return;
        }

        let dir =
            std::env::temp_dir().join(format!("slktr-phase3e-autodj-wavs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make_wav = |name: &str, secs: f32| {
            let path = dir.join(name);
            let sr = 44_100u32;
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: sr,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&path, spec).unwrap();
            let frames = (sr as f32 * secs) as usize;
            for _ in 0..frames {
                writer.write_sample(1000i16).unwrap();
                writer.write_sample(1000i16).unwrap();
            }
            writer.finalize().unwrap();
            path
        };

        let track_a = make_wav("track-a.wav", 16.0);
        let track_b = make_wav("track-b.wav", 16.0);
        let track_c = make_wav("track-c.wav", 16.0);
        let track_d = make_wav("track-d.wav", 16.0);

        let wait_loads = |state: &mut State| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while state.engine.deck_loading(0) || state.engine.deck_loading(1) {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            state.deck_loading = [false, false];
        };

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
        state.load_library_path(0, track_a.clone());
        state.load_track_internal(1, track_b.clone());
        wait_loads(&mut state);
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
        assert_eq!(state.status, "AUTO: MANUAL TAKEOVER");
        assert_eq!(
            state.autodj.footer_status(&state),
            Some(("AUTO: MANUAL TAKEOVER".to_owned(), true))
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
        wait_loads(&mut state);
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
        state.apply_midi_override_for_event(cc);
        assert!(matches!(
            state.mapping.dispatch(cc, &state.params),
            Dispatch::Handled
        ));
        assert!(!state.autodj_visual_state().auto_owns_crossfader);
        assert_eq!(state.status, "AUTO: MANUAL TAKEOVER");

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

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn phase1_handoff_one_shot_and_mix_rejection_status() {
        if std::env::var_os("SLKTR_PHASE1_HANDOFF_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!(
                "slktr-phase1-handoff-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let appdata = root.join("appdata");
            std::fs::create_dir_all(&appdata).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::phase1_handoff_one_shot_and_mix_rejection_status",
                    "--nocapture",
                ])
                .env("SLKTR_PHASE1_HANDOFF_CHILD", "1")
                .env("APPDATA", &appdata)
                .env("XDG_CONFIG_HOME", &appdata)
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(status.success());
            return;
        }

        let dir =
            std::env::temp_dir().join(format!("slktr-phase1-handoff-wavs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make_wav = |name: &str, secs: f32| {
            let path = dir.join(name);
            let sr = 44_100u32;
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: sr,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&path, spec).unwrap();
            let frames = (sr as f32 * secs) as usize;
            for _ in 0..frames {
                writer.write_sample(1200i16).unwrap();
                writer.write_sample(1200i16).unwrap();
            }
            writer.finalize().unwrap();
            path
        };
        let track_a = make_wav("track-a.wav", 2.0);
        let track_b = make_wav("track-b.wav", 2.0);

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

        state.load_library_path(0, track_a.clone());
        state.load_track_internal(1, track_b.clone());
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while state.engine.deck_loading(0) || state.engine.deck_loading(1) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        state.deck_loading = [false, false];
        assert_eq!(state.engine.take_deck_load_error(0), None);
        assert_eq!(state.engine.take_deck_load_error(1), None);
        state.engine.play_deck(0);
        state.engine.pause_deck(1);
        state.deck_playing = [true, false];
        assert!(!state.autodj.config.auto_enabled);

        let deck_a_before = state.deck_track_paths[0].clone();
        state.deck_next_press(0);
        assert!(
            matches!(
                state.autodj.phase,
                autodj::AutoDjPhase::Transitioning {
                    source_deck: 0,
                    target_deck: 1,
                    ..
                }
            ),
            "one-shot handoff should transition A->B, got {:?}",
            state.autodj.phase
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
            state.status.starts_with("MIX:") && !state.status.trim().is_empty(),
            "rejected MIX trigger must publish a status reason, got {:?}",
            state.status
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
        assert_eq!(state.autodj.phase, autodj::AutoDjPhase::Idle);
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
        assert_eq!(state.autodj.phase, autodj::AutoDjPhase::Idle);
        assert!(!state.autodj.is_transitioning());
        assert!(!state.autodj.config.auto_enabled);
        assert_eq!(state.deck_track_paths[0], deck_a_before);
        assert_eq!(
            state.deck_track_paths[1].as_deref(),
            Some(track_b.as_path())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn phase1_playing_deck_drop_confirmation_and_queue_reorder() {
        if std::env::var_os("SLKTR_PHASE1_DROP_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!(
                "slktr-phase1-drop-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let appdata = root.join("appdata");
            std::fs::create_dir_all(&appdata).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::phase1_playing_deck_drop_confirmation_and_queue_reorder",
                    "--nocapture",
                ])
                .env("SLKTR_PHASE1_DROP_CHILD", "1")
                .env("APPDATA", &appdata)
                .env("XDG_CONFIG_HOME", &appdata)
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(status.success());
            return;
        }

        let dir =
            std::env::temp_dir().join(format!("slktr-phase1-drop-wavs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make_wav = |name: &str, secs: f32| {
            let path = dir.join(name);
            let sr = 44_100u32;
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: sr,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&path, spec).unwrap();
            let frames = (sr as f32 * secs) as usize;
            for _ in 0..frames {
                writer.write_sample(1200i16).unwrap();
                writer.write_sample(1200i16).unwrap();
            }
            writer.finalize().unwrap();
            path
        };
        let track_a = make_wav("track-a.wav", 2.0);
        let dropped = make_wav("dropped.wav", 2.0);
        let q1 = make_wav("q1.wav", 0.5);
        let q2 = make_wav("q2.wav", 0.5);
        let q3 = make_wav("q3.wav", 0.5);
        let queued = make_wav("queued.wav", 0.5);
        let library_track = make_wav("library-track.wav", 0.5);
        let live_track = make_wav("live-track.wav", 0.5);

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

        let wait_loads = |state: &mut State| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while state.engine.deck_loading(0) || state.engine.deck_loading(1) {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            state.deck_loading = [false, false];
        };

        // Playing Deck A refuses an immediate drop and asks for confirmation.
        state.load_library_path(0, track_a.clone());
        wait_loads(&mut state);
        assert_eq!(state.engine.take_deck_load_error(0), None);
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
        wait_loads(&mut state);
        assert_eq!(state.engine.take_deck_load_error(0), None);
        assert_eq!(
            state.deck_track_paths[0].as_deref(),
            Some(dropped.as_path()),
            "confirmed drop loads onto Deck A"
        );
        assert!(
            !state.engine.is_playing_deck(0),
            "confirmed drop must load paused (autoplay = false)"
        );

        // Library and file-dialog loads go through the same playing/LIVE guard as drag-and-drop.
        state.engine.play_deck(0);
        state.deck_playing[0] = true;
        let generation_0 = state.engine.deck_load_generation(0);

        state.load_library_path(0, library_track.clone());
        let pending = state
            .pending_deck_drop()
            .expect("library load onto a playing deck must wait for confirmation");
        assert_eq!(pending.deck, 0);
        assert_eq!(pending.path, library_track);
        assert!(pending.autoplay);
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

        state.load_external_track_to(0, library_track.clone());
        let pending = state
            .pending_deck_drop()
            .expect("external load onto a playing deck must wait for confirmation");
        assert_eq!(pending.deck, 0);
        assert_eq!(pending.path, library_track);
        assert!(pending.autoplay && !pending.was_live);
        state.confirm_pending_deck_drop();
        assert!(state.pending_deck_drop().is_none());
        wait_loads(&mut state);
        assert_eq!(state.engine.take_deck_load_error(0), None);
        assert!(state.engine.deck_load_generation(0) > generation_0);
        assert_eq!(
            state.deck_track_paths[0].as_deref(),
            Some(library_track.as_path())
        );
        assert!(
            state.engine.is_playing_deck(0),
            "confirmed library/file load autoplays"
        );

        // An active LIVE deck is guarded even when its transport is not playing, and confirming
        // switches it back to FILE before the new load starts.
        state.deck_playing[1] = false;
        state.params.set(ParamId::DECK_B_SOURCE, 1.0);
        assert!(state.deck_source_live(1));
        let generation_1 = state.engine.deck_load_generation(1);

        state.load_external_track_to(1, live_track.clone());
        let pending = state
            .pending_deck_drop()
            .expect("external load onto a LIVE deck must wait for confirmation");
        assert_eq!(pending.deck, 1);
        assert_eq!(pending.path, live_track);
        assert!(pending.autoplay);
        assert!(pending.was_live);
        assert!(state.deck_source_live(1));
        assert_eq!(state.engine.deck_load_generation(1), generation_1);
        state.cancel_pending_deck_drop();
        assert!(state.pending_deck_drop().is_none());
        assert!(state.deck_source_live(1));

        state.load_library_path(1, library_track.clone());
        let pending = state
            .pending_deck_drop()
            .expect("library load onto a LIVE deck must wait for confirmation");
        assert_eq!(pending.deck, 1);
        assert_eq!(pending.path, library_track);
        assert!(pending.autoplay);
        assert!(pending.was_live);
        state.confirm_pending_deck_drop();
        assert!(state.pending_deck_drop().is_none());
        assert!(
            !state.deck_source_live(1) && !state.engine.deck_source_live(1),
            "confirming a LIVE-deck load switches LIVE -> FILE before loading"
        );
        wait_loads(&mut state);
        assert_eq!(state.engine.take_deck_load_error(1), None);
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
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn phase1_single_deck_mix_shadow_deck_and_no_flip_until_complete() {
        if std::env::var_os("SLKTR_PHASE1_SHADOW_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!(
                "slktr-phase1-shadow-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let appdata = root.join("appdata");
            std::fs::create_dir_all(&appdata).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::phase1_single_deck_mix_shadow_deck_and_no_flip_until_complete",
                    "--nocapture",
                ])
                .env("SLKTR_PHASE1_SHADOW_CHILD", "1")
                .env("APPDATA", &appdata)
                .env("XDG_CONFIG_HOME", &appdata)
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(status.success());
            return;
        }

        let dir =
            std::env::temp_dir().join(format!("slktr-phase1-shadow-wavs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make_wav = |name: &str, secs: f32| {
            let path = dir.join(name);
            let sr = 44_100u32;
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: sr,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&path, spec).unwrap();
            let frames = (sr as f32 * secs) as usize;
            for _ in 0..frames {
                writer.write_sample(1200i16).unwrap();
                writer.write_sample(1200i16).unwrap();
            }
            writer.finalize().unwrap();
            path
        };
        let track_a = make_wav("track-a.wav", 2.0);
        let track_b = make_wav("track-b.wav", 2.0);

        let mut state = State::new();
        state.set_layout(LayoutMode::SingleDeck);
        assert_eq!(state.visible_single_deck, 0);
        state.analysis_cache.clear();
        state.staged_clock = Some(ClockFrame::default());
        state.library = library::LibraryState::new();
        let mut entry_b = CrateEntry::from_path(track_b.clone()).unwrap();
        entry_b.title = "Track B".into();
        state.library.entries = vec![CrateEntry::from_path(track_a.clone()).unwrap(), entry_b];
        state.library.toggle_prepare(&track_b);
        state.rebuild_library_cache();

        let wait_loads = |state: &mut State| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while state.engine.deck_loading(0) || state.engine.deck_loading(1) {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            state.deck_loading = [false, false];
        };

        state.load_library_path(0, track_a.clone());
        wait_loads(&mut state);
        assert_eq!(state.engine.take_deck_load_error(0), None);
        state.engine.play_deck(0);
        state.engine.pause_deck(1);
        state.deck_playing = [true, false];
        assert!(!state.autodj.config.auto_enabled);

        state.mix_button_press();
        wait_loads(&mut state);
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
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn phase1_single_deck_auto_schedules_shadow_deck_transition() {
        if std::env::var_os("SLKTR_PHASE1_AUTO_SINGLE_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!(
                "slktr-phase1-auto-single-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let appdata = root.join("appdata");
            std::fs::create_dir_all(&appdata).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::phase1_single_deck_auto_schedules_shadow_deck_transition",
                    "--nocapture",
                ])
                .env("SLKTR_PHASE1_AUTO_SINGLE_CHILD", "1")
                .env("APPDATA", &appdata)
                .env("XDG_CONFIG_HOME", &appdata)
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(status.success());
            return;
        }

        let dir = std::env::temp_dir().join(format!(
            "slktr-phase1-auto-single-wavs-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let make_wav = |name: &str, secs: f32| {
            let path = dir.join(name);
            let sr = 44_100u32;
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: sr,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&path, spec).unwrap();
            let frames = (sr as f32 * secs) as usize;
            for _ in 0..frames {
                writer.write_sample(1200i16).unwrap();
                writer.write_sample(1200i16).unwrap();
            }
            writer.finalize().unwrap();
            path
        };
        let track_a = make_wav("track-a.wav", 2.0);
        let track_b = make_wav("track-b.wav", 2.0);

        let mut state = State::new();
        state.set_layout(LayoutMode::SingleDeck);
        assert_eq!(state.visible_single_deck, 0);
        state.analysis_cache.clear();
        state.staged_clock = Some(ClockFrame::default());
        state.library = library::LibraryState::new();
        state.library.entries = vec![
            CrateEntry::from_path(track_a.clone()).unwrap(),
            CrateEntry::from_path(track_b.clone()).unwrap(),
        ];
        state.library.toggle_prepare(&track_b);
        state.rebuild_library_cache();

        let wait_loads = |state: &mut State| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while state.engine.deck_loading(0) || state.engine.deck_loading(1) {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            state.deck_loading = [false, false];
        };
        state.load_library_path(0, track_a.clone());
        wait_loads(&mut state);
        assert_eq!(state.engine.take_deck_load_error(0), None);
        state.engine.play_deck(0);
        state.engine.pause_deck(1);
        state.deck_playing = [true, false];
        state.autodj.config.auto_enabled = true;
        assert_eq!(
            state.autodj.block_reason(&state),
            None,
            "1-Deck AUTO must not be blocked by the layout"
        );

        state.step_autodj(0.05, [false, false]);
        wait_loads(&mut state);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !state.autodj.is_transitioning() {
            assert!(
                std::time::Instant::now() < deadline,
                "AUTO in 1-Deck mode should preload the shadow deck and start transitioning"
            );
            state.step_autodj(0.05, [false, false]);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(state.autodj.is_transitioning());
        assert_eq!(state.visible_single_deck, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn phase1_swap_standby_left_click_and_split_popovers() {
        if std::env::var_os("SLKTR_PHASE1_SWAP_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!(
                "slktr-phase1-swap-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let appdata = root.join("appdata");
            std::fs::create_dir_all(&appdata).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::phase1_swap_standby_left_click_and_split_popovers",
                    "--nocapture",
                ])
                .env("SLKTR_PHASE1_SWAP_CHILD", "1")
                .env("APPDATA", &appdata)
                .env("XDG_CONFIG_HOME", &appdata)
                .status()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            assert!(status.success());
            return;
        }

        let mut state = State::new();
        assert_eq!(state.header_popover, HeaderPopover::None);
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
        assert_eq!(state.header_popover, HeaderPopover::None);
        state.toggle_header_popover(HeaderPopover::Auto);
        state.close_header_popover();
        assert_eq!(state.header_popover, HeaderPopover::None);

        let dir =
            std::env::temp_dir().join(format!("slktr-phase1-swap-wavs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make_wav = |name: &str, secs: f32| {
            let path = dir.join(name);
            let sr = 44_100u32;
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: sr,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&path, spec).unwrap();
            let frames = (sr as f32 * secs) as usize;
            for _ in 0..frames {
                writer.write_sample(1200i16).unwrap();
                writer.write_sample(1200i16).unwrap();
            }
            writer.finalize().unwrap();
            path
        };
        let track_a = make_wav("track-a.wav", 4.0);
        let track_b = make_wav("track-b.wav", 4.0);
        let track_c = make_wav("track-c.wav", 4.0);
        let track_d = make_wav("track-d.wav", 4.0);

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

        let wait_loads = |state: &mut State| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while state.engine.deck_loading(0) || state.engine.deck_loading(1) {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            state.deck_loading = [false, false];
        };

        // 2 DECK: Deck A plays while left-click ↻ swaps the paused standby on Deck B.
        state.load_library_path(0, track_a.clone());
        state.load_track_internal(1, track_b.clone());
        wait_loads(&mut state);
        assert_eq!(state.engine.take_deck_load_error(0), None);
        assert_eq!(state.engine.take_deck_load_error(1), None);
        state.engine.play_deck(0);
        state.engine.pause_deck(1);
        state.deck_playing = [true, false];
        assert_eq!(
            state.deck_track_paths[1].as_deref(),
            Some(track_b.as_path())
        );

        state.swap_standby_press(0);
        wait_loads(&mut state);
        assert_eq!(state.engine.take_deck_load_error(1), None);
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
        wait_loads(&mut state);
        assert_eq!(state.engine.take_deck_load_error(1), None);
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
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn phase1_source_switch_guard_warns_on_playing_or_live_deck() {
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
        state.deck_live_enabled[0] = true;
        state.toggle_live_enabled(0);
        assert!(state.deck_source_live(0));
        assert!(!state.deck_live_is_on(0));
        state.request_deck_source(0, false);
        assert!(state.pending_source_switch().is_none());
        assert!(!state.deck_source_live(0));
    }

    #[test]
    fn final_polish_auto_both_playing_and_double_click_load_paused() {
        let dir = std::env::temp_dir().join(format!(
            "slktr-final-polish-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let make_wav = |name: &str, secs: f32| {
            let path = dir.join(name);
            let sr = 44_100u32;
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: sr,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&path, spec).unwrap();
            let total = (sr as f32 * secs) as usize;
            for i in 0..total {
                let sample = (((i as f32 / sr as f32) * 220.0 * std::f32::consts::TAU).sin()
                    * 12_000.0) as i16;
                writer.write_sample(sample).unwrap();
                writer.write_sample(sample).unwrap();
            }
            writer.finalize().unwrap();
            path
        };
        let track_a = make_wav("track-a.wav", 2.0);
        let track_b = make_wav("track-b.wav", 2.0);
        let track_c = make_wav("track-c.wav", 2.0);

        let mut state = State::new();
        state.settings.layout = LayoutMode::DualDeck;
        state.sync_single_deck_audio();
        state.library.prepare = vec![track_c.clone()];
        let wait_loads = |state: &mut State| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while state.engine.deck_loading(0) || state.engine.deck_loading(1) {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            state.deck_loading = [false, false];
        };

        // 1) Library double-click while Deck A is playing loads paused onto inactive Deck B.
        state.load_track_with_policy(0, track_a.clone(), true, false);
        wait_loads(&mut state);
        state.engine.play_deck(0);
        state.deck_playing = [true, false];
        state.load_library_double_click(track_b.clone());
        assert!(
            state.pending_deck_drop().is_none(),
            "double-click should target empty Deck B without opening a confirmation modal"
        );
        wait_loads(&mut state);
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
            "double-click must load paused (autoplay = false) onto Deck B"
        );

        // When both decks are playing, double-click opens the confirmation modal instead of clobbering.
        state.engine.play_deck(1);
        state.deck_playing = [true, true];
        state.load_library_double_click(track_c.clone());
        let pending = state
            .pending_deck_drop()
            .expect("double-click with both decks playing must open confirmation modal");
        assert_eq!(pending.deck, 0);
        assert!(!pending.autoplay);
        state.cancel_pending_deck_drop();

        // 2) Enabling AUTO while both decks are playing picks up immediately via crossfader tie-break.
        state.params.set(ParamId::CROSSFADER, 0.8);
        state.toggle_auto_dj();
        assert!(state.autodj.config.auto_enabled);
        assert_eq!(state.status, "AutoDJ: ON.");
        let visual = state.cached_autodj_visual();
        assert!(visual.auto_owns_crossfader);
        assert_eq!(
            visual.sweep_direction,
            Some(autodj::CrossfadeDirection::BToA)
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn modal_keyboard_blocks_confirm_and_leaks_shortcuts() {
        let mut state = State::new();
        let event = |key: Key, mods: rune::Mods| KeyEvent { key, mods };
        let modals = [
            PendingModal::Exit,
            PendingModal::Stop,
            PendingModal::DeckDrop(PendingDeckDrop {
                deck: 0,
                path: PathBuf::from("replacement.wav"),
                title: "Replacement".into(),
                autoplay: true,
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
            state.hamburger_open = true;
            state.library_visible = true;
            state.deck_track_paths[0] = Some(PathBuf::from("original.wav"));
            state.params.set(ParamId::DECK_A_SOURCE, 1.0);
            state.pending_modal = Some(modal.clone());
            let original_deck = state.deck_track_paths[0].clone();

            // Rune's focused button owns Enter/Space/Tab; never confirm behind it.
            for key in [Key::Enter, Key::Text(" ".into()), Key::Tab] {
                let mut tx = Tx::default();
                assert!(
                    !on_key_capture(&mut state, &event(key, rune::Mods::default()), &mut tx),
                    "{modal:?} must delegate Enter/Space/Tab to the focused button"
                );
                assert_eq!(state.pending_modal.as_ref(), Some(&modal));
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
            assert!(
                state.hamburger_open,
                "F11 must not reach the UI behind a modal"
            );
            assert_eq!(state.pending_modal.as_ref(), Some(&modal));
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
                assert_eq!(state.pending_modal.as_ref(), Some(&modal));
            }

            // Escape cancels the active modal without confirming any destructive action.
            let mut tx = Tx::default();
            assert!(on_key_capture(
                &mut state,
                &event(Key::Escape, rune::Mods::default()),
                &mut tx
            ));
            assert!(
                state.pending_modal.is_none(),
                "{modal:?} must cancel on Escape"
            );
            assert!(!state.exit_confirmed);
            assert_eq!(state.pad_loop_mask, 1);
            assert_eq!(state.deck_track_paths[0], original_deck);
            assert!(state.deck_source_live(0));
        }
    }

    fn run_isolated_smart_crate_test(name: &str, env_key: &str) -> bool {
        if std::env::var_os(env_key).is_some() {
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
            .env(env_key, "1")
            .env("APPDATA", &appdata)
            .env("LOCALAPPDATA", &appdata)
            .env("XDG_CONFIG_HOME", &appdata)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        true
    }

    #[test]
    fn smart_crate_modal_isolates_keyboard_from_deck_transport() {
        if run_isolated_smart_crate_test(
            "smart_crate_modal_isolates_keyboard_from_deck_transport",
            "SLKTR_SMART_CRATE_MODAL_CHILD",
        ) {
            return;
        }
        let mut state = State::new();
        state.settings.layout = LayoutMode::DualDeck;
        state.visible_single_deck = 0;
        state.crate_deck = 0;
        state.sync_single_deck_audio();
        let event = |key: Key, mods: rune::Mods| KeyEvent { key, mods };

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
                assert!(state.track_tag_modal.is_some());
            } else {
                state.open_smart_crate_modal_create();
                assert!(state.smart_crate_modal.is_some());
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
                state.status, "sentinel status",
                "modal key press must not run a deck transport or pad action"
            );
            assert!(!state.engine.is_playing_deck(0) && !state.deck_playing[0]);
            assert!(!state.engine.is_playing_deck(1) && !state.deck_playing[1]);
            assert_eq!(state.deck_positions, [12.0, 12.0]);
            assert!(!state.params.get_bool(ParamId::BAND_KILLS[0][0]));
            assert_eq!(state.last_hit_pad, None);
            assert!(
                state.smart_crate_modal.is_some() || state.track_tag_modal.is_some(),
                "non-Escape modal keys must leave the modal open"
            );

            let mut tx = Tx::default();
            assert!(on_key_capture(
                &mut state,
                &event(Key::Escape, rune::Mods::default()),
                &mut tx
            ));
            assert!(state.smart_crate_modal.is_none() && state.track_tag_modal.is_none());
        }

        state.open_smart_crate_modal_create();
        let mut tx = Tx::default();
        assert!(on_key(
            &mut state,
            &event(Key::Escape, rune::Mods::default()),
            &mut tx
        ));
        assert!(state.smart_crate_modal.is_none());
    }

    #[test]
    fn smart_crate_selection_composes_with_search_and_quick_filters() {
        if run_isolated_smart_crate_test(
            "smart_crate_selection_composes_with_search_and_quick_filters",
            "SLKTR_SMART_CRATE_FILTER_CHILD",
        ) {
            return;
        }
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
        state.library_select_sidebar(track_meta::LibrarySidebarSelection::SmartCrate(id.clone()));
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

    #[test]
    fn single_deck_preset_keeps_deck_b_lock_and_kills_guard_5_to_8() {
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
                state.status, "Deck B band kills are hidden in 1-Deck mode.",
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
