//! Shared Phase 1 track metadata contract.
//!
//! This module is the boundary between the tag/analysis worker, the external importers and the
//! crate/cache layer. Everything here is plain data with `serde` derives so analysis results,
//! imported playlists and cached beat grids survive a restart. No DSP happens here; file I/O is
//! limited to reading fingerprints, path-key helpers and the lazy embedded-art resolver.

use crate::art_cache::{ArtCache, CachedArt, art_thumb_hash, normalize_art_bytes};
use crate::importers::TrackMove;
use lofty::config::{ParseOptions, ParsingMode};
use lofty::picture::{Picture, PictureType};
use lofty::prelude::TaggedFileExt;
use lofty::probe::Probe;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Tempo values outside this range are treated as missing rather than displayed as a bogus BPM.
pub const MIN_BPM: f64 = 40.0;
pub const MAX_BPM: f64 = 300.0;

/// Number of hot-cue pads exposed per deck. Imported cues with higher indices stay in the cache.
pub const HOT_CUE_SLOTS: u8 = 4;
/// Fine beat-grid phase nudge step for live-played roots/dub alignment.
pub const GRID_NUDGE_SECONDS: f64 = 0.010;

/// Whether a just-measured BPM is plausible enough to store or show.
pub fn is_valid_bpm(bpm: f64) -> bool {
    bpm.is_finite() && (MIN_BPM..=MAX_BPM).contains(&bpm)
}

/// Whether a track tempo is within `tolerance_pct` of the reference at 1×, ½× or 2×.
///
/// This lets a 70 BPM dubplate match a 140 BPM master and 174 BPM match 87 BPM. The tolerance
/// is applied around each octave-equivalent target, so half/double windows have the same
/// relative width as the straight tempo window. Invalid/non-positive values never match.
pub fn bpm_matches_window(track_bpm: f64, reference_bpm: f64, tolerance_pct: f64) -> bool {
    if !track_bpm.is_finite()
        || track_bpm <= 0.0
        || !reference_bpm.is_finite()
        || reference_bpm <= 0.0
        || !tolerance_pct.is_finite()
        || tolerance_pct < 0.0
    {
        return false;
    }
    let tolerance = tolerance_pct / 100.0;
    const EPSILON: f64 = 1.0e-12;
    [0.5, 1.0, 2.0].into_iter().any(|factor| {
        let target = reference_bpm * factor;
        let delta = (track_bpm - target).abs();
        delta <= target * tolerance + EPSILON
    })
}

/// Trims a free-form tag value, collapses internal whitespace to single spaces and returns
/// `None` when nothing remains.
pub fn normalize_tag_text(raw: &str) -> Option<String> {
    let mut normalized = String::new();
    for word in raw.split_whitespace() {
        if !normalized.is_empty() {
            normalized.push(' ');
        }
        normalized.push_str(word);
    }
    (!normalized.is_empty()).then_some(normalized)
}

/// Normalizes a tag list, dropping empty entries and deduplicating case-insensitively while
/// preserving the first-seen casing and order.
pub fn normalize_tags(raw: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut tags = Vec::new();
    for raw_tag in raw {
        let Some(tag) = normalize_tag_text(&raw_tag) else {
            continue;
        };
        if seen.insert(tag.to_lowercase()) {
            tags.push(tag);
        }
    }
    tags
}

// ── Key notation ───────────────────────────────────────────────────────────────────────────

const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Circle-of-fifths index for each pitch class, counted from C major / A minor.
const FIFTHS_FROM_C: [u8; 12] = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5];
/// Inverse of [`FIFTHS_FROM_C`].
const PC_AT_FIFTHS: [u8; 12] = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5];

/// A musical key as a pitch class plus mode. Pitch classes are always reduced modulo 12
/// (0 = C, 1 = C#, ..., 11 = B).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MusicalKey {
    Major(u8),
    Minor(u8),
}

/// Pure harmonic relationship between two keys. Runtime-only; never persisted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HarmonicMatch {
    Exact,
    Relative,
    Adjacent,
    None,
}

impl HarmonicMatch {
    pub fn is_compatible(self) -> bool {
        !matches!(self, Self::None)
    }
}

impl MusicalKey {
    pub fn major(tonic: u8) -> Self {
        Self::Major(tonic % 12)
    }

    pub fn minor(tonic: u8) -> Self {
        Self::Minor(tonic % 12)
    }

    pub fn tonic(self) -> u8 {
        match self {
            Self::Major(tonic) | Self::Minor(tonic) => tonic % 12,
        }
    }

    pub fn is_minor(self) -> bool {
        matches!(self, Self::Minor(_))
    }

    /// Standard notation, e.g. `Am`, `C#`, `F#m`.
    pub fn standard(self) -> String {
        let name = NOTE_NAMES[self.tonic() as usize];
        if self.is_minor() {
            format!("{name}m")
        } else {
            name.to_owned()
        }
    }

    /// Camelot wheel number in `1..=12`, shared by `8A`/`8B` relative keys.
    pub fn camelot_number(self) -> u8 {
        (self.fifths_position() + 7) % 12 + 1
    }

    /// Camelot wheel notation, e.g. `8A` for A minor and `8B` for C major.
    pub fn camelot(self) -> String {
        let number = self.camelot_number();
        let letter = if self.is_minor() { 'A' } else { 'B' };
        format!("{number}{letter}")
    }

    /// Harmonic relationship to a reference key on the Camelot wheel.
    ///
    /// `Exact` is the same key, `Relative` swaps A/B at the same number, and `Adjacent`
    /// steps ±1 number on the same letter with 12↔1 wrap. Diagonal moves are `None`.
    pub fn harmonic_match(self, reference: Self) -> HarmonicMatch {
        if self == reference {
            return HarmonicMatch::Exact;
        }
        let (number, reference_number) = (
            i16::from(self.camelot_number()),
            i16::from(reference.camelot_number()),
        );
        if number == reference_number && self.is_minor() != reference.is_minor() {
            return HarmonicMatch::Relative;
        }
        if self.is_minor() == reference.is_minor() {
            let distance = (number - reference_number).abs();
            if distance == 1 || distance == 11 {
                return HarmonicMatch::Adjacent;
            }
        }
        HarmonicMatch::None
    }

    /// Open Key notation, e.g. `1m` for A minor and `1d` for C major.
    pub fn open_key(self) -> String {
        let number = self.fifths_position() + 1;
        let letter = if self.is_minor() { 'm' } else { 'd' };
        format!("{number}{letter}")
    }

    pub fn notation(self, notation: KeyNotation) -> String {
        match notation {
            KeyNotation::Standard => self.standard(),
            KeyNotation::Camelot => self.camelot(),
            KeyNotation::OpenKey => self.open_key(),
        }
    }

    /// Parse standard (`Am`), Camelot (`8A`) or Open Key (`1m`) notation.
    ///
    /// Note names accept `#`/`♯` and `b`/`♭`; major, minor, maj and min suffixes are accepted.
    pub fn parse(text: &str) -> Option<Self> {
        let compact = text
            .trim()
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect::<String>();
        if compact.is_empty() {
            return None;
        }

        // Wheel notation always starts with a number: 1..=12 followed by one letter.
        if compact.as_bytes()[0].is_ascii_digit() {
            let last = compact.chars().next_back()?;
            let number = compact[..compact.len() - last.len_utf8()]
                .parse::<u8>()
                .ok()?;
            if (1..=12).contains(&number) {
                return Self::from_wheel(number, last.to_ascii_lowercase());
            }
        }

        let lower = compact.to_ascii_lowercase();
        let (note, minor) = if let Some(note) = lower.strip_suffix("major") {
            (note, false)
        } else if let Some(note) = lower.strip_suffix("maj") {
            (note, false)
        } else if let Some(note) = lower.strip_suffix("minor") {
            (note, true)
        } else if let Some(note) = lower.strip_suffix("min") {
            (note, true)
        } else if let Some(note) = lower.strip_suffix('m') {
            (note, true)
        } else {
            (lower.as_str(), false)
        };
        let tonic = parse_note(note)?;
        Some(if minor {
            Self::minor(tonic)
        } else {
            Self::major(tonic)
        })
    }

    fn fifths_position(self) -> u8 {
        match self {
            Self::Major(tonic) => FIFTHS_FROM_C[(tonic % 12) as usize],
            // The relative major is three semitones above the minor tonic.
            Self::Minor(tonic) => FIFTHS_FROM_C[((tonic + 3) % 12) as usize],
        }
    }

    fn from_fifths(fifths: u8, major: bool) -> Self {
        let relative_major = PC_AT_FIFTHS[(fifths % 12) as usize];
        if major {
            Self::major(relative_major)
        } else {
            Self::minor((relative_major + 9) % 12)
        }
    }

    fn from_wheel(number: u8, letter: char) -> Option<Self> {
        let (fifths, major) = match letter {
            // Camelot: 8A = A minor, 8B = C major.
            'a' => ((number + 4) % 12, false),
            'b' => ((number + 4) % 12, true),
            // Open Key: 1m = A minor, 1d = C major.
            'm' => (number - 1, false),
            'd' => (number - 1, true),
            _ => return None,
        };
        Some(Self::from_fifths(fifths, major))
    }
}

impl fmt::Display for MusicalKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.standard())
    }
}

fn parse_note(note: &str) -> Option<u8> {
    let mut characters = note.chars();
    let base = match characters.next()?.to_ascii_lowercase() {
        'c' => 0,
        'd' => 2,
        'e' => 4,
        'f' => 5,
        'g' => 7,
        'a' => 9,
        'b' => 11,
        _ => return None,
    };
    let mut pitch_class = base;
    for accidental in characters {
        pitch_class = match accidental {
            '#' | '♯' => pitch_class + 1,
            'b' | '♭' => pitch_class + 11,
            _ => return None,
        };
    }
    Some(pitch_class % 12)
}

/// The notation a crate row or deck readout uses. This is a UI preference, not audio state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyNotation {
    #[default]
    Standard,
    Camelot,
    OpenKey,
}

impl KeyNotation {
    pub const ALL: [KeyNotation; 3] = [
        KeyNotation::Standard,
        KeyNotation::Camelot,
        KeyNotation::OpenKey,
    ];

    pub fn label(self) -> &'static str {
        match self {
            KeyNotation::Standard => "STANDARD",
            KeyNotation::Camelot => "CAMELOT",
            KeyNotation::OpenKey => "OPEN KEY",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            KeyNotation::Standard => "STD",
            KeyNotation::Camelot => "CAM",
            KeyNotation::OpenKey => "OPEN",
        }
    }

    pub fn next(self) -> Self {
        match self {
            KeyNotation::Standard => KeyNotation::Camelot,
            KeyNotation::Camelot => KeyNotation::OpenKey,
            KeyNotation::OpenKey => KeyNotation::Standard,
        }
    }
}

// ── Tempo and beat grid ───────────────────────────────────────────────────────────────────

/// Per-track tempo octave correction. Dub, steppers and 140 BPM bass music often analyze at
/// half or double the tempo a DJ counts, so the correction is stored with the analysis instead
/// of editing the measured BPM.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BpmMultiplier {
    Half,
    #[default]
    Normal,
    Double,
}

impl BpmMultiplier {
    pub fn factor(self) -> f64 {
        match self {
            BpmMultiplier::Half => 0.5,
            BpmMultiplier::Normal => 1.0,
            BpmMultiplier::Double => 2.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BpmMultiplier::Half => "×0.5",
            BpmMultiplier::Normal => "×1",
            BpmMultiplier::Double => "×2",
        }
    }

    /// Normal → double → half → normal, matching a single BPM toggle button.
    pub fn cycle(self) -> Self {
        match self {
            BpmMultiplier::Normal => BpmMultiplier::Double,
            BpmMultiplier::Double => BpmMultiplier::Half,
            BpmMultiplier::Half => BpmMultiplier::Normal,
        }
    }
}

/// Whether a beat grid is exactly described by `bpm` + `first_beat_seconds`.
///
/// Constant grids keep the derived `beats`/`downbeats`/`bars` vectors in memory for Phase 2,
/// but their JSON representation omits them. They are reconstructed from the BPM and anchor on
/// load. Variable grids keep their full timing arrays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BeatGridKind {
    Constant,
    #[default]
    Variable,
}

/// A beat grid in seconds from the start of the decoded track.
///
/// `bpm` plus `first_beat_seconds` describes a constant grid. `beats`, `downbeats` and `bars`
/// carry full imported or analyzed times when the grid varies. Phase 1 persists those arrays
/// only for variable grids so a large Rekordbox/Serato import does not bloat `library.db`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeatGrid {
    pub bpm: f64,
    pub first_beat_seconds: f64,
    pub beats: Vec<f64>,
    pub downbeats: Vec<f64>,
    pub bars: Vec<f64>,
    pub kind: BeatGridKind,
}

impl BeatGrid {
    /// A constant-tempo grid anchored at `first_beat_seconds`.
    pub fn constant(bpm: f64, first_beat_seconds: f64) -> Option<Self> {
        if !is_valid_bpm(bpm) || !first_beat_seconds.is_finite() {
            return None;
        }
        Some(Self {
            bpm,
            first_beat_seconds,
            kind: BeatGridKind::Constant,
            ..Self::default()
        })
    }

    /// A variable-tempo grid with explicit beat/downbeat/bar times.
    pub fn variable(
        bpm: f64,
        first_beat_seconds: f64,
        beats: Vec<f64>,
        downbeats: Vec<f64>,
        bars: Vec<f64>,
    ) -> Self {
        Self {
            bpm,
            first_beat_seconds,
            beats,
            downbeats,
            bars,
            kind: BeatGridKind::Variable,
        }
    }

    pub fn is_constant(&self) -> bool {
        self.kind == BeatGridKind::Constant
    }

    pub fn mark_constant(&mut self) {
        self.kind = BeatGridKind::Constant;
    }

    pub fn mark_variable(&mut self) {
        self.kind = BeatGridKind::Variable;
    }

    pub fn is_empty(&self) -> bool {
        self.beats.is_empty()
            && self.downbeats.is_empty()
            && self.bars.is_empty()
            && !is_valid_bpm(self.bpm)
    }

    pub fn beat_interval_seconds(&self) -> Option<f64> {
        if is_valid_bpm(self.bpm) {
            return Some(60.0 / self.bpm);
        }
        let (first, last) = (self.beats.first()?, self.beats.last()?);
        let intervals = self.beats.len().checked_sub(1)?;
        if intervals == 0 || !first.is_finite() || !last.is_finite() {
            return None;
        }
        let interval = (last - first) / intervals as f64;
        (interval > 0.0 && interval.is_finite()).then_some(interval)
    }

    /// The nearest beat to `seconds`, using the explicit beat list when present and the
    /// constant BPM anchor otherwise.
    pub fn nearest_beat_seconds(&self, seconds: f64) -> Option<f64> {
        if !seconds.is_finite() {
            return None;
        }
        if !self.beats.is_empty() {
            let index = self.beats.partition_point(|beat| *beat <= seconds);
            return match (index.checked_sub(1), self.beats.get(index)) {
                (Some(previous), Some(next)) => {
                    let previous = self.beats[previous];
                    if (seconds - previous).abs() <= (next - seconds).abs() {
                        Some(previous)
                    } else {
                        Some(*next)
                    }
                }
                (Some(previous), None) => self.beats.get(previous).copied(),
                (None, Some(next)) => Some(*next),
                (None, None) => None,
            };
        }
        let interval = self.beat_interval_seconds()?;
        if !self.first_beat_seconds.is_finite() {
            return None;
        }
        let offset = ((seconds - self.first_beat_seconds) / interval).round();
        Some(self.first_beat_seconds + offset * interval)
    }

    /// Beats per bar implied by the first two downbeats, falling back to four.
    pub fn beats_per_bar(&self) -> f64 {
        let interval = self
            .beat_interval_seconds()
            .filter(|interval| *interval > 0.0);
        if let (Some(first), Some(second), Some(interval)) =
            (self.downbeats.first(), self.downbeats.get(1), interval)
        {
            let bars = ((second - first) / interval).round();
            if bars >= 1.0 {
                return bars;
            }
        }
        4.0
    }
}

fn is_variable_kind(kind: &BeatGridKind) -> bool {
    *kind == BeatGridKind::Variable
}

/// Serialization view that drops the derived arrays for constant grids and empty arrays for
/// every grid.
#[derive(Serialize)]
struct BeatGridSer<'a> {
    bpm: f64,
    first_beat_seconds: f64,
    #[serde(skip_serializing_if = "is_variable_kind")]
    kind: BeatGridKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    beats: Option<&'a [f64]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    downbeats: Option<&'a [f64]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bars: Option<&'a [f64]>,
}

impl Serialize for BeatGrid {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let derived = self.is_constant();
        BeatGridSer {
            bpm: self.bpm,
            first_beat_seconds: self.first_beat_seconds,
            kind: self.kind,
            beats: (!derived && !self.beats.is_empty()).then_some(self.beats.as_slice()),
            downbeats: (!derived && !self.downbeats.is_empty())
                .then_some(self.downbeats.as_slice()),
            bars: (!derived && !self.bars.is_empty()).then_some(self.bars.as_slice()),
        }
        .serialize(serializer)
    }
}

#[derive(Deserialize)]
struct BeatGridDe {
    #[serde(default)]
    bpm: f64,
    #[serde(default)]
    first_beat_seconds: f64,
    #[serde(default)]
    kind: BeatGridKind,
    #[serde(default)]
    beats: Option<Vec<f64>>,
    #[serde(default)]
    downbeats: Option<Vec<f64>>,
    #[serde(default)]
    bars: Option<Vec<f64>>,
}

impl<'de> Deserialize<'de> for BeatGrid {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = BeatGridDe::deserialize(deserializer)?;
        Ok(Self {
            bpm: raw.bpm,
            first_beat_seconds: raw.first_beat_seconds,
            beats: raw.beats.unwrap_or_default(),
            downbeats: raw.downbeats.unwrap_or_default(),
            bars: raw.bars.unwrap_or_default(),
            kind: raw.kind,
        })
    }
}

// ── Cues, analysis and fingerprint ────────────────────────────────────────────────────────

/// One imported or user-placed hot cue. `color` is packed `0xRRGGBB`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HotCue {
    #[serde(default)]
    pub index: u8,
    #[serde(default)]
    pub position_seconds: f64,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
}

/// Where a `TrackAnalysis` came from. Used for diagnostics and the drawer status line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisSource {
    #[default]
    Unknown,
    Tags,
    Import,
    Audio,
}

impl AnalysisSource {
    pub fn label(self) -> &'static str {
        match self {
            AnalysisSource::Unknown => "NONE",
            AnalysisSource::Tags => "TAGS",
            AnalysisSource::Import => "IMPORT",
            AnalysisSource::Audio => "AUDIO",
        }
    }
}

/// Cheap file identity used to invalidate cached analysis. Size catches almost every edit;
/// modification time covers same-size rewrites.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileFingerprint {
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub modified_unix_ms: Option<u64>,
}

impl FileFingerprint {
    pub fn from_path(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        Some(Self::from_metadata(&metadata))
    }

    pub fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        let modified_unix_ms = metadata
            .modified()
            .ok()
            .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64);
        Self {
            size: metadata.len(),
            modified_unix_ms,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0 && self.modified_unix_ms.is_none()
    }

    pub fn matches(&self, path: &Path) -> bool {
        !self.is_empty() && Self::from_path(path).is_some_and(|current| current == *self)
    }
}

/// Normalized in-memory cache key for a track path.
///
/// This is a pure string identity and never touches the filesystem, so it is safe to call while
/// rendering the crate drawer. Backslashes and forward slashes are unified, repeated separators
/// are collapsed, trailing separators are trimmed except for filesystem roots, and Windows keys
/// are case-folded. POSIX paths keep their case because those filesystems are case-sensitive.
pub fn path_cache_key(path: &Path) -> String {
    normalize_path_key(&path.to_string_lossy())
}

pub fn normalize_path_key(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let mut normalized = String::with_capacity(raw.len());
    let mut previous_slash = false;
    for character in raw.chars() {
        let character = if character == '\\' { '/' } else { character };
        if character == '/' {
            // Keep a leading `//` so UNC paths remain recognisable; collapse any further run.
            if previous_slash && normalized.len() != 1 {
                continue;
            }
            previous_slash = true;
            normalized.push('/');
        } else {
            previous_slash = false;
            normalized.push(character);
        }
    }
    let is_root = normalized == "/"
        || (normalized.len() == 3
            && normalized.as_bytes()[1] == b':'
            && normalized.as_bytes()[2] == b'/');
    if !is_root {
        while normalized.len() > 1 && normalized.ends_with('/') {
            normalized.pop();
        }
    }
    #[cfg(windows)]
    {
        normalized = normalized.to_lowercase();
    }
    normalized
}

/// One cached analysis entry. The fingerprint is the validity token; `path` is the lookup index.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CachedTrackAnalysis {
    #[serde(default)]
    pub path: PathBuf,
    #[serde(default)]
    pub fingerprint: FileFingerprint,
    #[serde(default)]
    pub analysis: TrackAnalysis,
}

/// Shared analysis cache for both decks.
///
/// Persisted in `library.db` by the library worker. Every lookup here is a pure in-memory map
/// operation. Fingerprint reads (`std::fs::metadata`) happen only at scan, import and track-load
/// boundaries, never from `analysis_for_path` / `analysis_for_virtual` or Rune rendering.
///
/// The map lives behind an `Arc` and each entry is its own `Arc`, so cloning the cache into a
/// persistence snapshot is O(1) and the first write after a save copies map pointers, not beat
/// grids. Writes use `Arc::make_mut` at both levels, so an entry untouched since the last snapshot
/// stays pointer-equal and the persistence diff can skip it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackAnalysisCache {
    entries: Arc<BTreeMap<String, Arc<CachedTrackAnalysis>>>,
}

impl Serialize for TrackAnalysisCache {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        // serde's `rc` feature is not enabled, so write the map by hand (same wire format).
        serializer.collect_map(
            self.entries
                .iter()
                .map(|(key, entry)| (key, entry.as_ref())),
        )
    }
}

impl<'de> Deserialize<'de> for TrackAnalysisCache {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = BTreeMap::<String, CachedTrackAnalysis>::deserialize(deserializer)?;
        let mut entries = BTreeMap::new();
        for (raw_key, mut entry) in raw {
            let path = if entry.path.as_os_str().is_empty() {
                PathBuf::from(&raw_key)
            } else {
                entry.path.clone()
            };
            entry.path = path.clone();
            let key = path_cache_key(&path);
            match entries.entry(key) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(entry);
                }
                std::collections::btree_map::Entry::Occupied(mut slot) => {
                    // Differently cased / slash-variant keys collapse into one entry.
                    let existing = slot.get_mut();
                    existing.analysis.fill_missing_from(&entry.analysis);
                    if existing.fingerprint.is_empty() && !entry.fingerprint.is_empty() {
                        existing.fingerprint = entry.fingerprint;
                        existing.analysis.fingerprint = entry.fingerprint;
                    }
                }
            }
        }
        Ok(Self {
            entries: Arc::new(
                entries
                    .into_iter()
                    .map(|(key, entry)| (key, Arc::new(entry)))
                    .collect(),
            ),
        })
    }
}

impl TrackAnalysisCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> impl Iterator<Item = &CachedTrackAnalysis> {
        self.entries.values().map(Arc::as_ref)
    }

    pub fn get_entry(&self, path: &Path) -> Option<&CachedTrackAnalysis> {
        self.entries.get(&path_cache_key(path)).map(Arc::as_ref)
    }

    /// Pure in-memory lookup. No `stat` call.
    pub fn get(&self, path: &Path) -> Option<&TrackAnalysis> {
        self.get_entry(path).map(|entry| &entry.analysis)
    }

    /// Mutable lookup for UI actions such as the 0.5x/2x BPM override.
    pub fn get_mut(&mut self, path: &Path) -> Option<&mut TrackAnalysis> {
        let key = path_cache_key(path);
        if !self.entries.contains_key(&key) {
            return None;
        }
        let entry = Arc::make_mut(&mut self.entries).get_mut(&key)?;
        Some(&mut Arc::make_mut(entry).analysis)
    }

    pub fn fingerprint(&self, path: &Path) -> Option<FileFingerprint> {
        self.get_entry(path).map(|entry| entry.fingerprint)
    }

    /// Pure fingerprint comparison against an already-read value. No `stat` call.
    pub fn is_current(&self, path: &Path, fingerprint: FileFingerprint) -> bool {
        self.get_entry(path)
            .is_some_and(|entry| entry.fingerprint == fingerprint)
    }

    pub fn insert(
        &mut self,
        path: PathBuf,
        fingerprint: FileFingerprint,
        mut analysis: TrackAnalysis,
    ) {
        analysis.fingerprint = fingerprint;
        let key = path_cache_key(&path);
        Arc::make_mut(&mut self.entries).insert(
            key,
            Arc::new(CachedTrackAnalysis {
                path,
                fingerprint,
                analysis,
            }),
        );
    }

    pub fn insert_analysis(&mut self, path: PathBuf, analysis: TrackAnalysis) {
        let fingerprint = analysis.fingerprint;
        self.insert(path, fingerprint, analysis);
    }

    /// Merges a new analysis into an existing cache entry. The incoming BPM/key/grid win where
    /// present, while missing imported fields, hot cues and a user 0.5x/2x override survive.
    pub fn merge_analysis(
        &mut self,
        path: PathBuf,
        fingerprint: FileFingerprint,
        mut analysis: TrackAnalysis,
    ) {
        let key = path_cache_key(&path);
        if let Some(existing) = self.entries.get(&key) {
            analysis.fill_missing_from(&existing.analysis);
            analysis.bpm_multiplier = existing.analysis.bpm_multiplier;
            // User-managed classification fields must survive background audio analysis.
            if existing.analysis.genre.is_some() && analysis.genre.is_none() {
                analysis.genre = existing.analysis.genre.clone();
            }
            if existing.analysis.riddim.is_some() {
                analysis.riddim = existing.analysis.riddim.clone();
            }
            if !existing.analysis.tags.is_empty() {
                analysis.tags = existing.analysis.tags.clone();
            }
        }
        self.insert(path, fingerprint, analysis);
    }

    /// Stores user-managed genre, riddim and tags for `path`, creating a default analysis entry
    /// when the track has not been analyzed yet. Values are normalized before saving.
    pub fn set_track_tags(
        &mut self,
        path: &Path,
        genre: Option<String>,
        riddim: Option<String>,
        tags: Vec<String>,
    ) {
        if path.as_os_str().is_empty() {
            return;
        }
        let key = path_cache_key(path);
        let genre = genre.and_then(|value| normalize_tag_text(&value));
        let riddim = riddim.and_then(|value| normalize_tag_text(&value));
        let tags = normalize_tags(tags);
        let entry = Arc::make_mut(&mut self.entries)
            .entry(key)
            .or_insert_with(|| {
                Arc::new(CachedTrackAnalysis {
                    path: path.to_path_buf(),
                    fingerprint: FileFingerprint::default(),
                    analysis: TrackAnalysis::default(),
                })
            });
        let entry = Arc::make_mut(entry);
        entry.analysis.genre = genre;
        entry.analysis.riddim = riddim;
        entry.analysis.tags = tags;
    }

    pub fn remove(&mut self, path: &Path) -> Option<CachedTrackAnalysis> {
        let key = path_cache_key(path);
        if !self.entries.contains_key(&key) {
            return None;
        }
        let removed = Arc::make_mut(&mut self.entries).remove(&key)?;
        Some(Arc::try_unwrap(removed).unwrap_or_else(|shared| (*shared).clone()))
    }

    /// Call when a file's fingerprint no longer matches: drops everything derived from the audio
    /// (BPM, key, grid, cues, fingerprint). User-authored riddim and tags are not derived from
    /// the audio, so when either is set the entry survives holding only genre, riddim and tags
    /// under a default fingerprint; the next analysis merges back into it. Otherwise the entry is
    /// removed. Returns whether an entry existed.
    pub fn invalidate(&mut self, path: &Path) -> bool {
        let key = path_cache_key(path);
        let Some(existing) = self.entries.get(&key) else {
            return false;
        };
        let kept = &existing.analysis;
        if kept.riddim.is_none() && kept.tags.is_empty() {
            Arc::make_mut(&mut self.entries).remove(&key);
            return true;
        }
        let analysis = TrackAnalysis {
            genre: kept.genre.clone(),
            riddim: kept.riddim.clone(),
            tags: kept.tags.clone(),
            ..TrackAnalysis::default()
        };
        let entry = Arc::new(CachedTrackAnalysis {
            path: existing.path.clone(),
            fingerprint: FileFingerprint::default(),
            analysis,
        });
        Arc::make_mut(&mut self.entries).insert(key, entry);
        true
    }

    /// Removes cached analyses whose normalized path is not referenced by either crate or a
    /// loaded deck track. Pure in-memory work; returns the number of removed entries.
    pub fn prune_unreferenced<'a>(
        &mut self,
        referenced: impl IntoIterator<Item = &'a Path>,
    ) -> usize {
        let keep: HashSet<String> = referenced.into_iter().map(path_cache_key).collect();
        if self.entries.keys().all(|key| keep.contains(key)) {
            return 0;
        }
        let entries = Arc::make_mut(&mut self.entries);
        let before = entries.len();
        entries.retain(|key, _| keep.contains(key));
        before - entries.len()
    }

    /// Moves cached analyses to their new paths and fingerprints. Applying the same moves again
    /// changes nothing.
    pub fn move_tracks(&mut self, moves: &[TrackMove]) {
        for track_move in moves {
            let old_key = path_cache_key(&track_move.old);
            let new_key = path_cache_key(&track_move.new);
            let Some(entry) = Arc::make_mut(&mut self.entries).remove(&old_key) else {
                continue;
            };
            let mut cached = Arc::try_unwrap(entry).unwrap_or_else(|shared| (*shared).clone());
            cached.path = track_move.new.clone();
            cached.fingerprint = track_move.fingerprint;
            cached.analysis.fingerprint = track_move.fingerprint;
            Arc::make_mut(&mut self.entries).insert(new_key, Arc::new(cached));
        }
    }

    pub fn clear(&mut self) {
        self.entries = Arc::new(BTreeMap::new());
    }
}

/// Everything Phase 1 knows about a track's musical metadata.
///
/// `bpm` is the measured/imported value; the effective display tempo is
/// [`Self::effective_bpm`], which applies [`Self::bpm_multiplier`]. `downbeat_offset` is the
/// seconds from the track start to the first downbeat, so Phase 2 can align beat phase without
/// re-deriving it from the grid.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackAnalysis {
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub bpm_confidence: f32,
    #[serde(default)]
    pub beat_grid: Option<BeatGrid>,
    #[serde(default)]
    pub hot_cues: Vec<HotCue>,
    #[serde(default)]
    pub key: Option<MusicalKey>,
    #[serde(default)]
    pub key_confidence: f32,
    #[serde(default)]
    pub bpm_multiplier: BpmMultiplier,
    #[serde(default)]
    pub downbeat_offset: f64,
    /// The user moved this grid or its downbeat by hand.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub grid_edited: bool,
    #[serde(default)]
    pub fingerprint: FileFingerprint,
    #[serde(default)]
    pub source: AnalysisSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub riddim: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

impl TrackAnalysis {
    pub fn new(fingerprint: FileFingerprint) -> Self {
        Self {
            fingerprint,
            ..Self::default()
        }
    }

    pub fn set_bpm(&mut self, bpm: f64, confidence: f32) {
        if is_valid_bpm(bpm) {
            self.bpm = Some(bpm);
            self.bpm_confidence = confidence.clamp(0.0, 1.0);
        } else {
            self.bpm = None;
            self.bpm_confidence = 0.0;
        }
    }

    pub fn set_key(&mut self, key: MusicalKey, confidence: f32) {
        self.key = Some(key);
        self.key_confidence = confidence.clamp(0.0, 1.0);
    }

    pub fn effective_bpm(&self) -> Option<f64> {
        self.bpm
            .filter(|bpm| is_valid_bpm(*bpm))
            .map(|bpm| bpm * self.bpm_multiplier.factor())
    }

    /// Move by whole beats while preserving fractional position within a variable beat.
    pub fn beat_offset(&self, position: f64, beats: i32) -> Option<f64> {
        let grid = self.beat_grid.as_ref();
        if let Some(g) = grid
            && !g.is_constant()
            && g.beats.len() >= 2
        {
            let times = &g.beats;
            let index = times
                .partition_point(|t| *t <= position)
                .saturating_sub(1)
                .min(times.len() - 2);
            let span = times[index + 1] - times[index];
            if span > 0.0 {
                let target = index as f64 + (position - times[index]) / span + f64::from(beats);
                let j = (target.floor() as usize).min(times.len() - 2);
                return Some(times[j] + (target - j as f64) * (times[j + 1] - times[j]));
            }
        }
        let step = self
            .effective_bpm()
            .map(|bpm| 60.0 / bpm)
            .or_else(|| grid?.beat_interval_seconds())?;
        Some(position + step * f64::from(beats))
    }

    pub fn bpm_text(&self) -> String {
        let Some(bpm) = self.effective_bpm() else {
            return "—".to_owned();
        };
        if (bpm - bpm.round()).abs() < 0.05 {
            format!("{bpm:.0}")
        } else {
            format!("{bpm:.1}")
        }
    }

    pub fn key_text(&self, notation: KeyNotation) -> String {
        self.key
            .map_or_else(|| "—".to_owned(), |key| key.notation(notation))
    }

    /// True when the track still needs audio analysis to fill BPM, key or a beat grid.
    pub fn needs_analysis(&self) -> bool {
        self.bpm.is_none()
            || self.key.is_none()
            || self.beat_grid.as_ref().is_none_or(|grid| grid.is_empty())
    }

    pub fn cycle_bpm_multiplier(&mut self) -> BpmMultiplier {
        self.bpm_multiplier = self.bpm_multiplier.cycle();
        self.bpm_multiplier
    }

    /// Sets the bar anchor at `seconds`. Constant grids also move their beat anchor; variable
    /// grids keep their explicit beat timing and use `downbeat_offset` as the bar anchor.
    pub fn set_downbeat(&mut self, seconds: f64) -> bool {
        if !seconds.is_finite() || seconds < 0.0 {
            return false;
        }
        self.downbeat_offset = seconds;
        self.grid_edited = true;
        if let Some(grid) = self.beat_grid.as_mut()
            && (grid.is_constant() || grid.beats.is_empty())
        {
            grid.first_beat_seconds = seconds;
        }
        true
    }

    /// Shifts the whole beat grid and downbeat anchor by `delta_seconds`, returning the shift
    /// actually applied. The shift is clamped so no finite grid marker moves before 0 s and is
    /// `None` when there is no usable grid.
    pub fn nudge_beat_grid(&mut self, delta_seconds: f64) -> Option<f64> {
        if !delta_seconds.is_finite() {
            return None;
        }
        let grid = self.beat_grid.as_mut()?;
        if grid.is_empty() {
            return None;
        }
        let mut earliest = f64::INFINITY;
        let mut consider = |value: f64| {
            if value.is_finite() {
                earliest = earliest.min(value);
            }
        };
        consider(grid.first_beat_seconds);
        for &beat in &grid.beats {
            consider(beat);
        }
        for &downbeat in &grid.downbeats {
            consider(downbeat);
        }
        for &bar in &grid.bars {
            consider(bar);
        }
        if self.downbeat_offset.is_finite() {
            consider(self.downbeat_offset);
        }
        if !earliest.is_finite() {
            return None;
        }
        let applied = if delta_seconds < 0.0 && earliest >= 0.0 {
            delta_seconds.max(-earliest)
        } else {
            delta_seconds
        };
        grid.first_beat_seconds += applied;
        for beat in &mut grid.beats {
            if beat.is_finite() {
                *beat += applied;
            }
        }
        for downbeat in &mut grid.downbeats {
            if downbeat.is_finite() {
                *downbeat += applied;
            }
        }
        for bar in &mut grid.bars {
            if bar.is_finite() {
                *bar += applied;
            }
        }
        if self.downbeat_offset.is_finite() {
            self.downbeat_offset += applied;
        }
        self.grid_edited = true;
        Some(applied)
    }

    /// Returns the hot cue assigned to one of the four deck pads, if present.
    pub fn hot_cue_for_slot(&self, slot: u8) -> Option<&HotCue> {
        if slot >= HOT_CUE_SLOTS {
            return None;
        }
        self.hot_cues.iter().find(|cue| cue.index == slot)
    }

    /// Places a new unlabeled cue in an empty pad slot. Populated slots are never overwritten.
    pub fn place_hot_cue(&mut self, slot: u8, position_seconds: f64) -> bool {
        if slot >= HOT_CUE_SLOTS
            || !position_seconds.is_finite()
            || position_seconds < 0.0
            || self.hot_cue_for_slot(slot).is_some()
        {
            return false;
        }
        self.hot_cues.push(HotCue {
            index: slot,
            position_seconds,
            label: None,
            color: None,
        });
        true
    }

    /// Removes the hot cue in one pad slot. Imported cues outside slots 0..3 are preserved.
    pub fn clear_hot_cue(&mut self, slot: u8) -> bool {
        if slot >= HOT_CUE_SLOTS {
            return false;
        }
        let before = self.hot_cues.len();
        self.hot_cues.retain(|cue| cue.index != slot);
        self.hot_cues.len() != before
    }

    /// Fills fields this analysis is missing from a stronger source (for example audio analysis
    /// completing BPM/beat grid imported tags).
    pub fn fill_missing_from(&mut self, other: &Self) {
        if self.bpm.is_none()
            && let Some(bpm) = other.bpm
        {
            self.bpm = Some(bpm);
            self.bpm_confidence = other.bpm_confidence;
        }
        if self.beat_grid.as_ref().is_none_or(|grid| grid.is_empty())
            && let Some(grid) = other.beat_grid.as_ref().filter(|grid| !grid.is_empty())
        {
            self.beat_grid = Some(grid.clone());
            self.grid_edited |= other.grid_edited;
        }
        if self.key.is_none()
            && let Some(key) = other.key
        {
            self.key = Some(key);
            self.key_confidence = other.key_confidence;
        }
        if self.hot_cues.is_empty() && !other.hot_cues.is_empty() {
            self.hot_cues = other.hot_cues.clone();
        }
        if self.downbeat_offset == 0.0 && other.downbeat_offset != 0.0 {
            self.downbeat_offset = other.downbeat_offset;
        }
        if self.artist.is_none()
            && let Some(artist) = other.artist.as_ref().filter(|a| !a.trim().is_empty())
        {
            self.artist = Some(artist.clone());
        }
        if self.genre.is_none()
            && let Some(genre) = other
                .genre
                .as_ref()
                .filter(|value| !value.trim().is_empty())
        {
            self.genre = Some(genre.clone());
        }
        if self.riddim.is_none()
            && let Some(riddim) = other
                .riddim
                .as_ref()
                .filter(|value| !value.trim().is_empty())
        {
            self.riddim = Some(riddim.clone());
        }
        if self.tags.is_empty() && !other.tags.is_empty() {
            self.tags = other.tags.clone();
        }
    }
}

// ── External import tree ──────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSource {
    #[default]
    Unknown,
    Rekordbox,
    Serato,
    M3u,
    Traktor,
    EngineDj,
    VirtualDj,
    AppleMusic,
}

impl ImportSource {
    pub fn label(self) -> &'static str {
        match self {
            ImportSource::Unknown => "FILE",
            ImportSource::Rekordbox => "REKORDBOX",
            ImportSource::Serato => "SERATO",
            ImportSource::M3u => "M3U",
            ImportSource::Traktor => "TRAKTOR",
            ImportSource::EngineDj => "ENGINE DJ",
            ImportSource::VirtualDj => "VIRTUALDJ",
            ImportSource::AppleMusic => "APPLE MUSIC",
        }
    }
}

/// One track referenced by an external crate/playlist. The importer resolves and fingerprints
/// it; missing files stay in the tree so the drawer can flag them and Phase 2 can relink.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportedTrack {
    #[serde(default)]
    pub path: PathBuf,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub analysis: TrackAnalysis,
    #[serde(default)]
    pub missing: bool,
}

impl ImportedTrack {
    pub fn new(path: PathBuf) -> Self {
        let title = path.file_stem().map_or_else(
            || path.to_string_lossy().into_owned(),
            |stem| stem.to_string_lossy().into_owned(),
        );
        Self {
            path,
            title,
            ..Self::default()
        }
    }
}

/// A playlist node from Rekordbox, a Serato `%%` path component or an M3U list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportedPlaylist {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tracks: Vec<ImportedTrack>,
    #[serde(default)]
    pub children: Vec<ImportedPlaylist>,
}

impl ImportedPlaylist {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn track_count(&self) -> usize {
        self.tracks.len() + self.children.iter().map(Self::track_count).sum::<usize>()
    }

    pub fn all_tracks(&self) -> Vec<&ImportedTrack> {
        let mut tracks = self.tracks.iter().collect::<Vec<_>>();
        for child in &self.children {
            tracks.extend(child.all_tracks());
        }
        tracks
    }
}

/// The complete result of reading one external library file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportedCrate {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub source: ImportSource,
    /// The imported file or Serato library folder. Used to replace a re-imported crate rather
    /// than appending a duplicate.
    #[serde(default)]
    pub origin: Option<PathBuf>,
    #[serde(default)]
    pub playlists: Vec<ImportedPlaylist>,
    /// Non-fatal parser messages ("Skipped 2 unsupported tracks"), surfaced in the status line.
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl ImportedCrate {
    pub fn new(name: impl Into<String>, source: ImportSource) -> Self {
        Self {
            name: name.into(),
            source,
            ..Self::default()
        }
    }

    pub fn track_count(&self) -> usize {
        self.playlists
            .iter()
            .map(ImportedPlaylist::track_count)
            .sum()
    }

    pub fn missing_count(&self) -> usize {
        self.all_tracks()
            .into_iter()
            .filter(|track| track.missing)
            .count()
    }

    pub fn all_tracks(&self) -> Vec<&ImportedTrack> {
        let mut tracks = Vec::new();
        for playlist in &self.playlists {
            tracks.extend(playlist.all_tracks());
        }
        tracks
    }

    pub fn is_empty(&self) -> bool {
        self.playlists.is_empty()
    }
}

// ── Unified Library shared contracts (Phase 3) ────────────────────────────────────────────

/// Active sidebar selection in the Unified Library.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LibrarySidebarSelection {
    #[default]
    AllTracks,
    Prepare,
    CustomCrate(String),
    /// Rule-based Smart Crate, keyed by its stable `SmartCrate::id`.
    SmartCrate(String),
    ImportedCrate {
        crate_id: String,
        playlist: Vec<usize>,
    },
    Folder(PathBuf),
}

/// Sortable columns in the Unified Library track table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LibrarySortColumn {
    #[default]
    Default,
    Status,
    Title,
    Artist,
    Bpm,
    Key,
    Time,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SortDirection {
    #[default]
    Asc,
    Desc,
}

impl SortDirection {
    pub fn toggle(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }
}

/// Stable row identity in the Unified Library virtualized table.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LibraryRowId {
    Local(usize),
    Virtual {
        crate_id: String,
        playlist: Vec<usize>,
        track: usize,
    },
}

/// Cached filtered & sorted row list for O(1) virtualized table rendering.
#[derive(Clone, Debug, Default)]
pub struct LibraryViewCache {
    pub rows: Vec<LibraryRowId>,
    pub total_tracks: usize,
    pub version: u64,
}

/// Track playback / availability status badge for a library table row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LibraryTrackStatus {
    DeckA,
    DeckB,
    BothDecks,
    Missing,
    Played,
    None,
}

/// Lightweight read-only view of one row for `ui/library_table.rs`.
#[derive(Clone, Debug)]
pub struct LibraryRowView {
    pub id: LibraryRowId,
    pub key: String,
    pub path: PathBuf,
    pub status: LibraryTrackStatus,
    pub title: String,
    pub artist: String,
    pub bpm_text: String,
    pub key_text: String,
    pub harmonic: HarmonicMatch,
    pub time_text: String,
    pub missing: bool,
    pub in_prepare: bool,
}

/// Lightweight sidebar entry for custom crates, imported trees, and folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibrarySidebarItem {
    pub selection: LibrarySidebarSelection,
    pub label: String,
    pub count: usize,
    pub depth: usize,
    pub expandable: bool,
    pub expanded: bool,
}

// ── Lazy embedded album art ───────────────────────────────────────────────────────────────

const ART_MEMORY_MAX_ENTRIES: usize = 32;
const ART_MEMORY_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// Validated cover art plus the content hash key it is cached under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedArt {
    pub thumb_hash: String,
    pub art: CachedArt,
}

struct MemoryArtEntry {
    thumb_hash: String,
    art: CachedArt,
}

/// Small pure-std LRU keyed by `thumb_hash`; oldest entries sit at the front.
struct MemoryArtLru {
    entries: Vec<MemoryArtEntry>,
    total_bytes: u64,
    max_entries: usize,
    max_bytes: u64,
}

impl MemoryArtLru {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            total_bytes: 0,
            max_entries: ART_MEMORY_MAX_ENTRIES,
            max_bytes: ART_MEMORY_MAX_BYTES,
        }
    }

    fn get(&mut self, thumb_hash: &str) -> Option<ResolvedArt> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.thumb_hash == thumb_hash)?;
        let entry = self.entries.remove(index);
        let resolved = ResolvedArt {
            thumb_hash: entry.thumb_hash.clone(),
            art: entry.art.clone(),
        };
        self.entries.push(entry);
        Some(resolved)
    }

    fn insert(&mut self, thumb_hash: String, art: CachedArt) {
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.thumb_hash == thumb_hash)
        {
            let previous = self.entries.remove(index);
            self.total_bytes = self
                .total_bytes
                .saturating_sub(previous.art.bytes.len() as u64);
        }
        let bytes = art.bytes.len() as u64;
        self.entries.push(MemoryArtEntry { thumb_hash, art });
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        while self.entries.len() > self.max_entries
            || (self.total_bytes > self.max_bytes && !self.entries.is_empty())
        {
            let oldest = self.entries.remove(0);
            self.total_bytes = self
                .total_bytes
                .saturating_sub(oldest.art.bytes.len() as u64);
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

/// Lazy embedded album-art resolver: memory LRU -> disk cache by `thumb_hash` -> extract
/// embedded art -> hash -> disk write. Negative paths are remembered for the session.
pub struct ArtResolver {
    cache: ArtCache,
    memory: MemoryArtLru,
    negative: HashSet<String>,
}

impl ArtResolver {
    pub fn new(cache: ArtCache) -> Self {
        Self {
            cache,
            memory: MemoryArtLru::new(),
            negative: HashSet::new(),
        }
    }

    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        Self::new(ArtCache::with_root(root))
    }

    pub fn cache(&self) -> &ArtCache {
        &self.cache
    }

    /// Memory LRU then disk cache by known `thumb_hash`; never touches the audio file.
    pub fn lookup(&mut self, thumb_hash: &str) -> Option<ResolvedArt> {
        if thumb_hash.is_empty() {
            return None;
        }
        if let Some(found) = self.memory.get(thumb_hash) {
            return Some(found);
        }
        let art = self.cache.get(thumb_hash)?;
        self.memory.insert(thumb_hash.to_owned(), art.clone());
        Some(ResolvedArt {
            thumb_hash: thumb_hash.to_owned(),
            art,
        })
    }

    /// Resolves cover art lazily. Known-negative paths short-circuit before any cache or file
    /// read; otherwise a known `thumb_hash` is looked up in memory/disk before the audio file is
    /// opened, and only a cache miss falls back to embedded tag extraction.
    pub fn resolve(&mut self, path: &Path, known_thumb_hash: Option<&str>) -> Option<ResolvedArt> {
        let path_key = path_cache_key(path);
        if self.negative.contains(&path_key) {
            return None;
        }
        if let Some(thumb_hash) = known_thumb_hash.filter(|hash| !hash.is_empty())
            && let Some(found) = self.lookup(thumb_hash)
        {
            return Some(found);
        }
        let Some(art) = extract_embedded_art(path) else {
            self.negative.insert(path_key);
            return None;
        };
        let thumb_hash = art_thumb_hash(&art.bytes);
        let _ = self.cache.put(&thumb_hash, &art.bytes);
        self.memory.insert(thumb_hash.clone(), art.clone());
        Some(ResolvedArt { thumb_hash, art })
    }

    pub fn is_negative(&self, path: &Path) -> bool {
        self.negative.contains(&path_cache_key(path))
    }

    pub fn clear(&mut self) {
        self.memory.clear();
        self.negative.clear();
    }
}

/// Extracts, validates and normalizes the preferred embedded picture from `path` using lofty.
///
/// Front-cover pictures win; any other valid picture is used as a fallback. Empty, unrecognized
/// or oversized payloads are skipped. Open/parse errors return `None` and never panic.
pub fn extract_embedded_art(path: &Path) -> Option<CachedArt> {
    let probe = Probe::open(path)
        .ok()?
        .options(ParseOptions::new().parsing_mode(ParsingMode::BestAttempt))
        .guess_file_type()
        .ok()?;
    let tagged = probe.read().ok()?;
    let mut pictures: Vec<&Picture> = tagged
        .tags()
        .iter()
        .flat_map(|tag| tag.pictures().iter())
        .collect();
    pictures.sort_by_key(|picture| picture.pic_type() != PictureType::CoverFront);
    pictures
        .into_iter()
        .find_map(|picture| normalize_art_bytes(picture.data()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::art_cache::{ArtFormat, MAX_ART_BYTES};

    fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "slktr-meta-{name}-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        ));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn keys_bpm_windows_and_multipliers() {
        {
            // Keys convert between notations and parse back.
            for (key, standard, camelot, open_key) in [
                (MusicalKey::major(0), "C", "8B", "1d"),
                (MusicalKey::minor(9), "Am", "8A", "1m"),
                (MusicalKey::major(7), "G", "9B", "2d"),
                (MusicalKey::minor(4), "Em", "9A", "2m"),
            ] {
                assert_eq!(key.notation(KeyNotation::Standard), standard);
                assert_eq!(key.notation(KeyNotation::Camelot), camelot);
                assert_eq!(key.notation(KeyNotation::OpenKey), open_key);
            }
            for tonic in 0..12 {
                for key in [MusicalKey::major(tonic), MusicalKey::minor(tonic)] {
                    for notation in KeyNotation::ALL {
                        let text = key.notation(notation);
                        assert_eq!(MusicalKey::parse(&text), Some(key), "{text}");
                    }
                }
            }
            for (text, expected) in [
                ("a minor", Some(MusicalKey::minor(9))),
                ("8a", Some(MusicalKey::minor(9))),
                ("C major", Some(MusicalKey::major(0))),
                ("F#m", Some(MusicalKey::minor(6))),
                ("Gb", Some(MusicalKey::major(6))),
                ("B♭m", Some(MusicalKey::minor(10))),
                ("13A", None),
                ("H", None),
                ("", None),
            ] {
                assert_eq!(MusicalKey::parse(text), expected, "{text:?}");
            }
            assert_eq!(KeyNotation::Standard.next(), KeyNotation::Camelot);
            assert_eq!(KeyNotation::Camelot.next(), KeyNotation::OpenKey);
            assert_eq!(KeyNotation::OpenKey.next(), KeyNotation::Standard);
        }
        {
            // Harmonic match classifies all keys symmetrically with wheel wrap.
            let all_keys = (0..12)
                .flat_map(|tonic| [MusicalKey::major(tonic), MusicalKey::minor(tonic)])
                .collect::<Vec<_>>();
            assert_eq!(all_keys.len(), 24);

            for &reference in &all_keys {
                let reference_number = i16::from(reference.camelot_number());
                for &candidate in &all_keys {
                    let candidate_number = i16::from(candidate.camelot_number());
                    let expected = if candidate == reference {
                        HarmonicMatch::Exact
                    } else if candidate_number == reference_number
                        && candidate.is_minor() != reference.is_minor()
                    {
                        HarmonicMatch::Relative
                    } else if candidate.is_minor() == reference.is_minor()
                        && matches!((candidate_number - reference_number).abs(), 1 | 11)
                    {
                        HarmonicMatch::Adjacent
                    } else {
                        HarmonicMatch::None
                    };
                    assert_eq!(
                        candidate.harmonic_match(reference),
                        expected,
                        "{} against {}",
                        candidate.camelot(),
                        reference.camelot()
                    );
                    assert_eq!(
                        reference.harmonic_match(candidate),
                        expected,
                        "harmony must be symmetric: {} vs {}",
                        reference.camelot(),
                        candidate.camelot()
                    );
                }
            }

            // Relative A/B pairs share the wheel number.
            let a_minor = MusicalKey::parse("8A").unwrap();
            let c_major = MusicalKey::parse("8B").unwrap();
            assert_eq!(a_minor.harmonic_match(c_major), HarmonicMatch::Relative);

            // ±1 steps wrap 12↔1 on both letters.
            for (left, right) in [("12A", "1A"), ("12B", "1B")] {
                let left = MusicalKey::parse(left).unwrap();
                let right = MusicalKey::parse(right).unwrap();
                assert_eq!(left.harmonic_match(right), HarmonicMatch::Adjacent);
                assert_eq!(right.harmonic_match(left), HarmonicMatch::Adjacent);
            }
            // Diagonal moves are not compatible under the approved rule.
            assert_eq!(
                MusicalKey::parse("8A")
                    .unwrap()
                    .harmonic_match(MusicalKey::parse("7B").unwrap()),
                HarmonicMatch::None
            );
            assert_eq!(
                MusicalKey::parse("12A")
                    .unwrap()
                    .harmonic_match(MusicalKey::parse("1B").unwrap()),
                HarmonicMatch::None
            );
            assert!(HarmonicMatch::Exact.is_compatible());
            assert!(!HarmonicMatch::None.is_compatible());
        }
        {
            // Bpm window matches straight half and double time with boundaries.
            // Straight tempo, including inclusive ±6% edges.
            assert!(bpm_matches_window(140.0, 140.0, 6.0));
            assert!(bpm_matches_window(131.6, 140.0, 6.0));
            assert!(bpm_matches_window(148.4, 140.0, 6.0));
            assert!(!bpm_matches_window(131.59, 140.0, 6.0));
            assert!(!bpm_matches_window(148.41, 140.0, 6.0));

            // Half-time dubplate against a double-time master, and 174 against 87.
            assert!(bpm_matches_window(70.0, 140.0, 6.0));
            assert!(bpm_matches_window(65.8, 140.0, 6.0));
            assert!(bpm_matches_window(74.2, 140.0, 6.0));
            assert!(!bpm_matches_window(74.3, 140.0, 6.0));
            assert!(bpm_matches_window(174.0, 87.0, 6.0));
            assert!(bpm_matches_window(87.0, 174.0, 6.0));
            assert!(bpm_matches_window(280.0, 140.0, 6.0));
            assert!(bpm_matches_window(70.0, 140.0, 0.0));
            assert!(!bpm_matches_window(70.1, 140.0, 0.0));

            // Invalid inputs never match.
            for (track, reference, tolerance) in [
                (f64::NAN, 140.0, 6.0),
                (140.0, f64::INFINITY, 6.0),
                (0.0, 140.0, 6.0),
                (-140.0, 140.0, 6.0),
                (140.0, 0.0, 6.0),
                (140.0, 140.0, -1.0),
                (140.0, 140.0, f64::NAN),
            ] {
                assert!(!bpm_matches_window(track, reference, tolerance));
            }
        }
        {
            // Bpm multiplier override cycles and applies to effective tempo.
            let mut analysis = TrackAnalysis::default();
            analysis.set_bpm(140.0, 0.9);
            assert_eq!(analysis.effective_bpm(), Some(140.0));
            assert_eq!(analysis.bpm_text(), "140");

            assert_eq!(analysis.bpm_multiplier, BpmMultiplier::Normal);
            assert_eq!(analysis.cycle_bpm_multiplier(), BpmMultiplier::Double);
            assert_eq!(analysis.effective_bpm(), Some(280.0));
            assert_eq!(analysis.cycle_bpm_multiplier(), BpmMultiplier::Half);
            assert_eq!(analysis.effective_bpm(), Some(70.0));
            assert_eq!(analysis.cycle_bpm_multiplier(), BpmMultiplier::Normal);
            assert_eq!(analysis.effective_bpm(), Some(140.0));

            analysis.set_bpm(0.0, 1.0);
            assert_eq!(analysis.bpm, None, "zero BPM should be treated as absent");
            assert_eq!(analysis.bpm_text(), "—");
        }
    }

    #[test]
    fn beat_grid_and_hot_cue_edits_round_trip() {
        {
            // Beat grid nearest beat uses constant anchor and explicit beats.
            let grid = BeatGrid::constant(120.0, 0.25).unwrap();
            assert_eq!(grid.beat_interval_seconds(), Some(0.5));
            assert_eq!(grid.nearest_beat_seconds(2.26), Some(2.25));
            assert_eq!(grid.beats_per_bar(), 4.0);

            let explicit = BeatGrid {
                bpm: 120.0,
                first_beat_seconds: 0.0,
                beats: vec![0.0, 0.51, 1.02, 1.55],
                downbeats: vec![0.0, 2.04],
                bars: vec![0.0],
                kind: BeatGridKind::Variable,
            };
            assert_eq!(explicit.nearest_beat_seconds(0.50), Some(0.51));
            assert_eq!(explicit.nearest_beat_seconds(1.54), Some(1.55));
            assert_eq!(explicit.nearest_beat_seconds(-0.1), Some(0.0));
            let track = TrackAnalysis {
                beat_grid: Some(explicit),
                ..Default::default()
            };
            let moved = track.beat_offset(0.255, 2).unwrap();
            assert!((moved - 1.285).abs() < 1e-9);
            assert!((track.beat_offset(moved, -2).unwrap() - 0.255).abs() < 1e-9);
            let track = TrackAnalysis {
                beat_grid: Some(grid),
                ..Default::default()
            };
            assert_eq!(track.beat_offset(0.25, 4), Some(2.25));
        }
        {
            // Constant beat grids omit derived arrays from json.
            let grid = BeatGrid {
                bpm: 140.0,
                first_beat_seconds: 0.5,
                beats: vec![0.5, 0.9286, 1.3571, 1.7857],
                downbeats: vec![0.5],
                bars: vec![0.5],
                kind: BeatGridKind::Constant,
            };
            let value = serde_json::to_value(&grid).unwrap();
            assert_eq!(value["kind"], "constant");
            assert_eq!(value["bpm"], 140.0);
            assert!(value.get("beats").is_none());
            assert!(value.get("downbeats").is_none());
            assert!(value.get("bars").is_none());

            let restored: BeatGrid = serde_json::from_value(value).unwrap();
            assert!(restored.is_constant());
            assert!(restored.beats.is_empty());
            let nearest = restored.nearest_beat_seconds(1.0).unwrap();
            assert!((nearest - 0.9286).abs() < 1.0e-3);

            let variable = BeatGrid::variable(120.0, 0.0, vec![0.0, 0.51], vec![0.0], vec![0.0]);
            let value = serde_json::to_value(&variable).unwrap();
            assert_eq!(value["beats"].as_array().map(Vec::len), Some(2));
            assert!(value.get("kind").is_none(), "variable is the default kind");
            let restored: BeatGrid = serde_json::from_value(value).unwrap();
            assert_eq!(restored.kind, BeatGridKind::Variable);
            assert_eq!(restored.beats.len(), 2);

            // Old v3/late-v2 JSON without `kind` keeps explicit arrays as a variable grid.
            let old: BeatGrid = serde_json::from_str(
                r#"{"bpm":120.0,"first_beat_seconds":0.0,"beats":[0.0,0.52]}"#,
            )
            .unwrap();
            assert_eq!(old.kind, BeatGridKind::Variable);
            assert_eq!(old.beats.len(), 2);
        }
        {
            // Downbeat set moves constant anchor and variable bar anchor only.
            let mut constant = TrackAnalysis::default();
            constant.beat_grid = BeatGrid::constant(140.0, 0.5);
            constant.downbeat_offset = 0.5;
            assert!(constant.set_downbeat(1.25));
            assert_eq!(constant.downbeat_offset, 1.25);
            assert_eq!(
                constant.beat_grid.as_ref().unwrap().first_beat_seconds,
                1.25
            );
            assert!(!constant.set_downbeat(f64::NAN));
            assert!(!constant.set_downbeat(-0.1));

            let mut variable = TrackAnalysis::default();
            variable.beat_grid = Some(BeatGrid::variable(
                140.0,
                0.5,
                vec![0.5, 0.93, 1.36],
                vec![0.5, 2.21],
                vec![0.5, 2.21],
            ));
            variable.downbeat_offset = 0.5;
            assert!(variable.set_downbeat(1.75));
            assert_eq!(variable.downbeat_offset, 1.75);
            let grid = variable.beat_grid.as_ref().unwrap();
            assert_eq!(grid.first_beat_seconds, 0.5);
            assert_eq!(grid.beats, vec![0.5, 0.93, 1.36]);
            assert_eq!(grid.downbeats, vec![0.5, 2.21]);
        }
        {
            // Grid nudge shifts constant and variable phase together and clamps at zero.
            let mut constant = TrackAnalysis::default();
            let mut grid = BeatGrid::constant(120.0, 0.5).unwrap();
            grid.beats = vec![0.5, 1.0, 1.5];
            grid.downbeats = vec![0.5];
            grid.bars = vec![0.5];
            constant.beat_grid = Some(grid);
            constant.downbeat_offset = 0.5;

            assert_eq!(constant.nudge_beat_grid(-0.010), Some(-0.010));
            let grid = constant.beat_grid.as_ref().unwrap();
            assert!((grid.first_beat_seconds - 0.49).abs() < 1.0e-9);
            assert!((grid.beats[0] - 0.49).abs() < 1.0e-9);
            assert!((grid.downbeats[0] - 0.49).abs() < 1.0e-9);
            assert!((constant.downbeat_offset - 0.49).abs() < 1.0e-9);
            assert_eq!(constant.nudge_beat_grid(0.020), Some(0.020));
            assert!((constant.downbeat_offset - 0.51).abs() < 1.0e-9);

            // A shift that would push a marker before track start is reduced to land on 0 s.
            let mut edge = TrackAnalysis {
                beat_grid: BeatGrid::constant(120.0, 0.006),
                downbeat_offset: 0.006,
                ..Default::default()
            };
            assert_eq!(edge.nudge_beat_grid(-0.010), Some(-0.006));
            assert_eq!(edge.beat_grid.as_ref().unwrap().first_beat_seconds, 0.0);
            assert_eq!(edge.downbeat_offset, 0.0);
            assert_eq!(edge.nudge_beat_grid(-0.010), Some(0.0));
            assert_eq!(edge.beat_grid.as_ref().unwrap().first_beat_seconds, 0.0);

            let mut variable = TrackAnalysis::default();
            variable.beat_grid = Some(BeatGrid::variable(
                140.0,
                0.100,
                vec![0.100, 0.528],
                vec![0.100, 0.957],
                vec![0.100, 0.957],
            ));
            variable.downbeat_offset = 0.100;
            assert_eq!(variable.nudge_beat_grid(0.010), Some(0.010));
            let grid = variable.beat_grid.as_ref().unwrap();
            assert!((grid.first_beat_seconds - 0.110).abs() < 1.0e-9);
            assert!((grid.beats[0] - 0.110).abs() < 1.0e-9);
            assert!((grid.beats[1] - 0.538).abs() < 1.0e-9);
            assert!((grid.downbeats[1] - 0.967).abs() < 1.0e-9);
            assert!((grid.bars[1] - 0.967).abs() < 1.0e-9);
            assert!((variable.downbeat_offset - 0.110).abs() < 1.0e-9);

            let mut empty = TrackAnalysis::default();
            assert_eq!(empty.nudge_beat_grid(0.010), None);
            empty.beat_grid = BeatGrid::constant(120.0, 0.0);
            empty.beat_grid.as_mut().unwrap().bpm = 0.0;
            empty.beat_grid.as_mut().unwrap().first_beat_seconds = f64::NAN;
            assert_eq!(empty.nudge_beat_grid(0.010), None);
        }
        {
            // Hot cue slots preserve imported colors and validate placement.
            let mut analysis = TrackAnalysis::default();
            analysis.hot_cues.push(HotCue {
                index: 0,
                position_seconds: 1.0,
                label: None,
                color: Some(0x123456),
            });
            assert!(analysis.place_hot_cue(1, 2.0));
            let imported = analysis.hot_cue_for_slot(0).unwrap();
            assert_eq!(
                imported.color,
                Some(0x123456),
                "imported Serato/Rekordbox color survives"
            );
            let placed = analysis.hot_cue_for_slot(1).unwrap();
            assert_eq!(
                placed.color, None,
                "newly placed cues stay unset until display"
            );

            let mut analysis = TrackAnalysis::default();
            analysis.hot_cues.push(HotCue {
                index: 2,
                position_seconds: 4.5,
                label: Some("Drop".into()),
                color: Some(0x00FF88),
            });
            analysis.hot_cues.push(HotCue {
                index: 7,
                position_seconds: 9.0,
                label: Some("Outro".into()),
                color: Some(0xFF0000),
            });
            assert_eq!(
                analysis
                    .hot_cue_for_slot(2)
                    .and_then(|cue| cue.label.as_deref()),
                Some("Drop"),
                "out-of-range imported slot should still be found by index"
            );
            assert!(analysis.hot_cue_for_slot(4).is_none());

            assert!(analysis.place_hot_cue(0, 1.25));
            assert!(
                !analysis.place_hot_cue(0, 2.0),
                "populated slots stay intact"
            );
            assert!(!analysis.place_hot_cue(4, 2.0), "slot 4 is out of range");
            assert!(!analysis.place_hot_cue(1, f64::NAN), "NaN is invalid");
            assert!(!analysis.place_hot_cue(1, -1.0), "negative time is invalid");
            assert_eq!(analysis.hot_cue_for_slot(0).unwrap().position_seconds, 1.25);
            assert_eq!(analysis.hot_cue_for_slot(0).unwrap().label, None);
            assert_eq!(analysis.hot_cue_for_slot(0).unwrap().color, None);

            assert!(analysis.clear_hot_cue(2));
            assert!(!analysis.clear_hot_cue(2));
            assert!(!analysis.clear_hot_cue(4));
            assert!(analysis.hot_cue_for_slot(2).is_none());
            assert_eq!(analysis.hot_cues.len(), 2, "slot 0 and index 7 remain");
            assert_eq!(analysis.hot_cues[0].index, 7);
            assert_eq!(analysis.hot_cues[0].position_seconds, 9.0);
            assert_eq!(analysis.hot_cues[1].index, 0);
        }
        {
            // Analysis grid and hot cue edits round trip through json.
            let path = PathBuf::from("Z:/does/not/exist/edited.wav");
            let fingerprint = FileFingerprint {
                size: 321,
                modified_unix_ms: Some(1_700_000_000_000),
            };
            let mut analysis = TrackAnalysis::new(fingerprint);
            analysis.set_bpm(140.0, 0.9);
            analysis.beat_grid = BeatGrid::constant(140.0, 0.25);
            analysis.downbeat_offset = 0.25;
            assert!(analysis.place_hot_cue(0, 1.5));
            assert!(analysis.set_downbeat(0.35));
            assert_eq!(analysis.nudge_beat_grid(-0.010), Some(-0.010));

            let mut cache = TrackAnalysisCache::default();
            cache.insert(path.clone(), fingerprint, analysis.clone());
            let json = serde_json::to_string(&cache).unwrap();
            let restored: TrackAnalysisCache = serde_json::from_str(&json).unwrap();
            let restored = restored.get(&path).unwrap();
            assert_eq!(restored, &analysis);
            assert!((restored.downbeat_offset - 0.34).abs() < 1.0e-9);
            assert!(
                (restored.beat_grid.as_ref().unwrap().first_beat_seconds - 0.34).abs() < 1.0e-9
            );
            assert_eq!(restored.hot_cues.len(), 1);
            assert_eq!(restored.hot_cues[0].index, 0);
            assert_eq!(restored.hot_cues[0].position_seconds, 1.5);

            let mut full = TrackAnalysis::new(FileFingerprint {
                size: 42,
                modified_unix_ms: Some(1_700_000_000_000),
            });
            full.set_bpm(140.0, 0.75);
            full.set_key(MusicalKey::minor(9), 0.5);
            full.beat_grid = Some(BeatGrid {
                bpm: 140.0,
                first_beat_seconds: 0.1,
                beats: vec![0.1, 0.528, 0.957],
                downbeats: vec![0.1, 1.385],
                bars: vec![0.1],
                kind: BeatGridKind::Variable,
            });
            full.hot_cues.push(HotCue {
                index: 0,
                position_seconds: 0.1,
                label: Some("Intro".into()),
                color: Some(0x00FF88),
            });
            full.downbeat_offset = 0.1;
            full.source = AnalysisSource::Audio;

            let json = serde_json::to_string(&full).unwrap();
            let restored: TrackAnalysis = serde_json::from_str(&json).unwrap();
            assert_eq!(restored, full);
            assert_eq!(restored.hot_cues[0].label.as_deref(), Some("Intro"));
            assert_eq!(restored.beat_grid.unwrap().beats.len(), 3);
        }
    }

    #[test]
    fn analysis_cache_keys_merges_and_prunes() {
        {
            // Analysis needs work until bpm key and grid are present.
            let mut analysis = TrackAnalysis::default();
            assert!(analysis.needs_analysis());
            analysis.set_bpm(128.0, 0.8);
            assert!(analysis.needs_analysis());
            analysis.set_key(MusicalKey::minor(9), 0.8);
            assert!(analysis.needs_analysis());
            analysis.beat_grid = BeatGrid::constant(128.0, 0.0);
            assert!(!analysis.needs_analysis());

            let mut imported = TrackAnalysis::default();
            imported.set_bpm(174.0, 0.0);
            imported.set_key(MusicalKey::major(7), 0.0);
            analysis.fill_missing_from(&imported);
            assert_eq!(analysis.bpm, Some(128.0), "existing values win");
            assert_eq!(analysis.key, Some(MusicalKey::minor(9)));
        }
        {
            // Fingerprint detects file changes.
            let path = temp_file("fingerprint", b"one");
            let fingerprint = FileFingerprint::from_path(&path).unwrap();
            assert_eq!(fingerprint.size, 3);
            assert!(fingerprint.matches(&path));

            std::fs::write(&path, b"two-two").unwrap();
            assert!(!fingerprint.matches(&path));
            assert_eq!(FileFingerprint::from_path(&path).unwrap().size, 7);

            let missing = path.with_extension("absent");
            assert!(FileFingerprint::from_path(&missing).is_none());
            assert!(!FileFingerprint::from_path(&path).unwrap().is_empty());
            let _ = std::fs::remove_file(path);
        }
        {
            // Shared analysis cache lookup is pure and fingerprint checked.
            let path = PathBuf::from("Z:/does/not/exist/track.wav");
            let fingerprint = FileFingerprint {
                size: 42,
                modified_unix_ms: Some(1_700_000_000_000),
            };
            let mut analysis = TrackAnalysis::new(fingerprint);
            analysis.set_bpm(140.0, 0.9);
            analysis.set_key(MusicalKey::minor(9), 0.8);

            let mut cache = TrackAnalysisCache::default();
            cache.insert(path.clone(), fingerprint, analysis);
            // No filesystem entry exists; these lookups must stay in memory.
            assert_eq!(cache.get(&path).unwrap().bpm, Some(140.0));
            assert!(cache.is_current(&path, fingerprint));
            assert!(!cache.is_current(
                &path,
                FileFingerprint {
                    size: 43,
                    ..fingerprint
                }
            ));
            assert_eq!(cache.len(), 1);

            cache.get_mut(&path).unwrap().cycle_bpm_multiplier();
            assert_eq!(cache.get(&path).unwrap().effective_bpm(), Some(280.0));

            let json = serde_json::to_string(&cache).unwrap();
            let restored: TrackAnalysisCache = serde_json::from_str(&json).unwrap();
            assert_eq!(restored.len(), 1);
            assert_eq!(restored.get(&path).unwrap().effective_bpm(), Some(280.0));
            assert_eq!(restored.fingerprint(&path), Some(fingerprint));
        }
        {
            // Cache merge keeps manual multiplier and imported cues.
            let path = PathBuf::from("Z:/does/not/exist/merged.flac");
            let fingerprint = FileFingerprint {
                size: 99,
                modified_unix_ms: Some(1_700_000_000_000),
            };
            let mut imported = TrackAnalysis::new(fingerprint);
            imported.set_bpm(150.0, 0.0);
            imported.set_key(MusicalKey::minor(9), 0.0);
            imported.bpm_multiplier = BpmMultiplier::Double;
            imported.hot_cues.push(HotCue {
                index: 0,
                position_seconds: 1.25,
                label: Some("Drop".into()),
                color: Some(0xFF0000),
            });
            imported.genre = Some("Dub".into());
            imported.riddim = Some("Sleng Teng".into());
            imported.tags = vec!["Roots".into()];

            let mut cache = TrackAnalysisCache::default();
            cache.insert(path.clone(), fingerprint, imported);

            let mut analyzed = TrackAnalysis::new(fingerprint);
            analyzed.set_bpm(151.0, 0.9);
            analyzed.beat_grid = BeatGrid::constant(151.0, 0.1);
            cache.merge_analysis(path.clone(), fingerprint, analyzed);

            let merged = cache.get(&path).unwrap();
            assert_eq!(merged.bpm, Some(151.0), "measured audio BPM wins");
            assert_eq!(
                merged.bpm_multiplier,
                BpmMultiplier::Double,
                "manual override survives a worker result"
            );
            assert_eq!(merged.key, Some(MusicalKey::minor(9)));
            assert_eq!(merged.hot_cues.len(), 1);
            assert!(merged.beat_grid.is_some());
            assert_eq!(merged.genre.as_deref(), Some("Dub"));
            assert_eq!(merged.riddim.as_deref(), Some("Sleng Teng"));
            assert_eq!(merged.tags, vec!["Roots".to_owned()]);

            let new_path = PathBuf::from("Z:/does/not/exist/tagged.wav");
            cache.set_track_tags(
                &new_path,
                Some("  Dub   Roots ".into()),
                Some("   ".into()),
                vec![
                    " Roots ".into(),
                    "ROOTS".into(),
                    String::new(),
                    "Steppers   Dub".into(),
                ],
            );
            let tagged = cache.get(&new_path).unwrap();
            assert_eq!(tagged.genre.as_deref(), Some("Dub Roots"));
            assert_eq!(tagged.riddim, None);
            assert_eq!(
                tagged.tags,
                vec!["Roots".to_owned(), "Steppers Dub".to_owned()]
            );
            assert_eq!(
                normalize_tag_text("  Heavy   Steppers "),
                Some("Heavy Steppers".to_owned())
            );
            assert_eq!(normalize_tag_text("   "), None);

            let mut root = ImportedPlaylist::new("My Set");
            let mut missing = ImportedTrack::new(PathBuf::from("moved/track.mp3"));
            missing.missing = true;
            root.tracks.push(missing);
            let mut child = ImportedPlaylist::new("%%House");
            child
                .tracks
                .push(ImportedTrack::new(PathBuf::from("a.wav")));
            child
                .tracks
                .push(ImportedTrack::new(PathBuf::from("b.wav")));
            root.children.push(child);

            let mut imported = ImportedCrate::new("rekordbox.xml", ImportSource::Rekordbox);
            imported.playlists.push(root);
            assert_eq!(imported.track_count(), 3, "nested tracks should be counted");
            assert_eq!(
                imported.missing_count(),
                1,
                "nested missing tracks should count"
            );
            assert_eq!(
                imported.all_tracks().len(),
                3,
                "all_tracks should flatten children"
            );
            assert!(!imported.is_empty(), "crate with playlists is not empty");
        }
        {
            // Path cache key normalizes separators roots and platform case.
            assert_eq!(
                path_cache_key(Path::new("C:/Music/Set/Track.wav")),
                path_cache_key(Path::new(r"C:\Music\Set\Track.wav"))
            );
            assert_eq!(
                path_cache_key(Path::new("/music//set/track.wav")),
                path_cache_key(Path::new("/music/set/track.wav"))
            );
            assert_eq!(
                path_cache_key(Path::new("/music/set/")),
                path_cache_key(Path::new("/music/set"))
            );
            assert_eq!(path_cache_key(Path::new("/")), "/");
            #[cfg(windows)]
            {
                assert_eq!(
                    path_cache_key(Path::new(r"c:\MUSIC\Track.WAV")),
                    path_cache_key(Path::new("C:/music/track.wav"))
                );
                assert_eq!(path_cache_key(Path::new(r"C:\")), "c:/");
            }
            #[cfg(not(windows))]
            {
                assert_ne!(
                    path_cache_key(Path::new("/music/Track.wav")),
                    path_cache_key(Path::new("/music/track.wav"))
                );
            }
        }
        {
            // Shared cache dedupes slash and case variants on insert and load.
            let fingerprint = FileFingerprint {
                size: 42,
                modified_unix_ms: Some(1_700_000_000_000),
            };
            let same_case_a = if cfg!(windows) {
                "C:/Music/Track.wav"
            } else {
                "/music/Track.wav"
            };
            let same_case_b = if cfg!(windows) {
                r"C:\Music\Track.wav"
            } else {
                "/music//Track.wav"
            };
            let mut cache = TrackAnalysisCache::default();
            let mut first = TrackAnalysis::new(fingerprint);
            first.set_bpm(140.0, 0.9);
            cache.insert(PathBuf::from(same_case_a), fingerprint, first);
            let mut second = TrackAnalysis::new(fingerprint);
            second.set_key(MusicalKey::minor(9), 0.8);
            cache.insert(PathBuf::from(same_case_b), fingerprint, second);
            assert_eq!(cache.len(), 1, "slash variants must share one cache entry");
            assert_eq!(
                cache.get(Path::new(same_case_a)).unwrap().key,
                Some(MusicalKey::minor(9))
            );
            if cfg!(windows) {
                let mut third = TrackAnalysis::new(fingerprint);
                third.set_bpm(141.0, 0.8);
                cache.insert(PathBuf::from(r"c:\music\TRACK.WAV"), fingerprint, third);
                assert_eq!(cache.len(), 1, "Windows case variants share one entry");
                assert_eq!(
                    cache.get(Path::new("C:/music/track.wav")).unwrap().bpm,
                    Some(141.0)
                );
            }

            let stored = r#"{
            "C:/Music/Track.wav": {
                "path": "C:/Music/Track.wav",
                "fingerprint": {"size": 42},
                "analysis": {"bpm": 140.0}
            },
            "C:\\Music\\Track.wav": {
                "path": "C:\\Music\\Track.wav",
                "fingerprint": {"size": 42},
                "analysis": {"key": {"Minor": 9}}
            }
        }"#;
            let migrated: TrackAnalysisCache = serde_json::from_str(stored).unwrap();
            assert_eq!(migrated.len(), 1, "duplicate keys collapse on load");
            let merged = migrated.get(Path::new("C:/Music/Track.wav")).unwrap();
            assert_eq!(merged.bpm, Some(140.0));
            assert_eq!(merged.key, Some(MusicalKey::minor(9)));
        }
        {
            // Prune unreferenced keeps only referenced paths.
            let fingerprint = FileFingerprint {
                size: 7,
                modified_unix_ms: None,
            };
            let kept_a = PathBuf::from("C:/Music/Keep A.wav");
            let kept_b = PathBuf::from("C:/Music/Keep B.wav");
            let orphan = PathBuf::from("C:/Music/Orphan.wav");
            let mut cache = TrackAnalysisCache::default();
            for path in [&kept_a, &kept_b, &orphan] {
                cache.insert(path.clone(), fingerprint, TrackAnalysis::new(fingerprint));
            }
            assert_eq!(cache.len(), 3);
            let referenced = [kept_a.as_path(), kept_b.as_path()];
            assert_eq!(cache.prune_unreferenced(referenced), 1);
            assert_eq!(cache.len(), 2);
            assert!(cache.get(&kept_a).is_some());
            assert!(cache.get(&kept_b).is_some());
            assert!(cache.get(&orphan).is_none());
            assert_eq!(cache.prune_unreferenced(referenced), 0);
        }
        {
            // Invalidate keeps user tags across reanalysis.
            let path = PathBuf::from("Z:/does/not/exist/changed.wav");
            let old = FileFingerprint {
                size: 1,
                modified_unix_ms: Some(1),
            };
            let mut analysis = TrackAnalysis::new(old);
            analysis.set_bpm(140.0, 0.9);
            analysis.beat_grid = BeatGrid::constant(140.0, 0.0);
            let mut cache = TrackAnalysisCache::default();
            cache.insert(path.clone(), old, analysis);
            cache.set_track_tags(
                &path,
                Some("Dub".into()),
                Some("Sleng Teng".into()),
                vec!["Roots".into()],
            );

            assert!(cache.invalidate(&path));
            let kept = cache.get_entry(&path).unwrap();
            assert!(kept.fingerprint.is_empty());
            assert_eq!(kept.analysis.bpm, None);
            assert!(kept.analysis.beat_grid.is_none());
            assert_eq!(kept.analysis.riddim.as_deref(), Some("Sleng Teng"));

            let fresh = FileFingerprint {
                size: 2,
                modified_unix_ms: Some(2),
            };
            let mut reanalyzed = TrackAnalysis::new(fresh);
            reanalyzed.set_bpm(141.0, 0.9);
            cache.merge_analysis(path.clone(), fresh, reanalyzed);
            let merged = cache.get(&path).unwrap();
            assert_eq!(merged.bpm, Some(141.0));
            assert_eq!(merged.riddim.as_deref(), Some("Sleng Teng"));
            assert_eq!(merged.tags, vec!["Roots".to_owned()]);

            // Without user-authored riddim/tags nothing is worth keeping.
            cache.set_track_tags(&path, Some("Dub".into()), None, Vec::new());
            assert!(cache.invalidate(&path));
            assert!(cache.get_entry(&path).is_none());
            assert!(!cache.invalidate(&path));
        }
    }

    struct TempArtRoot(PathBuf);

    impl TempArtRoot {
        fn new(name: &str) -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos());
            Self(
                std::env::temp_dir()
                    .join(format!("slktr-art-{name}-{}-{stamp}", std::process::id())),
            )
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempArtRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sample_art(format: ArtFormat, fill: u8) -> Vec<u8> {
        let mut bytes = match format {
            ArtFormat::Jpeg => vec![0xFF, 0xD8, 0xFF, 0xE0],
            ArtFormat::Png => vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
            ArtFormat::Gif => b"GIF89a".to_vec(),
            ArtFormat::WebP => {
                let mut header = b"RIFF".to_vec();
                header.extend_from_slice(&[0, 0, 0, 0]);
                header.extend_from_slice(b"WEBP");
                header
            }
            ArtFormat::Bmp => b"BM".to_vec(),
        };
        bytes.extend_from_slice(&[fill; 24]);
        bytes
    }

    #[test]
    fn art_cache_persists_caps_and_remembers_misses() {
        {
            // Art cache survives reload and stays inside its own root.
            // Test and headless runs must never write into the user's config folder.
            let default_root = ArtCache::new(true).root().to_path_buf();
            assert!(default_root.starts_with(std::env::temp_dir()));
            assert!(!default_root.starts_with(crate::preset::config_dir()));

            let temp = TempArtRoot::new("round-trip");
            let jpeg = sample_art(ArtFormat::Jpeg, 0x11);
            let png = sample_art(ArtFormat::Png, 0x22);
            let jpeg_hash = art_thumb_hash(&jpeg);
            let png_hash = art_thumb_hash(&png);

            {
                let cache = ArtCache::with_root(temp.path());
                assert_eq!(cache.root(), temp.path());
                assert_eq!(cache.len(), 0);
                assert!(
                    !temp.path().exists(),
                    "len must not create cache directories"
                );

                let normalized = normalize_art_bytes(&jpeg).unwrap();
                assert_eq!(normalized.format, ArtFormat::Jpeg);
                cache.put(&jpeg_hash, &normalized.bytes).unwrap();
                cache.put(&png_hash, &png).unwrap();
                assert_eq!(cache.len(), 2);
                assert_eq!(cache.get(&jpeg_hash), Some(normalized));
                let stored = temp.path().join(&png_hash[..2]);
                assert!(stored.join(format!("{png_hash}.png")).is_file());
                assert!(cache.put("../escape", &png).is_err());
                assert!(cache.get("../escape").is_none());
                assert!(!cache.remove("../escape"));
            }

            let reloaded = ArtCache::with_root(temp.path());
            assert_eq!(
                reloaded.get(&jpeg_hash),
                Some(CachedArt {
                    bytes: jpeg,
                    format: ArtFormat::Jpeg,
                })
            );
            assert_eq!(
                reloaded.get(&png_hash),
                Some(CachedArt {
                    bytes: png,
                    format: ArtFormat::Png,
                })
            );
            assert_eq!(reloaded.len(), 2);
            assert!(reloaded.remove(&jpeg_hash));
            assert!(!reloaded.remove(&jpeg_hash));
            assert!(reloaded.get(&jpeg_hash).is_none());
            assert_eq!(reloaded.len(), 1);
        }
        {
            // Art resolver hits disk cache without audio file.
            let temp = TempArtRoot::new("resolver-disk");
            let art = CachedArt {
                bytes: sample_art(ArtFormat::Png, 0x33),
                format: ArtFormat::Png,
            };
            let hash = art_thumb_hash(&art.bytes);
            ArtCache::with_root(temp.path())
                .put(&hash, &art.bytes)
                .unwrap();

            let mut resolver = ArtResolver::with_root(temp.path());
            let missing = temp.path().join("does-not-exist.mp3");
            let resolved = resolver
                .resolve(&missing, Some(&hash))
                .expect("disk cache should resolve before touching the audio file");
            assert_eq!(resolved.thumb_hash, hash);
            assert_eq!(resolved.art, art);
            // Memory LRU serves the same entry without touching disk or the audio path again.
            assert_eq!(resolver.lookup(&hash), Some(resolved));
            assert!(!resolver.is_negative(&missing));
            assert_eq!(resolver.cache().len(), 1);
        }
        {
            // Art resolver remembers missing art without touching cache.
            let temp = TempArtRoot::new("junk");
            let cache_root = TempArtRoot::new("negative-cache");
            std::fs::create_dir_all(temp.path()).unwrap();
            let junk = temp.path().join("tagless.mp3");
            std::fs::write(&junk, b"not actually an mp3 with any embedded cover art").unwrap();

            let mut resolver = ArtResolver::with_root(cache_root.path());
            assert!(resolver.resolve(&junk, None).is_none());
            assert!(resolver.is_negative(&junk));
            assert_eq!(resolver.cache().len(), 0);
            assert!(
                !cache_root.path().exists(),
                "missing art must not create the disk cache"
            );

            // The negative set short-circuits before any cache or file access.
            assert!(resolver.resolve(&junk, Some("deadbeef")).is_none());
            assert!(resolver.cache().is_empty());
            assert!(!cache_root.path().exists());
        }
        {
            // Art cache enforces lru caps and validates payloads.
            let temp = TempArtRoot::new("lru");
            let cache = ArtCache::with_root(temp.path()).with_limits(2, u64::MAX);
            let payloads: Vec<Vec<u8>> = [0x11, 0x22, 0x33]
                .into_iter()
                .map(|fill| sample_art(ArtFormat::Png, fill))
                .collect();
            let hashes: Vec<String> = payloads.iter().map(|bytes| art_thumb_hash(bytes)).collect();

            for (index, (hash, bytes)) in hashes.iter().zip(&payloads).enumerate() {
                cache.put(hash, bytes).unwrap();
                if index + 1 < payloads.len() {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
            assert_eq!(cache.len(), 2, "oldest entry should be evicted");
            assert!(cache.get(&hashes[0]).is_none());
            assert!(cache.get(&hashes[1]).is_some());
            assert!(cache.get(&hashes[2]).is_some());
            assert_eq!(cache.enforce_limits(), 0);

            // Byte cap: three 32-byte payloads fit two at a time into 70 bytes.
            let byte_temp = TempArtRoot::new("lru-bytes");
            let byte_cache = ArtCache::with_root(byte_temp.path()).with_limits(10, 70);
            for (index, (hash, bytes)) in hashes.iter().zip(&payloads).enumerate() {
                byte_cache.put(hash, bytes).unwrap();
                if index + 1 < payloads.len() {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
            assert_eq!(byte_cache.len(), 2);
            assert!(byte_cache.get(&hashes[0]).is_none());
            assert!(byte_cache.get(&hashes[2]).is_some());

            // Validation, normalization and deterministic content hashing.
            assert!(normalize_art_bytes(b"").is_none());
            assert!(normalize_art_bytes(b"not an image").is_none());
            let mut oversized = sample_art(ArtFormat::Png, 0x55);
            oversized.resize(MAX_ART_BYTES + 1, 0);
            assert!(normalize_art_bytes(&oversized).is_none());
            assert!(cache.put(&"f".repeat(8), &oversized).is_err());
            assert!(cache.put(&"f".repeat(8), b"not an image").is_err());
            assert!(cache.put(&"a".repeat(65), &payloads[0]).is_err());
            assert_eq!(cache.len(), 2, "rejected writes must not touch the cache");

            assert_eq!(art_thumb_hash(&payloads[0]), hashes[0]);
            assert_ne!(hashes[0], hashes[1]);
            assert_ne!(hashes[1], hashes[2]);
            assert_ne!(hashes[0], hashes[2]);
            assert!(hashes.iter().all(|hash| {
                hash.len() == 32
                    && hash
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            }));
        }
    }
}
