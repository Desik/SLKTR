//! What a DJ library holds, without the habits of any one program.

use super::volume::{Volume, source_key};
use super::warning::{WarningKind, Warnings};
use crate::track_meta::{BeatGrid, HotCue, ImportSource, MusicalKey};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The programs and file types SLKTR exchanges libraries with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExchangeFormat {
    /// SLKTR's own library, as the start of an export.
    Slktr,
    M3u8,
    Rekordbox,
    /// A `_Serato_` folder, or one `.crate` file.
    Serato,
    /// The `master.sqlite` of Serato DJ Pro 4 and 5. Read only.
    SeratoSqlite,
    /// Traktor's `collection.nml`.
    Traktor,
    /// Engine DJ's `Database2/m.db`. Read only.
    EngineDj,
    /// VirtualDJ's `database.xml` with the lists beside it. Read only.
    VirtualDj,
    /// The `Library.xml` of Apple Music and iTunes. Read only.
    AppleMusic,
    /// Mixxx's `mixxxdb.sqlite`. Read only.
    Mixxx,
    /// The `export.pdb` that Rekordbox writes on a USB drive for players. Read only.
    PioneerUsb,
}

impl ExchangeFormat {
    /// Everything that a library can be imported from.
    pub const SOURCES: [Self; 10] = [
        Self::M3u8,
        Self::Rekordbox,
        Self::Serato,
        Self::SeratoSqlite,
        Self::Traktor,
        Self::EngineDj,
        Self::VirtualDj,
        Self::AppleMusic,
        Self::Mixxx,
        Self::PioneerUsb,
    ];

    /// The reverse of [`Self::id`], for sources only.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::SOURCES.into_iter().find(|format| format.id() == id)
    }

    /// The stable name in `import_sources.format`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Slktr => "slktr",
            Self::M3u8 => "m3u8",
            Self::Rekordbox => "rekordbox_xml",
            Self::Serato => "serato",
            Self::SeratoSqlite => "serato_sqlite",
            Self::Traktor => "traktor_nml",
            Self::EngineDj => "engine_dj",
            Self::VirtualDj => "virtualdj",
            Self::AppleMusic => "apple_music",
            Self::Mixxx => "mixxx",
            Self::PioneerUsb => "pioneer_usb",
        }
    }

    /// The name of the program, the same in every language.
    pub fn program(self) -> &'static str {
        match self {
            Self::Slktr => "SLKTR",
            Self::M3u8 => "M3U8",
            Self::Rekordbox => "Rekordbox",
            Self::Serato | Self::SeratoSqlite => "Serato",
            Self::Traktor => "Traktor",
            Self::EngineDj => "Engine DJ",
            Self::VirtualDj => "VirtualDJ",
            Self::AppleMusic => "Apple Music",
            Self::Mixxx => "Mixxx",
            Self::PioneerUsb => "Rekordbox USB",
        }
    }

    /// What to choose for an import, for a help text.
    fn input(self) -> &'static str {
        match self {
            Self::Slktr => "",
            Self::M3u8 => "M3U8 playlist",
            Self::Rekordbox => "Rekordbox XML",
            Self::Serato => "`_Serato_` folder or crate",
            Self::SeratoSqlite => "Serato `master.sqlite`",
            Self::Traktor => "Traktor NML",
            Self::EngineDj => "Engine DJ `m.db`",
            Self::VirtualDj => "VirtualDJ `database.xml`",
            Self::AppleMusic => "Apple Music XML",
            Self::Mixxx => "Mixxx `mixxxdb.sqlite`",
            Self::PioneerUsb => "Pioneer USB drive (`export.pdb`)",
        }
    }

    /// Everything [`super::recognize`] takes, in one sentence part.
    pub fn accepted_inputs() -> String {
        Self::SOURCES.map(Self::input).join(", ")
    }

    /// The file types of an import.
    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Slktr => &[],
            Self::M3u8 => &["m3u8", "m3u"],
            Self::Serato => &["crate"],
            Self::SeratoSqlite | Self::Mixxx => &["sqlite"],
            Self::Traktor => &["nml"],
            Self::EngineDj => &["db"],
            Self::PioneerUsb => &["pdb"],
            Self::Rekordbox | Self::VirtualDj | Self::AppleMusic => &["xml"],
        }
    }

    /// The file types of all sources, for the window that chooses a file.
    pub fn import_extensions() -> Vec<&'static str> {
        let mut all = Vec::new();
        for extension in Self::SOURCES.iter().flat_map(|format| format.extensions()) {
            if !all.contains(extension) {
                all.push(*extension);
            }
        }
        all
    }

    /// The file type of an export, or `None` if it is a folder.
    pub fn export_extension(self) -> Option<&'static str> {
        match self {
            Self::Rekordbox => Some("xml"),
            Self::Traktor => Some("nml"),
            _ => None,
        }
    }

    /// Whether this source keeps its cues in the music files, which an import then opens.
    pub fn cues_in_files(self) -> bool {
        matches!(self, Self::Serato | Self::SeratoSqlite)
    }

    pub fn import_source(self) -> ImportSource {
        match self {
            Self::Slktr => ImportSource::Unknown,
            Self::M3u8 => ImportSource::M3u,
            Self::Rekordbox => ImportSource::Rekordbox,
            Self::Serato | Self::SeratoSqlite => ImportSource::Serato,
            Self::Traktor => ImportSource::Traktor,
            Self::EngineDj => ImportSource::EngineDj,
            Self::VirtualDj => ImportSource::VirtualDj,
            Self::AppleMusic => ImportSource::AppleMusic,
            Self::Mixxx => ImportSource::Mixxx,
            Self::PioneerUsb => ImportSource::PioneerUsb,
        }
    }

    /// Whether the format describes tracks, or only lists them. A bare list never changes the
    /// details of a track that is already in the library.
    pub(crate) fn describes_tracks(self) -> bool {
        self != Self::M3u8
    }
}

/// Why a library that was found cannot be imported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Blocked {
    /// The program changed how it stores its library.
    UnknownVersion,
    /// A USB drive for new players only. Its database is locked with a key.
    OneLibrary,
}

impl Blocked {
    pub fn message(self) -> &'static str {
        match self {
            Self::UnknownVersion => "SLKTR cannot read this version.",
            Self::OneLibrary => "OneLibrary USB drives are not supported yet.",
        }
    }
}

/// Where an exchange was read from. Times are Unix milliseconds. `size` and `modified_unix_ms`
/// cover every file of the source, see [`super::state`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceInfo {
    pub path: PathBuf,
    pub modified_unix_ms: Option<u64>,
    pub size: Option<u64>,
    /// The program that wrote the source, when it says so, and that program's version.
    pub vendor: Option<String>,
    pub vendor_version: Option<String>,
    /// The drive that the source is at home on, if it moves with that drive. The source is then
    /// the same one at any letter, and another drive at this letter is another source.
    pub volume: Option<Volume>,
}

impl SourceInfo {
    /// What tells this source from every other one.
    pub(super) fn key(&self) -> String {
        source_key(&self.path, self.volume.as_ref())
    }
}

/// One library or playlist, read from or on its way to another program.
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryExchange {
    pub format: ExchangeFormat,
    pub source: SourceInfo,
    pub name: String,
    pub tracks: Vec<ExchangeTrack>,
    pub playlists: Vec<ExchangePlaylist>,
    /// Everything that was skipped, changed or could not be understood.
    pub warnings: Warnings,
    /// False when a part of the source may be missing from this read. Nothing may be concluded
    /// from what such an exchange does not contain.
    pub complete: bool,
}

impl LibraryExchange {
    pub fn new(format: ExchangeFormat, name: impl Into<String>) -> Self {
        Self {
            format,
            source: SourceInfo::default(),
            name: name.into(),
            tracks: Vec::new(),
            playlists: Vec::new(),
            warnings: Warnings::default(),
            complete: true,
        }
    }

    /// All playlists and folders in reading order, each with its depth.
    pub fn walk_playlists(&self) -> Vec<(usize, &ExchangePlaylist)> {
        let mut found = Vec::new();
        let mut stack: Vec<_> = self.playlists.iter().rev().map(|p| (0, p)).collect();
        while let Some((depth, playlist)) = stack.pop() {
            found.push((depth, playlist));
            stack.extend(playlist.children.iter().rev().map(|p| (depth + 1, p)));
        }
        found
    }
}

/// A track with everything the source says about it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExchangeTrack {
    /// The source's own ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// Absolute path, decoded, in the style of the system it came from.
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    /// Beat grid as tempo changes, in time order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tempo: Vec<TempoMarker>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<MusicalKey>,
    /// Stars, 0 to 5. `None` is a track nobody rated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    /// Packed `0xRRGGBB`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cues: Vec<ExchangeCue>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub loops: Vec<SavedLoop>,
    /// The source keeps cues and loops in the audio file, and this read did not open it. No cues
    /// here does not mean that the DJ removed them.
    #[serde(skip)]
    pub marks_unread: bool,
    /// The same for the beat grid: it is there, but could not be read completely.
    #[serde(skip)]
    pub grid_unread: bool,
    /// The source only names this file here, and says nothing about it.
    #[serde(skip)]
    pub details_unread: bool,
    /// For an export: what SLKTR knows about the track and no other program has a place for.
    #[serde(skip)]
    pub slktr_only: Vec<&'static str>,
    /// For an export: how often SLKTR played the track. An import never brings it, so that an
    /// export that comes back cannot change the history.
    #[serde(skip)]
    pub plays: Option<PlayHistory>,
}

/// What SLKTR saved about the plays of a track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayHistory {
    pub count: u32,
    /// Unix seconds.
    pub last: Option<i64>,
}

impl ExchangeTrack {
    /// Reports what no export can hold. A format without a place for plays calls this for each
    /// track that it writes.
    pub(super) fn warn_slktr_only(&self, warnings: &mut Warnings) {
        for name in &self.slktr_only {
            warnings.add(WarningKind::NotInFormat, *name);
        }
        if self.plays.is_some() {
            warnings.add(WarningKind::NotInFormat, "play history");
        }
    }

    /// The same for a format that holds the number of plays. Returns that number.
    pub(super) fn plays_to_write(&self, warnings: &mut Warnings) -> Option<String> {
        for name in &self.slktr_only {
            warnings.add(WarningKind::NotInFormat, *name);
        }
        let plays = self.plays?;
        if plays.last.is_some() {
            warnings.add(WarningKind::NotInFormat, "last played date");
        }
        (plays.count > 0).then(|| plays.count.to_string())
    }

    /// Counts a cue, loop or tempo marker that is in the source but cannot be used. The DJ did not
    /// remove it, so the last known ones stand.
    pub(super) fn drop_mark(&mut self, kind: WarningKind, warnings: &mut Warnings) {
        if kind == WarningKind::InvalidTempo {
            self.grid_unread = true;
        } else {
            self.marks_unread = true;
        }
        warnings.add(kind, super::xml::label(self));
    }

    /// Puts what `last` knew in the places that this read could not fill. An empty place is news
    /// only if the read was `complete` and looked there.
    pub(super) fn fill_unread(&mut self, last: &Self, complete: bool) {
        if self.details_unread || !complete {
            fn fill<T: Clone>(value: &mut Option<T>, last: &Option<T>) {
                if value.is_none() {
                    value.clone_from(last);
                }
            }
            fill(&mut self.title, &last.title);
            fill(&mut self.artist, &last.artist);
            fill(&mut self.album, &last.album);
            fill(&mut self.genre, &last.genre);
            fill(&mut self.comments, &last.comments);
            fill(&mut self.duration, &last.duration);
            fill(&mut self.key, &last.key);
            fill(&mut self.rating, &last.rating);
            fill(&mut self.color, &last.color);
            // Without a grid, the last one still fits as long as the BPM did not change.
            if self.tempo.is_empty() && (self.bpm.is_none() || self.bpm == last.bpm) {
                self.bpm = last.bpm;
                self.tempo.clone_from(&last.tempo);
            }
        }
        // A grid and its BPM belong together.
        if self.grid_unread && !last.tempo.is_empty() {
            self.bpm = last.bpm;
            self.tempo.clone_from(&last.tempo);
        }
        if self.marks_unread || (!complete && self.cues.is_empty()) {
            self.cues.clone_from(&last.cues);
        }
        if self.marks_unread || (!complete && self.loops.is_empty()) {
            self.loops.clone_from(&last.loops);
        }
    }
}

/// From `start` on, beats follow each other at `bpm`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoMarker {
    pub start: f64,
    pub bpm: f64,
    pub beats_per_bar: u8,
    /// Which beat of the bar `start` is, from 1.
    pub beat_in_bar: u8,
}

impl TempoMarker {
    /// A marker in 4/4 on beat number `beat`, where beat 0 starts a bar. A grid can start before
    /// the track. The marker then moves on to the first beat inside it.
    pub(super) fn on_beat(start: f64, bpm: f64, beat: i64) -> Self {
        let interval = 60.0 / bpm;
        let skipped = (-start / interval).ceil().max(0.0);
        Self {
            start: (start + skipped * interval).max(0.0),
            bpm,
            beats_per_bar: 4,
            beat_in_bar: beat.wrapping_add(skipped as i64).rem_euclid(4) as u8 + 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CueKind {
    #[default]
    Cue,
    FadeIn,
    FadeOut,
    Load,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExchangeCue {
    /// Hot cue slot from 0. `None` is a memory cue.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
    pub position: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Packed `0xRRGGBB`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    pub kind: CueKind,
}

impl ExchangeCue {
    /// The hot cue SLKTR can store, or `None` when it has no place for this cue.
    pub(crate) fn hot_cue(&self) -> Option<HotCue> {
        (self.kind == CueKind::Cue).then_some(())?;
        Some(HotCue {
            index: self.slot?,
            position_seconds: self.position,
            label: self.label.clone(),
            color: self.color,
        })
    }

    pub(crate) fn from_hot_cue(cue: &HotCue) -> Self {
        Self {
            slot: Some(cue.index),
            position: cue.position_seconds,
            label: cue.label.clone(),
            color: cue.color,
            kind: CueKind::Cue,
        }
    }
}

/// One saved loop. Stored in `tracks.saved_loops_json` inside [`SavedLoops`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedLoop {
    /// Seconds.
    pub start: f64,
    pub end: f64,
    /// Slot from 0. `None` is a loop without a pad.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Packed `0xRRGGBB`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
}

/// The versioned form of a track's loops in the database.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedLoops {
    pub version: u32,
    pub loops: Vec<SavedLoop>,
}

impl SavedLoops {
    pub const VERSION: u32 = 1;

    pub fn to_json(loops: &[SavedLoop]) -> Option<String> {
        if loops.is_empty() {
            return None;
        }
        serde_json::to_string(&Self {
            version: Self::VERSION,
            loops: loops.to_vec(),
        })
        .ok()
    }

    /// `None` for data that this build does not understand. Leave such data alone.
    pub fn parse(json: &str) -> Option<Vec<SavedLoop>> {
        let stored: Self = serde_json::from_str(json).ok()?;
        (stored.version == Self::VERSION).then_some(stored.loops)
    }
}

/// A playlist, or a folder of playlists. `tracks` are positions in [`LibraryExchange::tracks`], in
/// playing order. The same track can be there more than once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExchangePlaylist {
    pub name: String,
    pub is_folder: bool,
    /// The source keeps no order here. Another order is then not a change.
    pub unordered: bool,
    pub tracks: Vec<usize>,
    pub children: Vec<ExchangePlaylist>,
}

impl ExchangePlaylist {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn folder(name: impl Into<String>, children: Vec<Self>) -> Self {
        Self {
            name: name.into(),
            is_folder: true,
            children,
            ..Self::default()
        }
    }
}

const MAX_FOLDER_DEPTH: usize = 64;

/// A playlist of a source that names the folder of each playlist.
pub(super) struct FlatPlaylist<K> {
    pub id: K,
    /// `None` at the top.
    pub parent: Option<K>,
    pub playlist: ExchangePlaylist,
}

/// Puts playlists into their folders and keeps their order. Also returns the names of those with a
/// missing folder, which move to the top, and of those left out because their folders form a circle
/// or are too deep.
pub(super) fn nest<K: Copy + Eq + std::hash::Hash>(
    flat: Vec<FlatPlaylist<K>>,
) -> (Vec<ExchangePlaylist>, Vec<String>) {
    type Children<K> = std::collections::HashMap<Option<K>, Vec<(K, ExchangePlaylist)>>;
    fn level<K: Copy + Eq + std::hash::Hash>(
        parent: Option<K>,
        depth: usize,
        children: &mut Children<K>,
    ) -> Vec<ExchangePlaylist> {
        if depth >= MAX_FOLDER_DEPTH {
            return Vec::new();
        }
        let found = children.remove(&parent).unwrap_or_default();
        found
            .into_iter()
            .map(|(id, mut playlist)| {
                playlist.children = level(Some(id), depth + 1, children);
                playlist
            })
            .collect()
    }
    let known: std::collections::HashSet<K> = flat.iter().map(|list| list.id).collect();
    let mut lost = Vec::new();
    let mut children: Children<K> = Children::new();
    for list in flat {
        let parent = list.parent.filter(|parent| known.contains(parent));
        if parent != list.parent {
            lost.push(list.playlist.name.clone());
        }
        children
            .entry(parent)
            .or_default()
            .push((list.id, list.playlist));
    }
    let top = level(None, 0, &mut children);
    lost.extend(
        children
            .into_values()
            .flatten()
            .map(|(_, playlist)| playlist.name),
    );
    (top, lost)
}

/// The longest grid drawn from tempo markers. A damaged file must not fill the memory.
const MAX_GRID_BEATS: usize = 100_000;

/// Builds SLKTR's beat grid from tempo markers.
///
/// Markers that agree on the tempo make a constant grid, which SLKTR anchors on the first
/// downbeat. Otherwise each marker sets the beats up to the next, and the last one up to the end
/// of the track.
pub fn grid_from_markers(markers: &[TempoMarker], duration: Option<f64>) -> Option<BeatGrid> {
    let first = markers.first()?;
    if markers.iter().all(|m| (m.bpm - first.bpm).abs() < 0.01) {
        let bar = u32::from(first.beats_per_bar.max(1));
        let phase = u32::from(first.beat_in_bar.max(1) - 1) % bar;
        let downbeat = first.start + f64::from((bar - phase) % bar) * 60.0 / first.bpm;
        return BeatGrid::constant(first.bpm, downbeat);
    }
    let end = duration
        .filter(|seconds| seconds.is_finite() && *seconds > first.start)
        .unwrap_or(first.start + 600.0);
    let mut beats: Vec<f64> = Vec::new();
    let mut downbeats = Vec::new();
    for (index, marker) in markers.iter().enumerate() {
        let stop = markers
            .get(index + 1)
            .map_or(end, |next| next.start.min(end));
        let interval = 60.0 / marker.bpm;
        let bar = usize::from(marker.beats_per_bar.max(1));
        let phase = usize::from(marker.beat_in_bar.max(1) - 1);
        let mut count = 0usize;
        loop {
            // Counting from the marker keeps rounding errors from adding up.
            let time = marker.start + count as f64 * interval;
            if time >= stop - 1.0e-6 || beats.len() >= MAX_GRID_BEATS {
                break;
            }
            beats.push(time);
            if (count + phase).is_multiple_of(bar) {
                downbeats.push(time);
            }
            count += 1;
        }
    }
    if beats.is_empty() {
        return BeatGrid::constant(first.bpm, first.start);
    }
    let bars = downbeats.clone();
    Some(BeatGrid::variable(
        first.bpm,
        first.start,
        beats,
        downbeats,
        bars,
    ))
}

/// The fewest stretches of steady tempo that put every beat within `tolerance` seconds of its
/// place. `None` when the beats make no grid.
///
/// `in_bar` numbers the beats, where 0, 4 and so on start a bar. `stated` is the tempo that the
/// source gives from a beat on. It is used where the beats agree with it.
pub(super) fn markers_from_beats(
    beats: &[f64],
    tolerance: f64,
    in_bar: &dyn Fn(usize) -> i64,
    stated: &dyn Fn(usize) -> Option<f64>,
) -> Option<Vec<TempoMarker>> {
    let ordered = beats.windows(2).all(|pair| pair[1] > pair[0]);
    // Nothing in a track is further than this from its start.
    let sane = beats.iter().all(|time| time.abs() <= 1.0e6);
    if beats.len() < 2 || !ordered || !sane {
        return None;
    }
    let mut markers = Vec::new();
    let (mut first, mut start) = (0, beats[0]);
    while first + 1 < beats.len() {
        // The steps from beat to beat that suit all beats so far.
        let (mut least, mut most) = (0.0f64, f64::INFINITY);
        let mut next = first + 1;
        let mut new_bar = false;
        while let Some(&time) = beats.get(next) {
            let count = (next - first) as f64;
            let low = least.max((time - tolerance - start) / count);
            let high = most.min((time + tolerance - start) / count);
            new_bar = (in_bar(next) - in_bar(first) - (next - first) as i64).rem_euclid(4) != 0;
            if low > high || new_bar {
                break;
            }
            (least, most) = (low, high);
            next += 1;
        }
        let last = next - 1;
        let count = (last - first) as f64;
        let step = if last > first {
            stated(first)
                .map(|bpm| 60.0 / bpm)
                .filter(|step| (least..=most).contains(step))
                .unwrap_or_else(|| ((beats[last] - start) / count).clamp(least, most))
        } else {
            // One beat before the count starts again.
            beats[next] - start
        };
        let bpm = 60.0 / step;
        if !crate::track_meta::is_valid_bpm(bpm) {
            return None;
        }
        let marker = TempoMarker::on_beat(start, bpm, in_bar(first));
        let end = start + count * step;
        let stop = if new_bar { beats[next] } else { end };
        // Not a stretch that ends before the track starts.
        if stop > marker.start || next == beats.len() {
            markers.push(marker);
        }
        if new_bar {
            (first, start) = (next, beats[next]);
        } else if last > first {
            (first, start) = (last, end);
        } else {
            return None;
        }
    }
    Some(markers)
}

/// The reverse of [`grid_from_markers`]: one marker wherever the distance between beats changes.
pub fn markers_from_grid(grid: &BeatGrid) -> Vec<TempoMarker> {
    let bar = (grid.beats_per_bar() as u8).clamp(1, 16);
    let beat_in_bar = |time: f64| {
        let after = grid
            .downbeats
            .partition_point(|beat| *beat <= time + 1.0e-6);
        let Some(downbeat) = after.checked_sub(1).map(|index| grid.downbeats[index]) else {
            // Before the first downbeat: count back from it.
            let until = grid.beats.partition_point(|beat| {
                grid.downbeats
                    .first()
                    .is_some_and(|first| *beat < first - 1.0e-6)
            }) - grid.beats.partition_point(|beat| *beat < time - 1.0e-6);
            return if until == 0 {
                1
            } else {
                bar - ((until - 1) % usize::from(bar)) as u8
            };
        };
        let passed = grid.beats.partition_point(|beat| *beat < time - 1.0e-6)
            - grid.beats.partition_point(|beat| *beat < downbeat - 1.0e-6);
        (passed % usize::from(bar)) as u8 + 1
    };
    if grid.is_constant() || grid.beats.len() < 2 {
        if !crate::track_meta::is_valid_bpm(grid.bpm) || !grid.first_beat_seconds.is_finite() {
            return Vec::new();
        }
        return vec![TempoMarker {
            start: grid.first_beat_seconds,
            bpm: grid.bpm,
            beats_per_bar: bar,
            beat_in_bar: 1,
        }];
    }
    let mut markers: Vec<TempoMarker> = Vec::new();
    let mut current = f64::NAN;
    let steps: Vec<f64> = grid
        .beats
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .collect();
    for (index, &step) in steps.iter().enumerate() {
        if step <= 0.0 || (step - current).abs() < 1.0e-4 {
            continue;
        }
        // The last beat before a tempo change is cut short. The next marker already says that.
        let cut_short = step < current && index + 1 < steps.len();
        if cut_short && (steps[index + 1] - step).abs() >= 1.0e-4 {
            current = f64::NAN;
            continue;
        }
        current = step;
        let start = grid.beats[index];
        markers.push(TempoMarker {
            start,
            bpm: 60.0 / step,
            beats_per_bar: bar,
            beat_in_bar: beat_in_bar(start),
        });
    }
    markers
}

/// The name of a source file without its extension.
pub(super) fn file_title(path: &Path, fallback: &str) -> String {
    let text = path.to_string_lossy();
    let name = text.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let stem = if stem.is_empty() { name } else { stem };
    if stem.is_empty() { fallback } else { stem }.to_owned()
}
