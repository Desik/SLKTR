//! Persistent DJ crate: supported-file filtering, folder scanning, imported playlists and
//! crate JSON.
//!
//! Schema v3 keeps the existing filesystem tree and adds two things on top of it:
//! virtual crates imported from Rekordbox/Serato/M3U (pure in-memory trees, never rescanned)
//! and the shared [`TrackAnalysisCache`] persisted once at the root of `crate.json`.

use crate::preset::config_dir;
use crate::track_meta::{
    AnalysisSource, FileFingerprint, ImportSource, ImportedCrate, ImportedPlaylist, ImportedTrack,
    TrackAnalysis, TrackAnalysisCache, path_cache_key,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

pub const CRATE_SCHEMA_VERSION: u32 = 3;

pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "flac", "m4a", "aac", "ogg", "opus", "aiff", "aif",
];

/// Guards recursive scans against pathological directory trees. The scan runs on a worker
/// thread, so hitting either bound costs the UI nothing but a truncated folder.
const MAX_SCAN_DEPTH: usize = 64;
const MAX_SCAN_ENTRIES: usize = 50_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrateEntry {
    pub path: PathBuf,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub duration: Option<f64>,
}

impl CrateEntry {
    pub fn from_path(path: PathBuf) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        if !SUPPORTED_EXTENSIONS.contains(&extension.as_str()) {
            return None;
        }
        let title = path.file_stem().map_or_else(
            || path.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        Some(Self {
            path,
            title,
            format: extension.to_ascii_uppercase(),
            duration: None,
        })
    }

    fn normalize(&mut self) {
        if self.title.is_empty() {
            self.title = self.path.file_stem().map_or_else(
                || self.path.to_string_lossy().into_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
        }
        if self.format.is_empty() {
            self.format = self
                .path
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or_default()
                .to_ascii_uppercase();
        }
    }
}

#[derive(Clone, Debug)]
pub struct CrateScanResult {
    pub folder: PathBuf,
    pub entries: Vec<CrateEntry>,
    /// Every nested directory visited by the scan, including artwork-only folders that
    /// contribute no tracks. `visible_rows` prunes zero-track nested rows from this list.
    pub directories: Vec<PathBuf>,
    /// The folder contained more entries than [`MAX_SCAN_ENTRIES`] or was deeper than
    /// [`MAX_SCAN_DEPTH`]; the entries found before the bound are still valid.
    pub truncated: bool,
    /// Directories or entries that could not be read. The scan continues over the rest.
    pub skipped: usize,
    /// The root folder itself could not be read, so `entries` is empty.
    pub root_error: Option<String>,
}

/// One row in the expanded crate tree. Folders precede their children; local track rows carry
/// the flat `entries` index so loading and the persisted `loaded` marker stay
/// schema-compatible. Virtual rows identify their imported crate by its stable string id, so
/// re-sorting or adding another import never invalidates expansion or selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrateRowKind {
    Folder,
    Track {
        index: usize,
    },
    /// A root crate (`playlist` empty) or one imported playlist node.
    VirtualFolder {
        crate_id: String,
        playlist: Vec<usize>,
    },
    VirtualTrack {
        id: VirtualTrackId,
    },
}

/// Stable identity for a track inside a virtual crate.
///
/// `playlist` is the index path into `VirtualCrate::playlists`/`ImportedPlaylist::children`
/// (`[]` is the crate root) and `track` indexes that playlist's own tracks. The crate id is a
/// string rather than a `VirtualCrate` index so imports can be appended and sorted freely.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VirtualTrackId {
    pub crate_id: String,
    pub playlist: Vec<usize>,
    pub track: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrateRow {
    pub kind: CrateRowKind,
    /// 0 for a folder root or a loose track, +1 per nested folder level.
    pub depth: usize,
    pub path: PathBuf,
    pub label: String,
    /// Meaningful for folder rows only.
    pub expanded: bool,
    /// Recursive supported-track count below a folder row.
    pub track_count: usize,
    /// True for an imported track whose file was missing at import time. Always false for
    /// filesystem rows; the local tree does not stat on render.
    pub missing: bool,
}

impl CrateRow {
    pub fn is_folder(&self) -> bool {
        matches!(
            self.kind,
            CrateRowKind::Folder | CrateRowKind::VirtualFolder { .. }
        )
    }

    pub fn is_virtual(&self) -> bool {
        matches!(
            self.kind,
            CrateRowKind::VirtualFolder { .. } | CrateRowKind::VirtualTrack { .. }
        )
    }

    pub fn track_index(&self) -> Option<usize> {
        match self.kind {
            CrateRowKind::Track { index } => Some(index),
            _ => None,
        }
    }

    pub fn virtual_track_id(&self) -> Option<&VirtualTrackId> {
        match &self.kind {
            CrateRowKind::VirtualTrack { id } => Some(id),
            _ => None,
        }
    }
}

/// The effect of Enter / double-click on a visible row. Folder rows toggle expansion; track
/// rows are handed back to the state layer to load asynchronously.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrateActivation {
    Folder {
        path: PathBuf,
        expanded: bool,
    },
    Track {
        index: usize,
        path: PathBuf,
        title: String,
    },
    VirtualFolder {
        crate_id: String,
        playlist: Vec<usize>,
        expanded: bool,
    },
    VirtualTrack {
        id: VirtualTrackId,
        path: PathBuf,
        title: String,
        missing: bool,
    },
}

/// The result of one import, ready for the status line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrateImportSummary {
    pub name: String,
    pub tracks: usize,
    pub missing: usize,
    pub playlists: usize,
    pub skipped: usize,
    pub replaced: bool,
}

#[derive(Clone, Debug, Default)]
struct TreeDir {
    subdirs: BTreeSet<PathBuf>,
    tracks: Vec<usize>,
}

pub fn is_supported_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            SUPPORTED_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        })
}

/// Recursively scans a folder on the caller's thread. Callers that can block start this from a
/// worker thread. Unreadable directories are counted and skipped; the root failure is reported.
pub fn scan_folder(folder: &Path) -> CrateScanResult {
    scan_folder_with_limits(folder, MAX_SCAN_DEPTH, MAX_SCAN_ENTRIES)
}

fn scan_folder_with_limits(folder: &Path, max_depth: usize, max_entries: usize) -> CrateScanResult {
    let mut entries = Vec::new();
    let mut scan = ScanState::new(max_depth, max_entries);
    match std::fs::read_dir(folder) {
        Ok(read_dir) => scan_into(read_dir, &mut entries, &mut scan, 0),
        Err(error) => scan.root_error = Some(error.to_string()),
    }
    entries.sort_by_key(|entry| (entry.title.to_ascii_lowercase(), entry.path.clone()));
    CrateScanResult {
        folder: folder.to_path_buf(),
        entries,
        directories: scan.directories,
        truncated: scan.truncated,
        skipped: scan.skipped,
        root_error: scan.root_error,
    }
}

struct ScanState {
    max_depth: usize,
    max_entries: usize,
    visited: usize,
    directories: Vec<PathBuf>,
    truncated: bool,
    skipped: usize,
    root_error: Option<String>,
}

impl ScanState {
    fn new(max_depth: usize, max_entries: usize) -> Self {
        Self {
            max_depth,
            max_entries,
            visited: 0,
            directories: Vec::new(),
            truncated: false,
            skipped: 0,
            root_error: None,
        }
    }
}

fn scan_into(
    read_dir: std::fs::ReadDir,
    entries: &mut Vec<CrateEntry>,
    scan: &mut ScanState,
    depth: usize,
) {
    if depth > scan.max_depth {
        scan.truncated = true;
        return;
    }
    for entry in read_dir {
        // Count every filesystem entry, not only supported tracks: a folder full of
        // non-audio files must still hit the bound instead of being walked forever.
        if scan.visited >= scan.max_entries {
            scan.truncated = true;
            return;
        }
        scan.visited += 1;
        let Ok(entry) = entry else {
            scan.skipped += 1;
            continue;
        };
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            scan.skipped += 1;
            continue;
        };
        if file_type.is_dir() {
            // Record the directory before walking it. Artwork-only folders contribute no
            // entries but must still be visible to the tree so it can prune their empty row.
            scan.directories.push(path.clone());
            // `file_type` does not follow symlinks, so a directory loop cannot recurse.
            match std::fs::read_dir(&path) {
                Ok(child) => scan_into(child, entries, scan, depth + 1),
                Err(_) => scan.skipped += 1,
            }
        } else if file_type.is_file()
            && let Some(entry) = CrateEntry::from_path(path)
        {
            entries.push(entry);
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CrateFile {
    pub schema_version: u32,
    #[serde(default)]
    pub entries: Vec<CrateEntry>,
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    #[serde(default)]
    pub selected: usize,
    #[serde(default)]
    pub loaded: Option<usize>,
    #[serde(default)]
    pub auto_next: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub virtual_crates: Vec<VirtualCrate>,
}

/// One imported library tree. `playlists` are the crate's top-level playlists; tracks only
/// exist inside them, which keeps `VirtualTrackId::playlist` non-empty.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VirtualCrate {
    /// Stable identity: source plus normalised origin path, or source plus lowercased name.
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub source: ImportSource,
    #[serde(default)]
    pub origin: Option<PathBuf>,
    #[serde(default)]
    pub playlists: Vec<ImportedPlaylist>,
}

/// One deck's payload inside the dual-crate file. Runtime expansion/selection state is
/// deliberately absent so it can never leak into the persisted schema.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct DeckCrateFile {
    #[serde(default)]
    entries: Vec<CrateEntry>,
    #[serde(default)]
    folders: Vec<PathBuf>,
    #[serde(default)]
    selected: usize,
    #[serde(default)]
    loaded: Option<usize>,
    #[serde(default)]
    auto_next: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    virtual_crates: Vec<VirtualCrate>,
}

impl DeckCrateFile {
    fn from_list(list: &CrateList) -> Self {
        Self {
            entries: list.entries.clone(),
            folders: list.folders.clone(),
            selected: list.selected,
            loaded: list.loaded,
            auto_next: list.auto_next,
            virtual_crates: list.virtual_crates.clone(),
        }
    }

    fn into_list(self) -> CrateList {
        CrateList::from_parts_with_virtual_crates(
            self.entries,
            self.folders,
            self.selected,
            self.loaded,
            self.auto_next,
            self.virtual_crates,
        )
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct DeckCratesFile {
    #[serde(default)]
    a: DeckCrateFile,
    #[serde(default)]
    b: DeckCrateFile,
}

/// Schema v3 file. The legacy v1/v2 fields remain deserializable at the top level so a
/// single-crate `crate.json` still loads and migrates into Deck A. The shared analysis cache
/// lives once at the root, outside both decks.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct CratesFile {
    schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decks: Option<DeckCratesFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    entries: Vec<CrateEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folders: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "is_zero")]
    selected: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    loaded: Option<usize>,
    #[serde(default, skip_serializing_if = "is_false")]
    auto_next: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    virtual_crates: Vec<VirtualCrate>,
    #[serde(default, skip_serializing_if = "TrackAnalysisCache::is_empty")]
    analysis: TrackAnalysisCache,
}

#[derive(Clone, Debug)]
pub struct CrateList {
    pub entries: Vec<CrateEntry>,
    pub folders: Vec<PathBuf>,
    pub selected: usize,
    pub loaded: Option<usize>,
    pub auto_next: bool,
    /// Runtime folder expansion state. It is intentionally not serialized.
    pub expanded: HashSet<PathBuf>,
    /// Nested directories discovered by a scan. Like `expanded`, this is runtime-only; it
    /// lets `visible_rows` know about zero-track artwork folders and prune their rows.
    pub directories: HashSet<PathBuf>,
    /// Index into [`CrateList::visible_rows`]. `selected` remains the persisted entry index.
    pub selected_row: usize,
    /// Persisted imported libraries that live beside the filesystem tree.
    pub virtual_crates: Vec<VirtualCrate>,
    /// Runtime expansion for virtual crates, keyed by stable crate id and playlist path.
    pub expanded_virtual: HashSet<(String, Vec<usize>)>,
    /// Runtime selection inside a virtual crate. `selected` keeps the local entry.
    pub selected_virtual: Option<VirtualTrackId>,
    /// Runtime load marker for a virtual track. `loaded` keeps the local entry.
    pub loaded_virtual: Option<VirtualTrackId>,
}

impl Default for CrateList {
    fn default() -> Self {
        Self::new()
    }
}

impl CrateList {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            folders: Vec::new(),
            selected: 0,
            loaded: None,
            auto_next: false,
            expanded: HashSet::new(),
            directories: HashSet::new(),
            selected_row: 0,
            virtual_crates: Vec::new(),
            expanded_virtual: HashSet::new(),
            selected_virtual: None,
            loaded_virtual: None,
        }
    }

    pub fn from_file(file: CrateFile) -> Result<Self, String> {
        validate_schema_version(file.schema_version)?;
        Ok(Self::from_parts_with_virtual_crates(
            file.entries,
            file.folders,
            file.selected,
            file.loaded,
            file.auto_next,
            file.virtual_crates,
        ))
    }

    /// Normalizes, filters and sorts entries, then clamps the selection indices.
    #[cfg(test)]
    fn from_parts(
        entries: Vec<CrateEntry>,
        folders: Vec<PathBuf>,
        selected: usize,
        loaded: Option<usize>,
        auto_next: bool,
    ) -> Self {
        Self::from_parts_with_virtual_crates(
            entries,
            folders,
            selected,
            loaded,
            auto_next,
            Vec::new(),
        )
    }

    fn from_parts_with_virtual_crates(
        entries: Vec<CrateEntry>,
        folders: Vec<PathBuf>,
        selected: usize,
        loaded: Option<usize>,
        auto_next: bool,
        virtual_crates: Vec<VirtualCrate>,
    ) -> Self {
        let mut sanitized = Vec::new();
        let mut seen = HashSet::new();
        for mut entry in entries {
            entry.normalize();
            if !is_supported_audio(&entry.path) || !seen.insert(path_key(&entry.path)) {
                continue;
            }
            sanitized.push(entry);
        }
        sanitized.sort_by_key(|entry| (entry.title.to_ascii_lowercase(), entry.path.clone()));
        let selected = if sanitized.is_empty() {
            0
        } else {
            selected.min(sanitized.len() - 1)
        };
        let loaded = loaded.filter(|&index| index < sanitized.len());
        let mut list = Self {
            entries: sanitized,
            folders,
            selected,
            loaded,
            auto_next,
            expanded: HashSet::new(),
            directories: HashSet::new(),
            selected_row: 0,
            virtual_crates,
            expanded_virtual: HashSet::new(),
            selected_virtual: None,
            loaded_virtual: None,
        };
        list.sync_selection();
        list
    }

    pub fn to_file(&self) -> CrateFile {
        CrateFile {
            schema_version: CRATE_SCHEMA_VERSION,
            entries: self.entries.clone(),
            folders: self.folders.clone(),
            selected: self.selected,
            loaded: self.loaded,
            auto_next: self.auto_next,
            virtual_crates: self.virtual_crates.clone(),
        }
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.to_file()).map_err(|error| format!("{error}"))
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        let file: CrateFile =
            serde_json::from_str(json).map_err(|error| format!("invalid crate JSON: {error}"))?;
        Self::from_file(file)
    }

    pub fn add_paths(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> usize {
        let entries = paths
            .into_iter()
            .filter(|path| path.is_file() && is_supported_audio(path))
            .filter_map(CrateEntry::from_path)
            .collect::<Vec<_>>();
        self.add_entries(entries)
    }

    pub fn add_scan(&mut self, result: CrateScanResult) -> usize {
        let CrateScanResult {
            folder,
            entries,
            directories,
            root_error,
            ..
        } = result;
        if root_error.is_some() {
            return 0;
        }
        // An explicitly dropped folder with no supported audio must not leave a dead
        // `0 TRK` root in the drawer. The caller reports the empty scan in the footer.
        if entries.is_empty() {
            return 0;
        }
        if !self.folders.iter().any(|root| root == &folder) {
            self.folders.push(folder.clone());
        }
        self.directories.extend(directories);
        // A folder the user just added is useful only when its first level is open.
        self.expanded.insert(folder);
        self.add_entries(entries)
    }

    fn add_entries(&mut self, entries: impl IntoIterator<Item = CrateEntry>) -> usize {
        let selected_path = self.selected_entry().map(|entry| entry.path.clone());
        let loaded_path = self
            .loaded
            .and_then(|index| self.entries.get(index))
            .map(|entry| entry.path.clone());
        let mut seen = self
            .entries
            .iter()
            .map(|entry| path_key(&entry.path))
            .collect::<HashSet<_>>();
        let mut added = 0;
        for entry in entries {
            if !seen.insert(path_key(&entry.path)) {
                continue;
            }
            self.entries.push(entry);
            added += 1;
        }
        if added > 0 {
            self.entries
                .sort_by_key(|entry| (entry.title.to_ascii_lowercase(), entry.path.clone()));
            self.selected = selected_path
                .and_then(|path| self.entries.iter().position(|entry| entry.path == path))
                .unwrap_or(0);
            self.loaded = loaded_path
                .and_then(|path| self.entries.iter().position(|entry| entry.path == path));
        }
        self.sync_selection();
        added
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.folders.clear();
        self.selected = 0;
        self.loaded = None;
        self.expanded.clear();
        self.directories.clear();
        self.selected_row = 0;
        self.virtual_crates.clear();
        self.expanded_virtual.clear();
        self.selected_virtual = None;
        self.loaded_virtual = None;
    }

    pub fn select(&mut self, index: usize) {
        if index < self.entries.len() {
            self.selected = index;
            self.selected_virtual = None;
            self.sync_selection();
        }
    }

    pub fn prev(&mut self) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        self.selected = (self.selected + self.entries.len() - 1) % self.entries.len();
        self.selected_virtual = None;
        self.sync_selection();
        Some(self.selected)
    }

    pub fn next(&mut self) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        self.selected = (self.selected + 1) % self.entries.len();
        self.selected_virtual = None;
        self.sync_selection();
        Some(self.selected)
    }

    pub fn selected_entry(&self) -> Option<&CrateEntry> {
        self.entries.get(self.selected)
    }

    pub fn mark_loaded(&mut self, index: usize, duration: Option<f64>) {
        if let Some(entry) = self.entries.get_mut(index) {
            if duration.is_some() {
                entry.duration = duration;
            }
            self.loaded = Some(index);
            self.loaded_virtual = None;
        }
    }

    /// Records that a virtual track was handed to a deck. Local entries are untouched; only
    /// the virtual load marker moves.
    pub fn mark_loaded_virtual(&mut self, id: VirtualTrackId) {
        self.loaded_virtual = Some(id.clone());
        self.selected_virtual = Some(id);
        self.loaded = None;
    }

    // ── Folder tree ────────────────────────────────────────────────────────────────────────

    /// Flattens the folder roots, open subdirectories and loose tracks into display rows.
    /// Closed folders contribute only their own row, so a huge crate costs one row per root
    /// and per visible child. Rows are derived, never stored; expansion state lives in
    /// `expanded`.
    pub fn visible_rows(&self) -> Vec<CrateRow> {
        let roots = self.folder_roots();
        let mut dirs: BTreeMap<PathBuf, TreeDir> = BTreeMap::new();
        for root in &roots {
            dirs.entry(root.clone()).or_default();
        }
        let mut loose = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            let Some(root) = roots.iter().find(|root| entry.path.starts_with(root)) else {
                loose.push(index);
                continue;
            };
            let folder = entry.path.parent().unwrap_or(root);
            link_dir_chain(&mut dirs, root, folder);
            dirs.entry(folder.to_path_buf())
                .or_default()
                .tracks
                .push(index);
        }
        // Scanned artwork-only folders are linked into the tree too. `push_dir_rows` then
        // prunes any nested directory whose recursive track count is zero.
        for directory in &self.directories {
            let Some(root) = roots.iter().find(|root| directory.starts_with(root)) else {
                continue;
            };
            link_dir_chain(&mut dirs, root, directory);
        }

        let mut counts = BTreeMap::new();
        for root in &roots {
            count_tracks(&dirs, root, &mut counts);
        }

        let mut rows = Vec::new();
        for root in &roots {
            push_dir_rows(&mut rows, self, &dirs, &counts, root, 0);
        }
        for index in loose {
            rows.push(self.track_row(index, 0));
        }
        let mut virtual_crates = self.virtual_crates.iter().collect::<Vec<_>>();
        virtual_crates.sort_by_key(|virtual_crate| {
            (virtual_crate.name.to_lowercase(), virtual_crate.id.clone())
        });
        for virtual_crate in virtual_crates {
            self.push_virtual_rows(&mut rows, virtual_crate);
        }
        rows
    }

    /// Appends one imported crate. The root row is always visible; its playlists only appear
    /// while the `(crate_id, [])` key is in `expanded_virtual`. Pure in-memory: virtual row
    /// generation never touches the filesystem.
    fn push_virtual_rows(&self, rows: &mut Vec<CrateRow>, virtual_crate: &VirtualCrate) {
        let track_count = virtual_crate
            .playlists
            .iter()
            .map(ImportedPlaylist::track_count)
            .sum();
        let expanded = self
            .expanded_virtual
            .contains(&(virtual_crate.id.clone(), Vec::new()));
        rows.push(CrateRow {
            kind: CrateRowKind::VirtualFolder {
                crate_id: virtual_crate.id.clone(),
                playlist: Vec::new(),
            },
            depth: 0,
            path: PathBuf::new(),
            label: virtual_crate.name.clone(),
            expanded,
            track_count,
            missing: false,
        });
        if !expanded {
            return;
        }
        for (index, playlist) in virtual_crate.playlists.iter().enumerate() {
            push_virtual_playlist_rows(
                rows,
                &virtual_crate.id,
                playlist,
                &[index],
                1,
                &self.expanded_virtual,
            );
        }
    }

    /// Reconciles `selected_row` with the persisted `selected` entry or the virtual
    /// selection after a tree edit.
    pub fn sync_selection(&mut self) {
        let rows = self.visible_rows();
        if rows.is_empty() {
            self.selected_row = 0;
            return;
        }
        if let Some(id) = self.selected_virtual.clone() {
            if let Some(row) = rows
                .iter()
                .position(|row| row.virtual_track_id() == Some(&id))
            {
                self.selected_row = row;
                return;
            }
            // The virtual track is hidden inside a collapsed playlist. Keep a folder row
            // the user was already browsing; otherwise anchor on the deepest visible
            // ancestor of the selected track.
            if rows.get(self.selected_row).is_some_and(CrateRow::is_folder) {
                return;
            }
            let mut ancestor: Option<(usize, usize)> = None;
            for (row_index, row) in rows.iter().enumerate() {
                if let CrateRowKind::VirtualFolder { crate_id, playlist } = &row.kind
                    && crate_id == &id.crate_id
                    && id.playlist.starts_with(playlist)
                    && ancestor.is_none_or(|(_, depth)| playlist.len() > depth)
                {
                    ancestor = Some((row_index, playlist.len()));
                }
            }
            if let Some((row, _)) = ancestor {
                self.selected_row = row;
                return;
            }
            self.selected_row = self.selected_row.min(rows.len() - 1);
            return;
        }
        if let Some(row) = rows
            .iter()
            .position(|row| row.track_index() == Some(self.selected))
        {
            self.selected_row = row;
            return;
        }
        // The selected track is inside a collapsed folder. Keep a valid folder row the user
        // was already browsing; otherwise anchor on the closest visible ancestor folder so
        // the row never points at a different track than `selected`.
        if rows.get(self.selected_row).is_some_and(CrateRow::is_folder) {
            return;
        }
        if let Some(entry) = self.entries.get(self.selected)
            && let Some(row) = rows.iter().rposition(|row| {
                matches!(row.kind, CrateRowKind::Folder) && entry.path.starts_with(&row.path)
            })
        {
            self.selected_row = row;
            return;
        }
        self.selected_row = self.selected_row.min(rows.len() - 1);
    }

    pub fn selected_visible(&self) -> Option<CrateRow> {
        self.visible_rows().get(self.selected_row).cloned()
    }

    /// Selects a visible row. Local track rows update the persisted entry selection and
    /// clear the virtual marker; virtual tracks do the reverse. Folder rows leave both
    /// markers alone, exactly like the local tree.
    pub fn select_visible(&mut self, row: usize) -> Option<usize> {
        let kind = self.visible_rows().get(row)?.kind.clone();
        self.selected_row = row;
        match kind {
            CrateRowKind::Track { index } => {
                self.selected = index;
                self.selected_virtual = None;
            }
            CrateRowKind::VirtualTrack { id } => {
                self.selected_virtual = Some(id);
            }
            CrateRowKind::Folder | CrateRowKind::VirtualFolder { .. } => {}
        }
        Some(row)
    }

    pub fn step_visible(&mut self, delta: isize) -> Option<usize> {
        let len = self.visible_rows().len();
        if len == 0 {
            return None;
        }
        // Clamp a stale row index before wrapping, and reduce the delta first so
        // `isize::MIN` / `isize::MAX` cannot overflow the addition.
        let current = self.selected_row.min(len - 1) as isize;
        let offset = delta.rem_euclid(len as isize);
        let next = (current + offset) as usize % len;
        self.select_visible(next)
    }

    /// Enter / double-click on a row: folders toggle, tracks hand their entry back for loading.
    pub fn activate_visible(&mut self, row: usize) -> Option<CrateActivation> {
        let target = self.visible_rows().get(row)?.clone();
        self.selected_row = row;
        match target.kind {
            CrateRowKind::Folder => {
                let expanded = self.toggle_expanded_only(&target.path);
                // Stay on the folder after children appear or disappear.
                if let Some(index) = self
                    .visible_rows()
                    .iter()
                    .position(|row| row.is_folder() && row.path == target.path)
                {
                    self.selected_row = index;
                }
                Some(CrateActivation::Folder {
                    path: target.path,
                    expanded,
                })
            }
            CrateRowKind::Track { index } => {
                let (path, title) = self
                    .entries
                    .get(index)
                    .map(|entry| (entry.path.clone(), entry.title.clone()))?;
                self.selected = index;
                self.selected_virtual = None;
                Some(CrateActivation::Track { index, path, title })
            }
            CrateRowKind::VirtualFolder { crate_id, playlist } => {
                let expanded = self.toggle_virtual_expanded_only(&crate_id, &playlist);
                if let Some(index) = self.visible_rows().iter().position(|row| {
                    row.kind
                        == CrateRowKind::VirtualFolder {
                            crate_id: crate_id.clone(),
                            playlist: playlist.clone(),
                        }
                }) {
                    self.selected_row = index;
                }
                Some(CrateActivation::VirtualFolder {
                    crate_id,
                    playlist,
                    expanded,
                })
            }
            CrateRowKind::VirtualTrack { id } => {
                let track = self.virtual_track(&id)?;
                let path = track.path.clone();
                let title = imported_track_label(track);
                let missing = track.missing;
                self.selected_virtual = Some(id.clone());
                Some(CrateActivation::VirtualTrack {
                    id,
                    path,
                    title,
                    missing,
                })
            }
        }
    }

    pub fn toggle_folder(&mut self, path: &Path) -> bool {
        let expanded = self.toggle_expanded_only(path);
        self.sync_selection();
        expanded
    }

    fn toggle_expanded_only(&mut self, path: &Path) -> bool {
        if self.expanded.contains(path) {
            self.expanded.remove(path);
            false
        } else {
            self.expanded.insert(path.to_path_buf());
            true
        }
    }

    /// Toggles one imported playlist (or the crate root with an empty `playlist` path).
    pub fn toggle_virtual_folder(&mut self, crate_id: &str, playlist: &[usize]) -> bool {
        let expanded = self.toggle_virtual_expanded_only(crate_id, playlist);
        self.sync_selection();
        expanded
    }

    fn toggle_virtual_expanded_only(&mut self, crate_id: &str, playlist: &[usize]) -> bool {
        let key = (crate_id.to_owned(), playlist.to_vec());
        if self.expanded_virtual.contains(&key) {
            self.expanded_virtual.remove(&key);
            false
        } else {
            self.expanded_virtual.insert(key);
            true
        }
    }

    pub fn expand_folder(&mut self, path: &Path) {
        self.expanded.insert(path.to_path_buf());
        self.sync_selection();
    }

    pub fn collapse_folder(&mut self, path: &Path) {
        self.expanded.remove(path);
        self.sync_selection();
    }

    /// Expands every root and every subdirectory that contains a track. Used by the headless
    /// capture hook and by tests; a normal boot starts with all roots closed.
    pub fn expand_all(&mut self) {
        self.expanded.clear();
        let roots = self.folder_roots();
        // Empty roots have no entries to walk, but they still belong to "all".
        for root in &roots {
            self.expanded.insert(root.clone());
        }
        for entry in &self.entries {
            let Some(root) = roots.iter().find(|root| entry.path.starts_with(root)) else {
                continue;
            };
            let mut current = root.clone();
            self.expanded.insert(current.clone());
            if let Some(parent) = entry.path.parent()
                && let Ok(relative) = parent.strip_prefix(root)
            {
                for component in relative.components() {
                    current.push(component.as_os_str());
                    self.expanded.insert(current.clone());
                }
            }
        }
        self.sync_selection();
    }

    pub fn collapse_all(&mut self) {
        self.expanded.clear();
        self.sync_selection();
    }

    /// Expands the ancestors of an entry and selects its row. A dropped file that already
    /// belonged to a closed folder becomes visible before it starts loading.
    pub fn reveal_entry(&mut self, index: usize) -> Option<usize> {
        let path = self.entries.get(index)?.path.clone();
        let roots = self.folder_roots();
        if let Some(root) = roots.iter().find(|root| path.starts_with(root)) {
            let mut current = root.clone();
            self.expanded.insert(current.clone());
            if let Some(parent) = path.parent()
                && let Ok(relative) = parent.strip_prefix(root)
            {
                for component in relative.components() {
                    current.push(component.as_os_str());
                    self.expanded.insert(current.clone());
                }
            }
        }
        self.selected = index;
        let row = self
            .visible_rows()
            .iter()
            .position(|row| row.track_index() == Some(index));
        if let Some(row) = row {
            self.selected_row = row;
        } else {
            self.sync_selection();
        }
        row
    }

    /// Expands the crate root and every ancestor playlist, then moves the cursor onto the
    /// virtual track. Returns its visible row index.
    pub fn reveal_virtual_track(&mut self, id: &VirtualTrackId) -> Option<usize> {
        // A stale id for a removed import must not create expansion state for it.
        self.virtual_track(id)?;
        self.expanded_virtual
            .insert((id.crate_id.clone(), Vec::new()));
        for depth in 1..=id.playlist.len() {
            self.expanded_virtual
                .insert((id.crate_id.clone(), id.playlist[..depth].to_vec()));
        }
        let row = self
            .visible_rows()
            .iter()
            .position(|row| row.virtual_track_id() == Some(id))?;
        self.selected_row = row;
        self.selected_virtual = Some(id.clone());
        Some(row)
    }

    // ── Virtual crate lookups ─────────────────────────────────────────────────────────────

    /// Pure lookup by stable crate id. No filesystem access.
    pub fn virtual_crate(&self, crate_id: &str) -> Option<&VirtualCrate> {
        self.virtual_crates
            .iter()
            .find(|virtual_crate| virtual_crate.id == crate_id)
    }

    /// Resolves a playlist path. An empty path is the crate root, which has no single
    /// [`ImportedPlaylist`], so it returns `None`. No filesystem access.
    pub fn virtual_playlist(
        &self,
        crate_id: &str,
        playlist: &[usize],
    ) -> Option<&ImportedPlaylist> {
        let virtual_crate = self.virtual_crate(crate_id)?;
        let mut current = virtual_crate.playlists.get(*playlist.first()?)?;
        for index in &playlist[1..] {
            current = current.children.get(*index)?;
        }
        Some(current)
    }

    /// Pure track lookup. No filesystem access.
    pub fn virtual_track(&self, id: &VirtualTrackId) -> Option<&ImportedTrack> {
        self.virtual_playlist(&id.crate_id, &id.playlist)?
            .tracks
            .get(id.track)
    }

    /// Next/previous track inside the same imported playlist, skipping missing tracks and
    /// wrapping at the playlist ends. Returns None if the current id is stale or all peers
    /// are missing. No filesystem access.
    pub fn virtual_neighbor(&self, id: &VirtualTrackId, delta: i8) -> Option<VirtualTrackId> {
        // Resolve the playlist first: a stale crate id or playlist path must stay stale even
        // if the track index happens to be in range somewhere else.
        let playlist = self.virtual_playlist(&id.crate_id, &id.playlist)?;
        let len = playlist.tracks.len();
        if delta == 0 || id.track >= len {
            return None;
        }
        let forward = delta > 0;
        let mut position = id.track;
        // Each hop advances to the next non-missing track, scanning at most one full cycle.
        // A cycle without an eligible track means every remaining peer is missing.
        for _ in 0..delta.unsigned_abs() {
            let mut hop = None;
            for _ in 0..len {
                position = if forward {
                    (position + 1) % len
                } else {
                    (position + len - 1) % len
                };
                if !playlist.tracks[position].missing {
                    hop = Some(position);
                    break;
                }
            }
            position = hop?;
        }
        Some(VirtualTrackId {
            crate_id: id.crate_id.clone(),
            playlist: id.playlist.clone(),
            track: position,
        })
    }

    /// Uses loaded_virtual first, then selected_virtual. Returns None when no virtual track
    /// is active or no eligible neighbor exists.
    pub fn active_virtual_neighbor(&self, delta: i8) -> Option<VirtualTrackId> {
        let id = self
            .loaded_virtual
            .as_ref()
            .or(self.selected_virtual.as_ref())?;
        self.virtual_neighbor(id, delta)
    }

    /// Imported metadata only: returns `track.analysis` without reading tags or stat-ing the
    /// file. The shared [`TrackAnalysisCache`] belongs to `State`.
    pub fn virtual_track_analysis(&self, id: &VirtualTrackId) -> Option<&TrackAnalysis> {
        self.virtual_track(id).map(|track| &track.analysis)
    }

    /// Mutable imported metadata for a virtual track. Used for manual BPM overrides when the
    /// underlying file is missing and the shared fingerprint cache has no entry. No disk access.
    pub fn virtual_track_analysis_mut(
        &mut self,
        id: &VirtualTrackId,
    ) -> Option<&mut TrackAnalysis> {
        let virtual_crate = self
            .virtual_crates
            .iter_mut()
            .find(|virtual_crate| virtual_crate.id == id.crate_id)?;
        let mut playlist = virtual_crate.playlists.get_mut(*id.playlist.first()?)?;
        for index in &id.playlist[1..] {
            playlist = playlist.children.get_mut(*index)?;
        }
        playlist
            .tracks
            .get_mut(id.track)
            .map(|track| &mut track.analysis)
    }

    // ── Imported crates ───────────────────────────────────────────────────────────────────

    /// Stable crate identity. Origins are normalised with [`path_cache_key`] so re-importing
    /// the same file/folder replaces its crate rather than appending a duplicate. Pure string
    /// work; no disk access.
    pub fn add_imported_crate(&mut self, imported: ImportedCrate) -> CrateImportSummary {
        let id = virtual_crate_id(imported.source, imported.origin.as_deref(), &imported.name);
        let name = imported.name;
        let mut skipped = 0;
        let mut playlists = Vec::with_capacity(imported.playlists.len());
        for playlist in imported.playlists {
            playlists.push(sanitize_imported_playlist(playlist, &mut skipped));
        }
        let tracks = playlists
            .iter()
            .map(ImportedPlaylist::track_count)
            .sum::<usize>();
        let missing = count_missing_tracks(&playlists);
        let playlist_count = count_playlists(&playlists);
        let virtual_crate = VirtualCrate {
            id: id.clone(),
            name: name.clone(),
            source: imported.source,
            origin: imported.origin,
            playlists,
        };
        // Direct children, so an import lands with its first level open.
        let direct_children = virtual_crate.playlists.len();
        let replaced = if let Some(existing) = self
            .virtual_crates
            .iter_mut()
            .find(|existing| existing.id == id)
        {
            *existing = virtual_crate;
            true
        } else {
            self.virtual_crates.push(virtual_crate);
            false
        };
        if replaced {
            self.forget_virtual_crate_state(&id);
        }
        self.expanded_virtual.insert((id.clone(), Vec::new()));
        for index in 0..direct_children {
            self.expanded_virtual.insert((id.clone(), vec![index]));
        }
        self.sync_selection();
        CrateImportSummary {
            name,
            tracks,
            missing,
            playlists: playlist_count,
            skipped,
            replaced,
        }
    }

    /// Drops runtime references into one crate while leaving every other crate untouched.
    fn forget_virtual_crate_state(&mut self, crate_id: &str) {
        self.expanded_virtual
            .retain(|(expanded_id, _)| expanded_id != crate_id);
        if self
            .selected_virtual
            .as_ref()
            .is_some_and(|id| id.crate_id == crate_id)
        {
            self.selected_virtual = None;
        }
        if self
            .loaded_virtual
            .as_ref()
            .is_some_and(|id| id.crate_id == crate_id)
        {
            self.loaded_virtual = None;
        }
    }

    fn folder_roots(&self) -> Vec<PathBuf> {
        let mut roots = self.folders.clone();
        // A malformed persisted crate could contain an empty path. `Path::starts_with("")`
        // matches every entry, so drop it before building the tree.
        roots.retain(|path| !path.as_os_str().is_empty());
        roots.sort_by_key(|path| (path.to_string_lossy().to_ascii_lowercase(), path.clone()));
        roots.dedup();
        let mut kept: Vec<PathBuf> = Vec::new();
        for root in roots {
            // Re-check equality in `kept` so equal paths with different spellings (a
            // trailing separator or `.`) cannot slip past the adjacency-only `dedup`.
            if kept.contains(&root) || kept.iter().any(|parent| root.starts_with(parent)) {
                continue;
            }
            kept.push(root);
        }
        kept
    }

    fn track_row(&self, index: usize, depth: usize) -> CrateRow {
        let entry = &self.entries[index];
        CrateRow {
            kind: CrateRowKind::Track { index },
            depth,
            path: entry.path.clone(),
            label: entry.title.clone(),
            expanded: false,
            track_count: 0,
            missing: false,
        }
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        atomic_write_string(path, &self.to_json_pretty()?)
    }

    pub fn load_from_path(path: &Path) -> Result<Option<Self>, String> {
        if !path.exists() {
            return Ok(None);
        }
        let json = std::fs::read_to_string(path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        Self::from_json(&json).map(Some)
    }

    pub fn save_default(&self) -> Result<(), String> {
        self.save_to_path(&crate_path())
    }

    pub fn load_default() -> Result<Option<Self>, String> {
        Self::load_from_path(&crate_path())
    }
}

pub fn crate_path() -> PathBuf {
    config_dir().join("crate.json")
}

fn folder_label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Adds `folder` and every intermediate directory between `root` and it to the tree.
fn link_dir_chain(dirs: &mut BTreeMap<PathBuf, TreeDir>, root: &Path, folder: &Path) {
    let Ok(relative) = folder.strip_prefix(root) else {
        return;
    };
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let child = current.join(component);
        dirs.entry(current)
            .or_default()
            .subdirs
            .insert(child.clone());
        dirs.entry(child.clone()).or_default();
        current = child;
    }
}

fn count_tracks(
    dirs: &BTreeMap<PathBuf, TreeDir>,
    dir: &Path,
    counts: &mut BTreeMap<PathBuf, usize>,
) -> usize {
    let mut total = 0;
    if let Some(node) = dirs.get(dir) {
        total += node.tracks.len();
        for subdir in &node.subdirs {
            total += count_tracks(dirs, subdir, counts);
        }
    }
    counts.insert(dir.to_path_buf(), total);
    total
}

fn push_dir_rows(
    rows: &mut Vec<CrateRow>,
    list: &CrateList,
    dirs: &BTreeMap<PathBuf, TreeDir>,
    counts: &BTreeMap<PathBuf, usize>,
    dir: &Path,
    depth: usize,
) {
    let Some(node) = dirs.get(dir) else {
        return;
    };
    let expanded = list.expanded.contains(dir);
    rows.push(CrateRow {
        kind: CrateRowKind::Folder,
        depth,
        path: dir.to_path_buf(),
        label: folder_label(dir),
        expanded,
        track_count: counts.get(dir).copied().unwrap_or(0),
        missing: false,
    });
    if !expanded {
        return;
    }
    let mut subdirs = node.subdirs.iter().collect::<Vec<_>>();
    subdirs.sort_by_key(|path| (folder_label(path).to_ascii_lowercase(), (*path).clone()));
    for subdir in subdirs {
        // Artwork, cue-sheet and other non-audio subfolders carry no tracks. Keep them out
        // of the drawer instead of drawing a dead `0 TRK` row.
        if counts.get(subdir).copied().unwrap_or(0) == 0 {
            continue;
        }
        push_dir_rows(rows, list, dirs, counts, subdir, depth + 1);
    }
    for &index in &node.tracks {
        rows.push(list.track_row(index, depth + 1));
    }
}

/// Appends the playlist subtree. Children come before tracks so nested sets read like the
/// local folder tree; tracks keep the importer's order.
fn push_virtual_playlist_rows(
    rows: &mut Vec<CrateRow>,
    crate_id: &str,
    playlist: &ImportedPlaylist,
    playlist_path: &[usize],
    depth: usize,
    expanded_virtual: &HashSet<(String, Vec<usize>)>,
) {
    let expanded = expanded_virtual.contains(&(crate_id.to_owned(), playlist_path.to_vec()));
    rows.push(CrateRow {
        kind: CrateRowKind::VirtualFolder {
            crate_id: crate_id.to_owned(),
            playlist: playlist_path.to_vec(),
        },
        depth,
        path: PathBuf::new(),
        label: playlist.name.clone(),
        expanded,
        track_count: playlist.track_count(),
        missing: false,
    });
    if !expanded {
        return;
    }
    for (index, child) in playlist.children.iter().enumerate() {
        let mut child_path = playlist_path.to_vec();
        child_path.push(index);
        push_virtual_playlist_rows(
            rows,
            crate_id,
            child,
            &child_path,
            depth + 1,
            expanded_virtual,
        );
    }
    for (index, track) in playlist.tracks.iter().enumerate() {
        rows.push(virtual_track_row(
            crate_id,
            playlist_path,
            index,
            track,
            depth + 1,
        ));
    }
}

fn virtual_track_row(
    crate_id: &str,
    playlist: &[usize],
    track_index: usize,
    track: &ImportedTrack,
    depth: usize,
) -> CrateRow {
    CrateRow {
        kind: CrateRowKind::VirtualTrack {
            id: VirtualTrackId {
                crate_id: crate_id.to_owned(),
                playlist: playlist.to_vec(),
                track: track_index,
            },
        },
        depth,
        path: track.path.clone(),
        label: imported_track_label(track),
        expanded: false,
        track_count: 0,
        missing: track.missing,
    }
}

fn imported_track_label(track: &ImportedTrack) -> String {
    if !track.title.is_empty() {
        return track.title.clone();
    }
    track.path.file_stem().map_or_else(
        || track.path.to_string_lossy().into_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    )
}

/// Drops unsupported paths, refreshes presence and fingerprints, and tags the analysis as
/// imported. This is the import boundary, so filesystem calls are allowed here.
fn sanitize_imported_playlist(playlist: ImportedPlaylist, skipped: &mut usize) -> ImportedPlaylist {
    let mut tracks = Vec::with_capacity(playlist.tracks.len());
    for mut track in playlist.tracks {
        if !is_supported_audio(&track.path) {
            *skipped += 1;
            continue;
        }
        let exists = track.path.is_file();
        track.missing = track.missing || !exists;
        if exists {
            track.analysis.fingerprint =
                FileFingerprint::from_path(&track.path).unwrap_or_default();
        }
        if track.analysis.source == AnalysisSource::Unknown {
            track.analysis.source = AnalysisSource::Import;
        }
        tracks.push(track);
    }
    let children = playlist
        .children
        .into_iter()
        .map(|child| sanitize_imported_playlist(child, skipped))
        .collect();
    ImportedPlaylist {
        name: playlist.name,
        tracks,
        children,
    }
}

fn count_missing_tracks(playlists: &[ImportedPlaylist]) -> usize {
    playlists
        .iter()
        .map(|playlist| {
            playlist.tracks.iter().filter(|track| track.missing).count()
                + count_missing_tracks(&playlist.children)
        })
        .sum()
}

fn count_playlists(playlists: &[ImportedPlaylist]) -> usize {
    playlists
        .iter()
        .map(|playlist| 1 + count_playlists(&playlist.children))
        .sum()
}

fn validate_schema_version(version: u32) -> Result<(), String> {
    if (1..=CRATE_SCHEMA_VERSION).contains(&version) {
        Ok(())
    } else {
        Err(format!("unsupported crate schema version {version}"))
    }
}

/// Stable virtual crate identity: source plus normalised origin when the importer has one,
/// otherwise source plus the lowercased display name. Pure string work, no disk access.
pub fn virtual_crate_id(source: ImportSource, origin: Option<&Path>, name: &str) -> String {
    let source = source.label().to_ascii_lowercase();
    match origin {
        Some(origin) => format!("{source}:{}", path_cache_key(origin)),
        None => format!("{source}:{}", name.to_lowercase()),
    }
}

/// Saves both deck crates and the shared analysis cache to one JSON file. The cache lives at
/// the root of the document, outside `decks.a` / `decks.b`.
pub fn save_crates_with_cache(
    a: &CrateList,
    b: &CrateList,
    cache: &TrackAnalysisCache,
    path: &Path,
) -> Result<(), String> {
    let file = CratesFile {
        schema_version: CRATE_SCHEMA_VERSION,
        decks: Some(DeckCratesFile {
            a: DeckCrateFile::from_list(a),
            b: DeckCrateFile::from_list(b),
        }),
        entries: Vec::new(),
        folders: Vec::new(),
        selected: 0,
        loaded: None,
        auto_next: false,
        virtual_crates: Vec::new(),
        analysis: cache.clone(),
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(&file).map_err(|error| format!("{error}"))?;
    atomic_write_string(path, &json)
}

/// Loads both deck crates and the shared analysis cache. Legacy v1 single-crate files
/// migrate into Deck A and Deck B starts empty.
pub fn load_crates_with_cache(
    path: &Path,
) -> Result<Option<(CrateList, CrateList, TrackAnalysisCache)>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let json = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    parse_crates_json(&json).map(Some)
}

pub fn save_default_crates_with_cache(
    a: &CrateList,
    b: &CrateList,
    cache: &TrackAnalysisCache,
) -> Result<(), String> {
    save_crates_with_cache(a, b, cache, &crate_path())
}

pub fn load_default_crates_with_cache()
-> Result<Option<(CrateList, CrateList, TrackAnalysisCache)>, String> {
    load_crates_with_cache(&crate_path())
}

/// Compatibility save used by test fixtures. Production `State` calls
/// [`save_crates_with_cache`] directly.
#[cfg(test)]
pub fn save_crates_to_path(a: &CrateList, b: &CrateList, path: &Path) -> Result<(), String> {
    let cache = load_crates_with_cache(path)
        .ok()
        .flatten()
        .map_or_else(TrackAnalysisCache::new, |(_, _, cache)| cache);
    save_crates_with_cache(a, b, &cache, path)
}

fn atomic_write_string(path: &Path, content: &str) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp_path = PathBuf::from(tmp);
    std::fs::write(&tmp_path, content)
        .map_err(|error| format!("could not write {}: {error}", tmp_path.display()))?;
    if let Err(error) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp_path, path).map_err(|_| {
            let _ = std::fs::remove_file(&tmp_path);
            format!("could not replace {}: {error}", path.display())
        })?;
    }
    Ok(())
}

/// Compatibility loader used by test fixtures. Production `State` calls
/// [`load_crates_with_cache`] directly.
#[cfg(test)]
pub fn load_crates_from_path(path: &Path) -> Result<Option<(CrateList, CrateList)>, String> {
    Ok(load_crates_with_cache(path)?.map(|(a, b, _)| (a, b)))
}

fn parse_crates_json(json: &str) -> Result<(CrateList, CrateList, TrackAnalysisCache), String> {
    let file: CratesFile =
        serde_json::from_str(json).map_err(|error| format!("invalid crate JSON: {error}"))?;
    validate_schema_version(file.schema_version)?;
    let analysis = file.analysis;
    if let Some(decks) = file.decks {
        return Ok((decks.a.into_list(), decks.b.into_list(), analysis));
    }
    // Legacy v1 files keep the crate fields at the top level. v2 and single-crate v3 files
    // (as written by `CrateList::to_json_pretty`) migrate the same way.
    let a = CrateList::from_parts_with_virtual_crates(
        file.entries,
        file.folders,
        file.selected,
        file.loaded,
        file.auto_next,
        file.virtual_crates,
    );
    Ok((a, CrateList::new(), analysis))
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::{BeatGrid, BeatGridKind, HotCue, MusicalKey};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "slktr-crate-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &Path) {
        std::fs::write(path, b"audio").unwrap();
    }

    fn model_list(entries: &[&str], folders: &[&str]) -> CrateList {
        CrateList::from_parts(
            entries
                .iter()
                .filter_map(|path| CrateEntry::from_path(PathBuf::from(*path)))
                .collect(),
            folders.iter().map(|path| PathBuf::from(*path)).collect(),
            0,
            None,
            false,
        )
    }

    fn row_layout(rows: &[CrateRow]) -> Vec<(Option<usize>, usize, PathBuf)> {
        rows.iter()
            .map(|row| (row.track_index(), row.depth, row.path.clone()))
            .collect()
    }

    fn imported_track(path: PathBuf, title: &str) -> ImportedTrack {
        ImportedTrack {
            path,
            title: title.to_owned(),
            ..ImportedTrack::default()
        }
    }

    fn imported_crate(
        name: &str,
        source: ImportSource,
        origin: Option<PathBuf>,
        playlists: Vec<ImportedPlaylist>,
    ) -> ImportedCrate {
        ImportedCrate {
            name: name.to_owned(),
            source,
            origin,
            playlists,
            warnings: Vec::new(),
        }
    }

    fn virtual_track_id(crate_id: &str, playlist: &[usize], track: usize) -> VirtualTrackId {
        VirtualTrackId {
            crate_id: crate_id.to_owned(),
            playlist: playlist.to_vec(),
            track,
        }
    }

    /// Imports one virtual crate whose playlists are given as `(name, [(file, missing)])`.
    /// Present tracks are written to `dir`; missing ones stay off disk like a moved file.
    fn neighbor_crate(
        dir: &Path,
        name: &str,
        playlists: Vec<(&str, Vec<(&str, bool)>)>,
    ) -> (CrateList, String) {
        let mut list = CrateList::new();
        let playlists = playlists
            .into_iter()
            .map(|(playlist_name, tracks)| {
                let mut playlist = ImportedPlaylist::new(playlist_name);
                for (file, missing) in tracks {
                    let path = dir.join(file);
                    if !missing {
                        write_file(&path);
                    }
                    let title = Path::new(file)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or(file);
                    let mut track = imported_track(path, title);
                    track.missing = missing;
                    playlist.tracks.push(track);
                }
                playlist
            })
            .collect::<Vec<_>>();
        list.add_imported_crate(imported_crate(name, ImportSource::M3u, None, playlists));
        let crate_id = list.virtual_crates[0].id.clone();
        (list, crate_id)
    }

    #[test]
    fn folder_scan_filters_supported_audio() {
        let dir = temp_dir("scan");
        let sub = dir.join("nested");
        std::fs::create_dir_all(&sub).unwrap();
        write_file(&dir.join("one.wav"));
        write_file(&dir.join("two.MP3"));
        write_file(&dir.join("notes.txt"));
        write_file(&sub.join("three.flac"));
        write_file(&sub.join("ignore.ogg.tmp"));

        let result = scan_folder(&dir);
        assert_eq!(result.entries.len(), 3);
        assert!(result.entries.iter().any(|entry| entry.format == "WAV"));
        assert!(result.entries.iter().any(|entry| entry.format == "MP3"));
        assert!(result.entries.iter().any(|entry| entry.format == "FLAC"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn crate_json_round_trips() {
        let dir = temp_dir("json");
        write_file(&dir.join("alpha.wav"));
        write_file(&dir.join("beta.mp3"));
        let mut crate_list = CrateList::new();
        crate_list.add_paths(vec![dir.join("alpha.wav"), dir.join("beta.mp3")]);
        crate_list.select(1);
        crate_list.mark_loaded(0, Some(12.0));
        crate_list.auto_next = true;
        crate_list.folders.push(dir.clone());

        let json = crate_list.to_json_pretty().unwrap();
        let restored = CrateList::from_json(&json).unwrap();
        assert_eq!(restored.entries.len(), 2);
        assert_eq!(restored.selected, 1);
        assert_eq!(restored.loaded, Some(0));
        assert!(restored.auto_next);
        assert_eq!(restored.folders, vec![dir.clone()]);

        let file = dir.join("crate.json");
        crate_list.save_to_path(&file).unwrap();
        let from_file = CrateList::load_from_path(&file).unwrap().unwrap();
        assert_eq!(from_file.entries.len(), 2);
        assert_eq!(from_file.loaded, Some(0));
        assert!(from_file.auto_next);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn prev_next_wrap_and_loaded_index_is_tracked() {
        let mut crate_list = CrateList::new();
        crate_list.entries = vec![
            CrateEntry::from_path(PathBuf::from("one.wav")).unwrap(),
            CrateEntry::from_path(PathBuf::from("two.wav")).unwrap(),
            CrateEntry::from_path(PathBuf::from("three.wav")).unwrap(),
        ];
        assert_eq!(crate_list.next(), Some(1));
        assert_eq!(crate_list.next(), Some(2));
        assert_eq!(crate_list.next(), Some(0));
        assert_eq!(crate_list.prev(), Some(2));
        crate_list.mark_loaded(1, Some(42.0));
        assert_eq!(crate_list.loaded, Some(1));
        assert_eq!(crate_list.entries[1].duration, Some(42.0));
    }

    #[test]
    fn schema_version_and_unknown_files_are_handled() {
        let dir = temp_dir("schema");
        write_file(&dir.join("one.wav"));
        let mut value = serde_json::json!({
            "schema_version": 1,
            "entries": [
                {"path": dir.join("one.wav"), "title": "One", "format": "WAV"},
                {"path": dir.join("missing.wav"), "title": "Missing", "format": "WAV"}
            ],
            "folders": [],
            "selected": 4,
            "loaded": 9,
            "auto_next": false
        });
        let restored = CrateList::from_json(&value.to_string()).unwrap();
        assert_eq!(restored.entries.len(), 2);
        assert_eq!(restored.selected, 1);
        assert_eq!(restored.loaded, None);

        value["schema_version"] = serde_json::json!(4);
        assert!(CrateList::from_json(&value.to_string()).is_err());
        value["schema_version"] = serde_json::json!(3);
        assert!(CrateList::from_json(&value.to_string()).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dual_crate_json_round_trips() {
        let dir = temp_dir("dual");
        write_file(&dir.join("alpha.wav"));
        write_file(&dir.join("beta.wav"));
        write_file(&dir.join("gamma.wav"));
        write_file(&dir.join("yankee.mp3"));
        write_file(&dir.join("zulu.mp3"));

        let mut a = CrateList::new();
        a.add_paths(vec![
            dir.join("alpha.wav"),
            dir.join("beta.wav"),
            dir.join("gamma.wav"),
        ]);
        a.select(1);
        a.mark_loaded(2, Some(12.0));
        a.auto_next = true;
        a.folders.push(dir.join("folder-a"));
        a.virtual_crates.push(VirtualCrate {
            id: "m3u:dual".to_owned(),
            name: "Imported".to_owned(),
            source: ImportSource::M3u,
            origin: None,
            playlists: vec![ImportedPlaylist {
                name: "Set".to_owned(),
                tracks: vec![imported_track(dir.join("alpha.wav"), "Alpha imported")],
                children: Vec::new(),
            }],
        });

        let mut b = CrateList::new();
        b.add_paths(vec![dir.join("zulu.mp3"), dir.join("yankee.mp3")]);
        b.select(0);
        b.mark_loaded(0, Some(31.0));
        b.auto_next = false;
        b.folders.push(dir.join("folder-b"));

        let file = dir.join("nested").join("crate.json");
        save_crates_to_path(&a, &b, &file).unwrap();
        let (restored_a, restored_b) = load_crates_from_path(&file).unwrap().unwrap();

        assert_eq!(restored_a.entries.len(), 3);
        assert_eq!(restored_b.entries.len(), 2);
        assert_eq!(
            restored_a
                .entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>(),
            a.entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            restored_b
                .entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>(),
            b.entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>()
        );
        assert_eq!(restored_a.selected, 1);
        assert_eq!(restored_a.loaded, Some(2));
        assert!(restored_a.auto_next);
        assert_eq!(restored_a.folders, vec![dir.join("folder-a")]);
        assert_eq!(restored_b.selected, 0);
        assert_eq!(restored_b.loaded, Some(0));
        assert!(!restored_b.auto_next);
        assert_eq!(restored_b.folders, vec![dir.join("folder-b")]);
        assert_eq!(restored_a.entries[2].duration, Some(12.0));
        assert_eq!(restored_b.entries[0].duration, Some(31.0));
        assert_eq!(restored_a.virtual_crates, a.virtual_crates);
        assert_eq!(restored_a.virtual_crates.len(), 1);
        assert!(restored_a.expanded_virtual.is_empty());
        assert!(restored_a.selected_virtual.is_none());
        assert!(restored_a.loaded_virtual.is_none());
        assert!(restored_b.virtual_crates.is_empty());

        let json = std::fs::read_to_string(&file).unwrap();
        assert!(json.contains("\"schema_version\": 3"));
        assert!(json.contains("\"decks\""));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(value.get("analysis").is_none(), "an empty cache is omitted");
        assert!(value["decks"]["a"].get("analysis").is_none());
        assert!(value["decks"]["b"].get("analysis").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn legacy_single_crate_migrates_into_deck_a() {
        let dir = temp_dir("legacy");
        write_file(&dir.join("one.wav"));
        write_file(&dir.join("two.mp3"));
        let file = dir.join("crate.json");
        let legacy = serde_json::json!({
            "schema_version": 1,
            "entries": [
                {"path": dir.join("two.mp3"), "title": "Two", "format": "MP3", "duration": 9.0},
                {"path": dir.join("one.wav"), "title": "One", "format": "WAV"}
            ],
            "folders": [dir.join("music")],
            "selected": 1,
            "auto_next": true
        });
        std::fs::write(&file, legacy.to_string()).unwrap();

        let (a, b) = load_crates_from_path(&file).unwrap().unwrap();
        assert_eq!(a.entries.len(), 2);
        assert_eq!(a.entries[0].title, "One");
        assert_eq!(a.entries[1].title, "Two");
        assert_eq!(a.selected, 1);
        assert_eq!(a.loaded, None);
        assert!(a.auto_next);
        assert_eq!(a.folders, vec![dir.join("music")]);
        assert!(b.entries.is_empty());
        assert_eq!(b.selected, 0);
        assert_eq!(b.loaded, None);
        assert!(!b.auto_next);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unsupported_dual_schema_versions_are_rejected() {
        let dir = temp_dir("dual-schema");
        let file = dir.join("crate.json");
        for version in [0_u32, 4] {
            let value = serde_json::json!({
                "schema_version": version,
                "decks": {
                    "a": {"entries": [], "folders": [], "selected": 0, "auto_next": false},
                    "b": {"entries": [], "folders": [], "selected": 0, "auto_next": false}
                }
            });
            std::fs::write(&file, value.to_string()).unwrap();
            assert!(load_crates_from_path(&file).is_err());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn extension_matching_is_case_insensitive() {
        assert!(is_supported_audio(Path::new("TRACK.WAV")));
        assert!(is_supported_audio(Path::new("track.Aiff")));
        assert!(!is_supported_audio(Path::new("track.txt")));
    }

    #[test]
    fn scan_folder_filters_extensions_case_insensitively() {
        let dir = temp_dir("case-ext");
        write_file(&dir.join("UPPER.WAV"));
        write_file(&dir.join("Mixed.FlAc"));
        write_file(&dir.join("song.Mp3"));
        write_file(&dir.join("notes.txt"));
        write_file(&dir.join("fake.wav.tmp"));
        write_file(&dir.join("no-extension"));

        let result = scan_folder(&dir);
        assert!(result.root_error.is_none());
        assert_eq!(result.entries.len(), 3);
        assert!(result.entries.iter().any(|entry| entry.format == "WAV"));
        assert!(result.entries.iter().any(|entry| entry.format == "FLAC"));
        assert!(result.entries.iter().any(|entry| entry.format == "MP3"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scan_folder_reports_missing_roots_without_panicking() {
        let dir = temp_dir("missing-root");
        let missing = dir.join("does-not-exist");
        let result = scan_folder(&missing);
        assert_eq!(result.folder, missing);
        assert!(result.entries.is_empty());
        assert_eq!(result.skipped, 0);
        assert!(!result.truncated);
        assert!(result.root_error.is_some());

        let mut list = CrateList::new();
        assert_eq!(list.add_scan(result), 0);
        assert!(list.folders.is_empty());
        assert!(list.visible_rows().is_empty());

        let file = dir.join("not-a-folder.wav");
        write_file(&file);
        let result = scan_folder(&file);
        assert!(result.entries.is_empty());
        assert!(result.root_error.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scan_limits_bound_unsupported_entries_and_depth() {
        let dir = temp_dir("scan-limits");
        for index in 0..6 {
            write_file(&dir.join(format!("note-{index}.txt")));
        }
        let result = scan_folder_with_limits(&dir, 64, 4);
        assert!(result.root_error.is_none());
        assert!(result.entries.is_empty());
        assert!(result.truncated);
        assert_eq!(result.skipped, 0);

        let exact = dir.join("exact");
        std::fs::create_dir_all(&exact).unwrap();
        write_file(&exact.join("one.wav"));
        write_file(&exact.join("two.wav"));
        let result = scan_folder_with_limits(&exact, 64, 2);
        assert_eq!(result.entries.len(), 2);
        assert!(!result.truncated);

        let deep = dir.join("deep");
        std::fs::create_dir_all(deep.join("a").join("b")).unwrap();
        write_file(&deep.join("a").join("b").join("track.wav"));
        let result = scan_folder_with_limits(&deep, 1, 100);
        assert!(result.entries.is_empty());
        assert!(result.truncated);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scan_folder_truncates_pathologically_deep_trees() {
        let dir = temp_dir("deep-tree");
        let mut path = dir.clone();
        for _ in 0..(MAX_SCAN_DEPTH + 3) {
            path.push("d");
            std::fs::create_dir_all(&path).unwrap();
        }
        let result = scan_folder(&dir);
        assert!(result.root_error.is_none());
        assert!(result.entries.is_empty());
        assert!(result.truncated);
        assert_eq!(result.skipped, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scan_folder_does_not_follow_directory_symlinks() {
        let dir = temp_dir("symlink-loop");
        let real = dir.join("real");
        std::fs::create_dir_all(&real).unwrap();
        write_file(&real.join("track.wav"));
        let link = real.join("loop");
        if create_dir_symlink(&dir, &link).is_err() {
            let _ = std::fs::remove_dir_all(dir);
            return;
        }

        let result = scan_folder(&dir);
        assert!(result.root_error.is_none());
        assert_eq!(result.entries.len(), 1);
        assert!(!result.truncated);
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    fn create_dir_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
        std::os::windows::fs::symlink_dir(target, link)
    }

    #[cfg(unix)]
    fn create_dir_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
        std::os::unix::fs::symlink(target, link)
    }

    #[test]
    fn empty_folder_scan_is_not_added_as_a_dead_root() {
        let dir = temp_dir("empty-root");
        let scan = scan_folder(&dir);
        assert!(scan.root_error.is_none());
        assert!(scan.entries.is_empty());
        assert!(!scan.truncated);

        let mut list = CrateList::new();
        assert_eq!(list.add_scan(scan), 0);
        assert!(list.folders.is_empty());
        assert!(list.expanded.is_empty());
        assert!(list.visible_rows().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nested_non_audio_folders_are_pruned_from_visible_rows() {
        let dir = temp_dir("prune-artwork");
        let artwork = dir.join("artwork");
        let deep_art = artwork.join("thumbnails");
        std::fs::create_dir_all(&deep_art).unwrap();
        write_file(&dir.join("track.wav"));
        write_file(&artwork.join("cover.png"));
        write_file(&deep_art.join("thumb.jpg"));
        write_file(&dir.join("notes.txt"));

        let scan = scan_folder(&dir);
        assert!(scan.root_error.is_none());
        assert_eq!(scan.entries.len(), 1);
        assert!(scan.directories.contains(&artwork));
        assert!(scan.directories.contains(&deep_art));

        let mut list = CrateList::new();
        assert_eq!(list.add_scan(scan), 1);
        assert!(list.directories.contains(&artwork));
        list.expand_all();
        let rows = list.visible_rows();
        assert_eq!(
            rows.len(),
            2,
            "only the root folder and its track: {rows:?}"
        );
        assert_eq!(rows[0].kind, CrateRowKind::Folder);
        assert_eq!(rows[0].path, dir);
        assert_eq!(rows[0].track_count, 1);
        assert_eq!(rows[1].track_index(), Some(0));
        assert!(
            rows.iter()
                .all(|row| row.path != artwork && row.path != deep_art),
            "artwork directories leaked into the crate tree: {rows:?}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn add_scan_expands_root_and_rescan_is_idempotent() {
        let dir = temp_dir("add-scan");
        let nested = dir.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        write_file(&dir.join("one.wav"));
        write_file(&nested.join("two.FLAC"));
        write_file(&dir.join("notes.txt"));

        let mut list = CrateList::new();
        assert_eq!(list.add_scan(scan_folder(&dir)), 2);
        assert_eq!(list.folders, vec![dir.clone()]);
        assert!(list.expanded.contains(&dir));
        assert_eq!(list.entries.len(), 2);

        let rows = list.visible_rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].path, dir);
        assert!(rows[0].expanded);
        assert_eq!(rows[0].track_count, 2);
        assert_eq!(rows[1].path, nested);
        assert_eq!(rows[1].depth, 1);
        assert_eq!(rows[1].track_count, 1);
        assert!(!rows[1].expanded);
        assert_eq!(rows[2].track_index(), Some(0));
        assert_eq!(rows[2].depth, 1);

        list.expand_folder(&nested);
        let rows = list.visible_rows();
        let nested_track = rows
            .iter()
            .find(|row| row.track_index() == Some(1))
            .unwrap();
        assert_eq!(nested_track.path, nested.join("two.FLAC"));
        assert_eq!(nested_track.depth, 2);

        assert_eq!(list.add_scan(scan_folder(&dir)), 0);
        assert_eq!(list.folders, vec![dir.clone()]);
        assert_eq!(list.entries.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tree_rows_nest_folders_with_depths_and_recursive_counts() {
        let mut list = model_list(
            &[
                "music/a.wav",
                "music/b.wav",
                "music/other/e.wav",
                "music/sub/c.wav",
                "music/sub/deep/d.wav",
                "loose.wav",
            ],
            &["music"],
        );

        let rows = list.visible_rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, CrateRowKind::Folder);
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[0].label, "music");
        assert_eq!(rows[0].track_count, 5);
        assert!(!rows[0].expanded);
        assert_eq!(rows[1].track_index(), Some(5));
        assert_eq!(rows[1].depth, 0);
        assert_eq!(rows[1].label, "loose");

        list.expand_all();
        let rows = list.visible_rows();
        assert_eq!(
            row_layout(&rows),
            vec![
                (None, 0, PathBuf::from("music")),
                (None, 1, PathBuf::from("music/other")),
                (Some(4), 2, PathBuf::from("music/other/e.wav")),
                (None, 1, PathBuf::from("music/sub")),
                (None, 2, PathBuf::from("music/sub/deep")),
                (Some(3), 3, PathBuf::from("music/sub/deep/d.wav")),
                (Some(2), 2, PathBuf::from("music/sub/c.wav")),
                (Some(0), 1, PathBuf::from("music/a.wav")),
                (Some(1), 1, PathBuf::from("music/b.wav")),
                (Some(5), 0, PathBuf::from("loose.wav")),
            ]
        );
        assert_eq!(rows[0].track_count, 5);
        let other = rows
            .iter()
            .find(|row| row.path == Path::new("music/other"))
            .unwrap();
        assert_eq!(other.track_count, 1);
        let sub = rows
            .iter()
            .find(|row| row.path == Path::new("music/sub"))
            .unwrap();
        assert_eq!(sub.track_count, 2);
        let deep = rows
            .iter()
            .find(|row| row.path == Path::new("music/sub/deep"))
            .unwrap();
        assert_eq!(deep.track_count, 1);
        assert_eq!(deep.depth, 2);
    }

    #[test]
    fn tree_roots_sort_dedup_and_fold_nested_roots() {
        let alpha = PathBuf::from("alpha");
        let zeta = PathBuf::from("zeta");
        let nested = zeta.join("nested");
        let mut list = model_list(
            &["zeta/nested/track.wav", "zeta/root.wav"],
            &["zeta", "zeta/nested", "alpha", "zeta"],
        );

        let rows = list.visible_rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].path, alpha);
        assert_eq!(rows[0].track_count, 0);
        assert_eq!(rows[1].path, zeta);
        assert_eq!(rows[1].track_count, 2);
        assert!(rows.iter().all(|row| row.path != nested));

        list.expand_all();
        let rows = list.visible_rows();
        assert!(rows[0].expanded, "expand_all includes empty roots");
        assert_eq!(rows.iter().filter(|row| row.path == zeta).count(), 1);
        assert_eq!(rows.iter().filter(|row| row.path == nested).count(), 1);
        let nested_row = rows.iter().find(|row| row.path == nested).unwrap();
        assert_eq!(nested_row.depth, 1);
        assert_eq!(nested_row.track_count, 1);
        let nested_track = rows
            .iter()
            .find(|row| row.path == nested.join("track.wav"))
            .unwrap();
        assert_eq!(nested_track.track_index(), Some(1));
        assert_eq!(nested_track.depth, 2);
    }

    #[test]
    fn empty_root_path_does_not_capture_loose_tracks() {
        let list = model_list(&["loose.wav"], &["", "zeta"]);
        let rows = list.visible_rows();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| !row.path.as_os_str().is_empty()));
        assert_eq!(rows[0].path, PathBuf::from("zeta"));
        assert_eq!(rows[1].track_index(), Some(0));
        assert_eq!(rows[1].depth, 0);
    }

    #[test]
    fn collapsing_a_folder_keeps_selection_on_a_visible_folder_row() {
        let root = PathBuf::from("root");
        let mut list = model_list(&["root/x.wav", "a.wav", "b.wav"], &["root"]);
        list.expand_all();
        let index = list
            .entries
            .iter()
            .position(|entry| entry.title == "x")
            .unwrap();
        let row = list
            .visible_rows()
            .iter()
            .position(|row| row.track_index() == Some(index))
            .unwrap();
        list.select_visible(row);

        list.collapse_folder(&root);
        let rows = list.visible_rows();
        assert_eq!(rows.len(), 3);
        assert!(list.selected_row < rows.len());
        assert!(rows[list.selected_row].is_folder());
        assert_eq!(rows[list.selected_row].path, root);

        list.expand_folder(&root);
        assert_eq!(list.selected_visible().unwrap().track_index(), Some(index));
    }

    #[test]
    fn reveal_entry_expands_ancestors_after_collapse() {
        let root = PathBuf::from("library");
        let sub = root.join("sub");
        let deep = sub.join("deep");
        let other = PathBuf::from("other");
        let mut list = model_list(
            &["library/sub/deep/d.wav", "library/top.wav", "other/o.wav"],
            &["library", "other"],
        );
        list.collapse_all();
        let rows = list.visible_rows();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.track_index().is_none()));

        let index = list
            .entries
            .iter()
            .position(|entry| entry.title == "d")
            .unwrap();
        let row = list.reveal_entry(index).unwrap();
        let rows = list.visible_rows();
        assert_eq!(rows[row].track_index(), Some(index));
        assert_eq!(rows[row].path, deep.join("d.wav"));
        assert_eq!(rows[row].depth, 3);
        assert_eq!(list.selected, index);
        assert_eq!(list.selected_row, row);
        assert!(list.expanded.contains(&root));
        assert!(list.expanded.contains(&sub));
        assert!(list.expanded.contains(&deep));
        assert!(!list.expanded.contains(&other));

        list.collapse_folder(&sub);
        let rows = list.visible_rows();
        assert!(rows.iter().all(|row| row.track_index() != Some(index)));
        assert!(list.selected_row < rows.len());
        let row = list.reveal_entry(index).unwrap();
        let rows = list.visible_rows();
        assert_eq!(rows[row].track_index(), Some(index));
        assert_eq!(list.selected_row, row);
    }

    #[test]
    fn step_visible_wraps_and_activate_toggles_folders_and_returns_tracks() {
        let root = PathBuf::from("crate");
        let mut list = model_list(&["crate/a.wav", "crate/b.wav", "loose.wav"], &["crate"]);
        list.collapse_all();
        assert_eq!(list.visible_rows().len(), 2);

        assert_eq!(list.step_visible(1), Some(1));
        assert_eq!(list.selected, 2);
        assert_eq!(list.selected_visible().unwrap().track_index(), Some(2));

        // A huge delta must wrap without overflowing the intermediate `isize` math.
        assert_eq!(list.step_visible(isize::MAX), Some(0));
        assert_eq!(list.selected, 2, "folder rows keep the persisted track");
        assert!(list.selected_visible().unwrap().is_folder());

        assert_eq!(list.step_visible(-1), Some(1));
        assert_eq!(list.step_visible(1), Some(0));

        assert_eq!(
            list.activate_visible(0),
            Some(CrateActivation::Folder {
                path: root.clone(),
                expanded: true,
            })
        );
        assert_eq!(list.selected_row, 0);
        assert_eq!(list.visible_rows().len(), 4);
        assert_eq!(
            list.activate_visible(1),
            Some(CrateActivation::Track {
                index: 0,
                path: root.join("a.wav"),
                title: "a".to_owned(),
            })
        );
        assert_eq!(list.selected, 0);
        assert_eq!(list.selected_row, 1);

        assert_eq!(
            list.activate_visible(0),
            Some(CrateActivation::Folder {
                path: root.clone(),
                expanded: false,
            })
        );
        assert_eq!(list.selected_row, 0);
        assert_eq!(list.visible_rows().len(), 2);
        assert!(list.activate_visible(9).is_none());
        assert!(list.select_visible(9).is_none());
    }

    #[test]
    fn schema_v3_round_trip_keeps_tree_state_runtime_only() {
        let dir = temp_dir("schema-tree");
        let mut list = model_list(&["archive/a.wav", "loose.wav"], &["archive"]);
        list.expand_all();
        list.mark_loaded(0, Some(3.5));
        list.auto_next = true;
        let row = list
            .visible_rows()
            .iter()
            .position(|row| row.track_index() == Some(0))
            .unwrap();
        list.select_visible(row);
        assert_eq!(list.selected, 0);
        assert_eq!(list.selected_row, row);
        assert!(!list.expanded.is_empty());

        let json = list.to_json_pretty().unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schema_version"].as_u64(), Some(3));
        assert!(value.get("expanded").is_none());
        assert!(value.get("directories").is_none());
        assert!(value.get("selected_row").is_none());
        assert!(value.get("expanded_virtual").is_none());
        assert!(value.get("selected_virtual").is_none());
        assert!(value.get("loaded_virtual").is_none());
        assert!(value.get("decks").is_none());

        let restored = CrateList::from_json(&json).unwrap();
        assert_eq!(restored.entries.len(), 2);
        assert_eq!(restored.folders, list.folders);
        assert_eq!(restored.selected, 0);
        assert_eq!(restored.loaded, Some(0));
        assert!(restored.auto_next);
        assert!(restored.expanded.is_empty());
        assert!(restored.directories.is_empty());
        assert_eq!(restored.selected_row, 0);
        assert_eq!(restored.entries[0].duration, Some(3.5));
        assert!(restored.expanded_virtual.is_empty());
        assert!(restored.selected_virtual.is_none());
        assert!(restored.loaded_virtual.is_none());

        let file = dir.join("crates.json");
        save_crates_to_path(&list, &CrateList::new(), &file).unwrap();
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(!raw.contains("\"expanded\""));
        assert!(!raw.contains("\"directories\""));
        assert!(!raw.contains("\"selected_row\""));
        assert!(!raw.contains("\"expanded_virtual\""));
        assert!(!raw.contains("\"selected_virtual\""));
        assert!(!raw.contains("\"loaded_virtual\""));
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let decks = value["decks"].as_object().unwrap();
        for deck in ["a", "b"] {
            let deck = decks.get(deck).unwrap().as_object().unwrap();
            assert!(deck.get("expanded").is_none());
            assert!(deck.get("directories").is_none());
            assert!(deck.get("selected_row").is_none());
            assert!(deck.get("expanded_virtual").is_none());
            assert!(deck.get("selected_virtual").is_none());
            assert!(deck.get("loaded_virtual").is_none());
        }

        let (restored_a, restored_b) = load_crates_from_path(&file).unwrap().unwrap();
        assert_eq!(restored_a.entries.len(), 2);
        assert_eq!(restored_a.folders, list.folders);
        assert_eq!(restored_a.selected, 0);
        assert_eq!(restored_a.loaded, Some(0));
        assert!(restored_a.auto_next);
        assert!(restored_a.expanded.is_empty());
        assert_eq!(restored_a.selected_row, 0);
        assert!(restored_a.directories.is_empty());
        assert!(restored_a.expanded_virtual.is_empty());
        assert!(restored_a.selected_virtual.is_none());
        assert!(restored_a.loaded_virtual.is_none());
        assert!(restored_b.entries.is_empty());
        assert!(restored_b.expanded.is_empty());
        assert!(restored_b.directories.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn schema_v2_dual_file_loads_losslessly_with_empty_virtual_state() {
        let dir = temp_dir("v2-load");
        let track = dir.join("alpha.wav");
        write_file(&track);
        let file = dir.join("crate.json");
        let legacy = serde_json::json!({
            "schema_version": 2,
            "decks": {
                "a": {
                    "entries": [
                        {"path": track, "title": "Alpha", "format": "WAV", "duration": 12.5}
                    ],
                    "folders": [dir.join("music")],
                    "selected": 0,
                    "loaded": 0,
                    "auto_next": true
                },
                "b": {
                    "entries": [],
                    "folders": [],
                    "selected": 0,
                    "loaded": null,
                    "auto_next": false
                }
            }
        });
        std::fs::write(&file, legacy.to_string()).unwrap();

        let (a, b, cache) = load_crates_with_cache(&file).unwrap().unwrap();
        assert_eq!(a.entries.len(), 1);
        assert_eq!(a.entries[0].title, "Alpha");
        assert_eq!(a.entries[0].duration, Some(12.5));
        assert_eq!(a.folders, vec![dir.join("music")]);
        assert_eq!(a.selected, 0);
        assert_eq!(a.loaded, Some(0));
        assert!(a.auto_next);
        assert!(a.virtual_crates.is_empty());
        assert!(a.expanded_virtual.is_empty());
        assert!(a.selected_virtual.is_none());
        assert!(a.loaded_virtual.is_none());
        assert!(b.entries.is_empty());
        assert!(b.virtual_crates.is_empty());
        assert_eq!(b.selected, 0);
        assert_eq!(b.loaded, None);
        assert!(!b.auto_next);
        assert!(cache.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn schema_v3_round_trip_persists_one_shared_analysis_cache_at_root() {
        let dir = temp_dir("cache-share");
        let track = dir.join("cache-me.wav");
        write_file(&track);
        let fingerprint = FileFingerprint::from_path(&track).unwrap();
        let mut analysis = TrackAnalysis::new(fingerprint);
        analysis.set_bpm(128.0, 0.9);
        analysis.set_key(MusicalKey::minor(9), 0.7);
        let mut cache = TrackAnalysisCache::new();
        cache.insert(track.clone(), fingerprint, analysis);

        let mut a = CrateList::new();
        a.add_paths(vec![track.clone()]);
        let mut b = CrateList::new();
        b.add_paths(vec![track.clone()]);

        let file = dir.join("nested").join("crate.json");
        save_crates_with_cache(&a, &b, &cache, &file).unwrap();

        let raw = std::fs::read_to_string(&file).unwrap();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["schema_version"].as_u64(), Some(3));
        assert_eq!(
            value["analysis"].as_object().map(serde_json::Map::len),
            Some(1),
            "the cache is a single root-level map"
        );
        assert!(
            value["decks"]["a"].get("analysis").is_none(),
            "no deck-local cache"
        );
        assert!(
            value["decks"]["b"].get("analysis").is_none(),
            "no deck-local cache"
        );

        let (restored_a, restored_b, restored_cache) =
            load_crates_with_cache(&file).unwrap().unwrap();
        // Both decks share the one cache that came back from the root of the file.
        assert_eq!(restored_cache, cache);
        assert_eq!(restored_cache.len(), 1);
        assert_eq!(restored_cache.get(&track).unwrap().bpm, Some(128.0));
        assert_eq!(restored_a.entries.len(), 1);
        assert_eq!(restored_b.entries.len(), 1);
        assert!(restored_a.virtual_crates.is_empty());
        assert!(restored_b.virtual_crates.is_empty());
        assert_eq!(
            load_crates_from_path(&file)
                .unwrap()
                .unwrap()
                .0
                .entries
                .len(),
            1,
            "the compatibility loader still reads the same file"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn compatibility_save_preserves_the_existing_shared_cache() {
        let dir = temp_dir("cache-preserve");
        let track = dir.join("keep-me.wav");
        write_file(&track);
        let mut analysis = TrackAnalysis::default();
        analysis.set_bpm(140.0, 0.8);
        let mut cache = TrackAnalysisCache::new();
        cache.insert_analysis(track.clone(), analysis);

        let file = dir.join("crate.json");
        save_crates_with_cache(&CrateList::new(), &CrateList::new(), &cache, &file).unwrap();
        save_crates_to_path(&CrateList::new(), &CrateList::new(), &file).unwrap();

        let (_, _, restored) = load_crates_with_cache(&file).unwrap().unwrap();
        assert_eq!(restored, cache);
        assert_eq!(restored.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn variable_beat_grid_and_hot_cues_round_trip_through_the_shared_cache() {
        let dir = temp_dir("cache-grid");
        let variable_path = dir.join("variable.wav");
        let constant_path = dir.join("constant.wav");
        write_file(&variable_path);
        write_file(&constant_path);

        let mut variable = TrackAnalysis::new(FileFingerprint::from_path(&variable_path).unwrap());
        variable.set_bpm(140.0, 0.8);
        variable.beat_grid = Some(BeatGrid {
            bpm: 140.0,
            first_beat_seconds: 0.1,
            beats: vec![0.1, 0.528, 0.957],
            downbeats: vec![0.1, 1.385],
            bars: vec![0.1],
            kind: BeatGridKind::Variable,
        });
        variable.hot_cues.push(HotCue {
            index: 0,
            position_seconds: 0.1,
            label: Some("Intro".to_owned()),
            color: Some(0x00FF88),
        });

        let mut constant = TrackAnalysis::new(FileFingerprint::from_path(&constant_path).unwrap());
        constant.set_bpm(120.0, 0.9);
        constant.beat_grid = BeatGrid::constant(120.0, 0.0);

        let mut cache = TrackAnalysisCache::new();
        cache.insert_analysis(variable_path.clone(), variable.clone());
        cache.insert_analysis(constant_path.clone(), constant.clone());

        let file = dir.join("crate.json");
        save_crates_with_cache(&CrateList::new(), &CrateList::new(), &cache, &file).unwrap();

        let raw = std::fs::read_to_string(&file).unwrap();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let variable_grid =
            &value["analysis"][path_cache_key(&variable_path)]["analysis"]["beat_grid"];
        assert!(
            variable_grid.get("kind").is_none(),
            "variable is the default grid kind"
        );
        assert_eq!(variable_grid["beats"].as_array().map(Vec::len), Some(3));
        assert_eq!(variable_grid["downbeats"].as_array().map(Vec::len), Some(2));
        assert_eq!(variable_grid["bars"].as_array().map(Vec::len), Some(1));
        let constant_grid =
            &value["analysis"][path_cache_key(&constant_path)]["analysis"]["beat_grid"];
        assert_eq!(constant_grid["kind"], "constant");
        assert!(constant_grid.get("beats").is_none());
        assert!(constant_grid.get("downbeats").is_none());
        assert!(constant_grid.get("bars").is_none());

        let (_, _, restored) = load_crates_with_cache(&file).unwrap().unwrap();
        let restored_variable = restored.get(&variable_path).unwrap();
        assert_eq!(restored_variable, &variable);
        assert_eq!(
            restored_variable.hot_cues[0].label.as_deref(),
            Some("Intro")
        );
        assert_eq!(restored.get(&constant_path), Some(&constant));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn filesystem_and_virtual_crates_coexist_in_visible_rows() {
        let dir = temp_dir("virtual-coexist");
        let open1 = dir.join("open1.wav");
        let open2 = dir.join("open2.wav");
        let warm = dir.join("warm.wav");
        let peak = dir.join("peak.wav");
        for path in [&open1, &open2, &warm, &peak] {
            write_file(path);
        }

        let mut warmup = ImportedPlaylist::new("Warmup");
        warmup.tracks.push(imported_track(warm.clone(), "warm"));
        let mut opening = ImportedPlaylist::new("Opening");
        opening.tracks.push(imported_track(open1.clone(), "open1"));
        opening.tracks.push(imported_track(open2.clone(), "open2"));
        opening.children.push(warmup);
        let mut peak_list = ImportedPlaylist::new("Peak");
        peak_list.tracks.push(imported_track(peak.clone(), "peak"));

        let imported = imported_crate(
            "Club Set",
            ImportSource::Rekordbox,
            Some(dir.join("rekordbox.xml")),
            vec![opening, peak_list],
        );

        let mut list = model_list(&["music/a.wav", "loose.wav"], &["music"]);
        list.expand_all();
        let summary = list.add_imported_crate(imported);
        assert_eq!(summary.tracks, 4);
        assert_eq!(summary.playlists, 3);
        assert_eq!(summary.missing, 0);
        assert_eq!(summary.skipped, 0);
        assert!(!summary.replaced);
        let crate_id = list.virtual_crates[0].id.clone();

        let rows = list.visible_rows();
        assert_eq!(
            rows.iter()
                .map(|row| (row.label.clone(), row.depth, row.kind.clone()))
                .collect::<Vec<_>>(),
            vec![
                ("music".to_owned(), 0, CrateRowKind::Folder),
                ("a".to_owned(), 1, CrateRowKind::Track { index: 0 }),
                ("loose".to_owned(), 0, CrateRowKind::Track { index: 1 }),
                (
                    "Club Set".to_owned(),
                    0,
                    CrateRowKind::VirtualFolder {
                        crate_id: crate_id.clone(),
                        playlist: Vec::new(),
                    },
                ),
                (
                    "Opening".to_owned(),
                    1,
                    CrateRowKind::VirtualFolder {
                        crate_id: crate_id.clone(),
                        playlist: vec![0],
                    },
                ),
                (
                    "Warmup".to_owned(),
                    2,
                    CrateRowKind::VirtualFolder {
                        crate_id: crate_id.clone(),
                        playlist: vec![0, 0],
                    },
                ),
                (
                    "open1".to_owned(),
                    2,
                    CrateRowKind::VirtualTrack {
                        id: virtual_track_id(&crate_id, &[0], 0),
                    },
                ),
                (
                    "open2".to_owned(),
                    2,
                    CrateRowKind::VirtualTrack {
                        id: virtual_track_id(&crate_id, &[0], 1),
                    },
                ),
                (
                    "Peak".to_owned(),
                    1,
                    CrateRowKind::VirtualFolder {
                        crate_id: crate_id.clone(),
                        playlist: vec![1],
                    },
                ),
                (
                    "peak".to_owned(),
                    2,
                    CrateRowKind::VirtualTrack {
                        id: virtual_track_id(&crate_id, &[1], 0),
                    },
                ),
            ]
        );
        assert_eq!(rows[0].track_count, 1);
        assert_eq!(rows[3].track_count, 4, "recursive virtual crate count");
        assert_eq!(rows[4].track_count, 3, "recursive playlist count");
        assert_eq!(rows[5].track_count, 1);
        assert!(rows[3].is_virtual() && rows[3].is_folder());
        assert!(rows[6].is_virtual() && !rows[6].is_folder());
        assert!(rows[6].virtual_track_id().is_some());
        assert!(rows[0..3].iter().all(|row| !row.is_virtual()));
        assert!(rows[3..].iter().all(CrateRow::is_virtual));
        assert!(rows[0..3].iter().all(|row| !row.missing));
        assert_eq!(rows[6].path, open1);
        assert_eq!(rows[7].path, open2);
        assert_eq!(rows[9].path, peak);
        assert!(rows[3].path.as_os_str().is_empty());
        assert!(rows[3].expanded);
        assert!(rows[4].expanded);
        assert!(!rows[5].expanded);

        // A nested playlist expands in place with a deeper track row.
        assert!(list.toggle_virtual_folder(&crate_id, &[0, 0]));
        let rows = list.visible_rows();
        let warm_row = rows
            .iter()
            .position(|row| row.label == "warm")
            .expect("warm track row");
        assert_eq!(rows[warm_row].depth, 3);
        assert_eq!(
            rows[warm_row].virtual_track_id(),
            Some(&virtual_track_id(&crate_id, &[0, 0], 0))
        );
        assert!(!list.toggle_virtual_folder(&crate_id, &[]));
        let rows = list.visible_rows();
        assert_eq!(rows.len(), 4, "collapsed virtual crate is one root row");
        assert!(!rows[3].expanded);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn virtual_rows_render_when_the_local_tree_is_empty() {
        let dir = temp_dir("virtual-only");
        let track = dir.join("only.wav");
        write_file(&track);
        let mut playlist = ImportedPlaylist::new("Only Set");
        playlist.tracks.push(imported_track(track.clone(), "only"));

        let mut list = CrateList::new();
        list.add_imported_crate(imported_crate(
            "Solo",
            ImportSource::M3u,
            None,
            vec![playlist],
        ));
        let rows = list.visible_rows();
        assert!(list.entries.is_empty());
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].label, "Solo");
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[0].track_count, 1);
        assert_eq!(rows[1].label, "Only Set");
        assert_eq!(rows[1].depth, 1);
        assert_eq!(rows[2].label, "only");
        assert_eq!(rows[2].path, track);
        assert_eq!(rows[2].depth, 2);
        assert!(list.selected_visible().is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stable_virtual_ids_survive_reordering_and_new_imports() {
        let dir = temp_dir("virtual-stable");
        let alpha_file = dir.join("alpha.wav");
        let deep_file = dir.join("deep.wav");
        let zulu_file = dir.join("zulu.wav");
        let aardvark_file = dir.join("aardvark.wav");
        for path in [&alpha_file, &deep_file, &zulu_file, &aardvark_file] {
            write_file(path);
        }

        let mut alpha_playlist = ImportedPlaylist::new("Alpha Set");
        alpha_playlist
            .tracks
            .push(imported_track(alpha_file, "alpha"));

        let mut deep = ImportedPlaylist::new("Deep");
        deep.tracks.push(imported_track(deep_file, "deep"));
        let mut hard = ImportedPlaylist::new("Hard");
        hard.tracks.push(imported_track(zulu_file, "zulu"));
        hard.children.push(deep);

        let mut list = CrateList::new();
        list.add_imported_crate(imported_crate(
            "Alpha Selection",
            ImportSource::Rekordbox,
            None,
            vec![alpha_playlist],
        ));
        let alpha_id = virtual_crate_id(ImportSource::Rekordbox, None, "Alpha Selection");
        list.add_imported_crate(imported_crate(
            "Zulu Selection",
            ImportSource::Rekordbox,
            None,
            vec![hard],
        ));
        let zulu_id = virtual_crate_id(ImportSource::Rekordbox, None, "Zulu Selection");
        // Auto-expansion stops at direct children; open the nested set explicitly.
        assert!(list.toggle_virtual_folder(&zulu_id, &[0, 0]));
        let deep_id = virtual_track_id(&zulu_id, &[0, 0], 0);
        assert_eq!(
            list.visible_rows()
                .iter()
                .find(|row| row.virtual_track_id() == Some(&deep_id))
                .map(|row| row.depth),
            Some(3)
        );

        let mut aardvark_playlist = ImportedPlaylist::new("Aardvark Set");
        aardvark_playlist
            .tracks
            .push(imported_track(aardvark_file, "aardvark"));
        list.add_imported_crate(imported_crate(
            "Aardvark",
            ImportSource::Rekordbox,
            None,
            vec![aardvark_playlist],
        ));

        let rows = list.visible_rows();
        let root_labels = rows
            .iter()
            .filter_map(|row| match &row.kind {
                CrateRowKind::VirtualFolder { playlist, .. } if playlist.is_empty() => {
                    Some(row.label.as_str())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            root_labels,
            ["Aardvark", "Alpha Selection", "Zulu Selection"]
        );
        assert_eq!(list.virtual_crates.len(), 3);
        assert!(list.virtual_crate(&alpha_id).is_some());
        assert!(list.virtual_crate(&zulu_id).is_some());
        assert!(
            list.expanded_virtual
                .contains(&(zulu_id.clone(), vec![0, 0])),
            "an unrelated re-sort must not collapse virtual folders"
        );
        let rows = list.visible_rows();
        let deep_row = rows
            .iter()
            .find(|row| row.virtual_track_id() == Some(&deep_id))
            .expect("the stable id still resolves to a row");
        assert_eq!(deep_row.depth, 3);
        assert_eq!(
            list.virtual_track(&deep_id)
                .map(|track| track.title.as_str()),
            Some("deep")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reimporting_the_same_origin_replaces_only_that_virtual_crate() {
        let dir = temp_dir("virtual-reimport");
        let first = dir.join("first.wav");
        let second = dir.join("second.wav");
        let other = dir.join("other.wav");
        for path in [&first, &second, &other] {
            write_file(path);
        }
        let origin = dir.join("rekordbox.xml");

        let mut set = ImportedPlaylist::new("Set");
        set.tracks.push(imported_track(first.clone(), "first"));
        set.tracks.push(imported_track(second.clone(), "second"));
        let mut list = CrateList::new();
        let summary = list.add_imported_crate(imported_crate(
            "Import",
            ImportSource::Rekordbox,
            Some(origin.clone()),
            vec![set],
        ));
        assert!(!summary.replaced);
        let crate_id = virtual_crate_id(ImportSource::Rekordbox, Some(&origin), "Import");
        assert_eq!(list.virtual_crates[0].id, crate_id);
        assert_eq!(list.virtual_crates.len(), 1);

        let old_track = virtual_track_id(&crate_id, &[0], 0);
        list.reveal_virtual_track(&old_track).unwrap();
        list.mark_loaded_virtual(old_track.clone());
        assert!(list.selected_virtual.is_some());
        assert!(list.loaded_virtual.is_some());

        let mut other_set = ImportedPlaylist::new("Other Set");
        other_set
            .tracks
            .push(imported_track(other.clone(), "other"));
        let other_summary = list.add_imported_crate(imported_crate(
            "Other Library",
            ImportSource::Serato,
            Some(dir.join("serato")),
            vec![other_set],
        ));
        assert!(!other_summary.replaced);
        let other_id = list
            .virtual_crates
            .iter()
            .find(|virtual_crate| virtual_crate.name == "Other Library")
            .unwrap()
            .id
            .clone();
        let other_track = virtual_track_id(&other_id, &[0], 0);
        assert!(list.virtual_track(&other_track).is_some());

        // Point the selection back into the crate that is about to be replaced.
        list.reveal_virtual_track(&old_track).unwrap();
        assert_eq!(list.selected_virtual.as_ref(), Some(&old_track));

        let mut replacement = ImportedPlaylist::new("Set");
        replacement
            .tracks
            .push(imported_track(second.clone(), "second renamed"));
        let summary = list.add_imported_crate(imported_crate(
            "Import renamed",
            ImportSource::Rekordbox,
            Some(origin.clone()),
            vec![replacement],
        ));
        assert!(summary.replaced);
        assert_eq!(summary.name, "Import renamed");
        assert_eq!(summary.tracks, 1);
        assert_eq!(summary.playlists, 1);
        assert_eq!(list.virtual_crates.len(), 2, "no duplicate virtual crate");
        assert_eq!(list.virtual_crate(&crate_id).unwrap().id, crate_id);
        let replaced = list.virtual_crate(&crate_id).unwrap();
        assert_eq!(replaced.name, "Import renamed");
        assert_eq!(replaced.playlists[0].tracks.len(), 1);
        assert_eq!(replaced.playlists[0].tracks[0].title, "second renamed");
        assert!(
            list.selected_virtual.is_none(),
            "selection into the replaced crate is cleared"
        );
        assert!(list.loaded_virtual.is_none());
        assert_eq!(
            list.virtual_crate(&other_id).unwrap().playlists[0]
                .tracks
                .len(),
            1,
            "the other virtual crate is untouched"
        );
        assert!(
            list.virtual_track(&other_track).is_some(),
            "the other crate's stable id still resolves"
        );
        assert!(list.expanded_virtual.contains(&(other_id, Vec::new())));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_virtual_tracks_are_flagged_and_analysis_stays_in_memory() {
        let dir = temp_dir("virtual-missing");
        let present = dir.join("present.wav");
        write_file(&present);
        let gone = dir.join("gone.wav");
        let unsupported = dir.join("notes.txt");
        write_file(&unsupported);

        let mut present_track = imported_track(present.clone(), "present");
        present_track.analysis.set_bpm(140.0, 0.9);
        present_track.analysis.set_key(MusicalKey::minor(9), 0.8);
        let present_fingerprint = FileFingerprint::from_path(&present).unwrap();
        let mut gone_track = imported_track(gone.clone(), "gone");
        gone_track.analysis.set_bpm(128.0, 0.5);
        let mut playlist = ImportedPlaylist::new("Set");
        playlist.tracks.push(present_track);
        playlist.tracks.push(gone_track);
        playlist.tracks.push(imported_track(unsupported, "notes"));

        let mut list = CrateList::new();
        let summary = list.add_imported_crate(imported_crate(
            "Missing Set",
            ImportSource::M3u,
            None,
            vec![playlist],
        ));
        assert_eq!(summary.tracks, 2);
        assert_eq!(summary.missing, 1);
        assert_eq!(summary.skipped, 1);
        let crate_id = list.virtual_crates[0].id.clone();
        let present_id = virtual_track_id(&crate_id, &[0], 0);
        let gone_id = virtual_track_id(&crate_id, &[0], 1);

        let present_track = list.virtual_track(&present_id).unwrap();
        assert!(!present_track.missing);
        assert_eq!(present_track.analysis.fingerprint, present_fingerprint);
        assert_eq!(present_track.analysis.source, AnalysisSource::Import);
        assert_eq!(present_track.analysis.bpm, Some(140.0));

        let gone_track = list.virtual_track(&gone_id).unwrap();
        assert!(gone_track.missing);
        assert!(gone_track.analysis.fingerprint.is_empty());
        // Pure imported-metadata lookup: no tag read or stat for the missing file.
        let analysis = list.virtual_track_analysis(&gone_id).unwrap();
        assert_eq!(analysis.bpm, Some(128.0));
        let rows = list.visible_rows();
        let gone_row = rows
            .iter()
            .find(|row| row.virtual_track_id() == Some(&gone_id))
            .unwrap();
        assert!(gone_row.missing);
        assert_eq!(gone_row.label, "gone");
        assert_eq!(gone_row.path, gone);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn virtual_selection_navigation_and_activation_keep_markers_in_sync() {
        let dir = temp_dir("virtual-select");
        let local = dir.join("local.wav");
        let imported_file = dir.join("imported.wav");
        write_file(&local);
        write_file(&imported_file);

        let mut list = CrateList::new();
        list.add_paths(vec![local.clone()]);
        let mut playlist = ImportedPlaylist::new("Set");
        playlist
            .tracks
            .push(imported_track(imported_file.clone(), "imported"));
        list.add_imported_crate(imported_crate(
            "Selection Set",
            ImportSource::Rekordbox,
            Some(dir.join("rekordbox.xml")),
            vec![playlist],
        ));
        let crate_id = list.virtual_crates[0].id.clone();
        let id = virtual_track_id(&crate_id, &[0], 0);

        let rows = list.visible_rows();
        let local_row = rows
            .iter()
            .position(|row| row.track_index().is_some())
            .unwrap();
        let virtual_row = rows
            .iter()
            .position(|row| row.virtual_track_id() == Some(&id))
            .unwrap();

        list.select_visible(local_row);
        let local_selected = list.selected;
        assert!(list.selected_virtual.is_none());

        list.select_visible(virtual_row);
        assert_eq!(list.selected_virtual.as_ref(), Some(&id));
        assert_eq!(
            list.selected, local_selected,
            "virtual rows do not move the persisted local entry"
        );

        // A folder row leaves the virtual marker alone.
        let folder_row = rows.iter().position(CrateRow::is_folder).unwrap();
        list.select_visible(folder_row);
        assert!(list.selected_visible().unwrap().is_folder());
        assert_eq!(list.selected_virtual.as_ref(), Some(&id));

        list.select_visible(local_row);
        assert!(list.selected_virtual.is_none());
        assert_eq!(
            list.selected_visible().unwrap().track_index(),
            Some(list.selected)
        );

        // Enter on the virtual root toggles it and reports the stable id.
        list.select_visible(virtual_row);
        let activation = list.activate_visible(folder_row);
        assert_eq!(
            activation,
            Some(CrateActivation::VirtualFolder {
                crate_id: crate_id.clone(),
                playlist: Vec::new(),
                expanded: false,
            })
        );
        assert_eq!(list.selected_row, folder_row);
        assert_eq!(
            list.visible_rows().len(),
            1 + 1,
            "local track plus the virtual root"
        );
        let activation = list.activate_visible(folder_row).unwrap();
        assert!(matches!(
            activation,
            CrateActivation::VirtualFolder { expanded: true, .. }
        ));

        let rows = list.visible_rows();
        let virtual_row = rows
            .iter()
            .position(|row| row.virtual_track_id() == Some(&id))
            .unwrap();
        assert_eq!(
            list.activate_visible(virtual_row),
            Some(CrateActivation::VirtualTrack {
                id: id.clone(),
                path: imported_file.clone(),
                title: "imported".to_owned(),
                missing: false,
            })
        );
        assert_eq!(list.selected_virtual.as_ref(), Some(&id));

        // Stepping the cursor onto a virtual track selects it too.
        list.select_visible(local_row);
        assert!(list.selected_virtual.is_none());
        assert_eq!(list.step_visible(virtual_row as isize), Some(virtual_row));
        assert_eq!(list.selected_virtual.as_ref(), Some(&id));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mark_loaded_virtual_moves_the_virtual_load_marker() {
        let dir = temp_dir("virtual-loaded");
        let local = dir.join("local.wav");
        let imported_file = dir.join("imported.wav");
        write_file(&local);
        write_file(&imported_file);

        let mut list = CrateList::new();
        list.add_paths(vec![local]);
        let mut playlist = ImportedPlaylist::new("Set");
        playlist
            .tracks
            .push(imported_track(imported_file, "imported"));
        list.add_imported_crate(imported_crate(
            "Loaded Set",
            ImportSource::M3u,
            None,
            vec![playlist],
        ));
        let crate_id = list.virtual_crates[0].id.clone();
        let id = virtual_track_id(&crate_id, &[0], 0);

        list.mark_loaded(0, Some(4.0));
        assert_eq!(list.loaded, Some(0));
        assert!(list.loaded_virtual.is_none());

        list.mark_loaded_virtual(id.clone());
        assert_eq!(list.loaded_virtual.as_ref(), Some(&id));
        assert_eq!(list.selected_virtual.as_ref(), Some(&id));
        assert_eq!(list.loaded, None);
        assert_eq!(list.entries.len(), 1, "virtual loads keep local entries");

        list.mark_loaded(0, Some(5.0));
        assert!(list.loaded_virtual.is_none());
        assert_eq!(list.loaded, Some(0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reveal_virtual_track_expands_every_ancestor_playlist() {
        let dir = temp_dir("virtual-reveal");
        let deep_file = dir.join("deep.wav");
        write_file(&deep_file);
        let mut deep = ImportedPlaylist::new("Deep");
        deep.tracks.push(imported_track(deep_file, "deep"));
        let mut hard = ImportedPlaylist::new("Hard");
        hard.tracks
            .push(imported_track(dir.join("hard.wav"), "hard"));
        hard.children.push(deep);
        let mut playlist = ImportedPlaylist::new("Top");
        playlist.children.push(hard);

        let mut list = CrateList::new();
        list.add_imported_crate(imported_crate(
            "Reveal Set",
            ImportSource::Rekordbox,
            None,
            vec![playlist],
        ));
        let crate_id = list.virtual_crates[0].id.clone();
        assert!(
            list.expanded_virtual.contains(&(crate_id.clone(), vec![0])),
            "direct children are auto-expanded"
        );
        assert!(
            !list
                .expanded_virtual
                .contains(&(crate_id.clone(), vec![0, 0]))
        );
        assert!(!list.toggle_virtual_folder(&crate_id, &[]));
        assert_eq!(list.visible_rows().len(), 1);

        let id = virtual_track_id(&crate_id, &[0, 0, 0], 0);
        let row = list.reveal_virtual_track(&id).unwrap();
        assert!(list.expanded_virtual.contains(&(crate_id.clone(), vec![])));
        assert!(list.expanded_virtual.contains(&(crate_id.clone(), vec![0])));
        assert!(
            list.expanded_virtual
                .contains(&(crate_id.clone(), vec![0, 0]))
        );
        assert!(
            list.expanded_virtual
                .contains(&(crate_id.clone(), vec![0, 0, 0]))
        );
        assert_eq!(list.selected_virtual.as_ref(), Some(&id));
        assert_eq!(list.selected_row, row);
        assert_eq!(
            list.selected_visible().unwrap().virtual_track_id(),
            Some(&id)
        );
        assert_eq!(list.visible_rows()[row].depth, 4);
        assert_eq!(list.visible_rows()[row].label, "deep");

        // A stale id does not create bogus expansion state.
        let stale = virtual_track_id("missing:crate", &[0], 0);
        assert_eq!(list.reveal_virtual_track(&stale), None);
        assert!(
            !list
                .expanded_virtual
                .iter()
                .any(|(id, _)| id == "missing:crate")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn virtual_neighbor_steps_and_wraps_within_one_playlist() {
        let dir = temp_dir("virtual-neighbor-step");
        let (list, crate_id) = neighbor_crate(
            &dir,
            "Neighbor Set",
            vec![(
                "Set",
                vec![("a.wav", false), ("b.wav", false), ("c.wav", false)],
            )],
        );
        let ids = [0, 1, 2].map(|track| virtual_track_id(&crate_id, &[0], track));

        assert_eq!(list.virtual_neighbor(&ids[0], 1), Some(ids[1].clone()));
        assert_eq!(list.virtual_neighbor(&ids[1], 1), Some(ids[2].clone()));
        assert_eq!(list.virtual_neighbor(&ids[1], -1), Some(ids[0].clone()));
        assert_eq!(list.virtual_neighbor(&ids[2], -1), Some(ids[1].clone()));

        // Wrap at both playlist ends.
        assert_eq!(list.virtual_neighbor(&ids[2], 1), Some(ids[0].clone()));
        assert_eq!(list.virtual_neighbor(&ids[0], -1), Some(ids[2].clone()));
        assert_eq!(list.virtual_neighbor(&ids[0], 2), Some(ids[2].clone()));
        assert_eq!(list.virtual_neighbor(&ids[0], -2), Some(ids[1].clone()));

        // No direction means no step, and lookups never move the runtime markers.
        assert_eq!(list.virtual_neighbor(&ids[0], 0), None);
        assert!(list.selected_virtual.is_none());
        assert!(list.loaded_virtual.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn virtual_neighbor_skips_missing_middle_and_missing_current() {
        let dir = temp_dir("virtual-neighbor-missing");
        let (list, crate_id) = neighbor_crate(
            &dir,
            "Missing Neighbor Set",
            vec![(
                "Set",
                vec![("a.wav", false), ("gone.wav", true), ("c.wav", false)],
            )],
        );
        let a = virtual_track_id(&crate_id, &[0], 0);
        let gone = virtual_track_id(&crate_id, &[0], 1);
        let c = virtual_track_id(&crate_id, &[0], 2);
        assert!(list.virtual_track(&gone).unwrap().missing);

        assert_eq!(list.virtual_neighbor(&a, 1), Some(c.clone()));
        assert_eq!(list.virtual_neighbor(&c, -1), Some(a.clone()));
        // Stepping away from a missing current track still lands on a playable peer.
        assert_eq!(list.virtual_neighbor(&gone, 1), Some(c.clone()));
        assert_eq!(list.virtual_neighbor(&gone, -1), Some(a));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn virtual_neighbor_returns_none_when_every_track_is_missing() {
        let dir = temp_dir("virtual-neighbor-all-missing");
        let (list, crate_id) = neighbor_crate(
            &dir,
            "All Missing Set",
            vec![("Set", vec![("gone-one.wav", true), ("gone-two.wav", true)])],
        );
        let first = virtual_track_id(&crate_id, &[0], 0);
        assert!(list.virtual_track(&first).unwrap().missing);
        assert_eq!(list.virtual_neighbor(&first, 1), None);
        assert_eq!(list.virtual_neighbor(&first, -1), None);
        assert_eq!(list.virtual_neighbor(&first, 2), None);

        // Stale crate, playlist and track ids all resolve to None.
        assert_eq!(
            list.virtual_neighbor(&virtual_track_id("missing:crate", &[0], 0), 1),
            None
        );
        assert_eq!(
            list.virtual_neighbor(&virtual_track_id(&crate_id, &[9], 0), 1),
            None
        );
        assert_eq!(
            list.virtual_neighbor(&virtual_track_id(&crate_id, &[0], 9), 1),
            None
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn virtual_neighbor_does_not_cross_into_a_second_playlist() {
        let dir = temp_dir("virtual-neighbor-playlists");
        let (list, crate_id) = neighbor_crate(
            &dir,
            "Two Playlist Set",
            vec![
                ("First", vec![("a.wav", false), ("b.wav", false)]),
                ("Second", vec![("x.wav", false), ("y.wav", false)]),
            ],
        );
        let a = virtual_track_id(&crate_id, &[0], 0);
        let b = virtual_track_id(&crate_id, &[0], 1);
        let x = virtual_track_id(&crate_id, &[1], 0);
        let y = virtual_track_id(&crate_id, &[1], 1);

        assert_eq!(list.virtual_neighbor(&b, 1), Some(a.clone()));
        assert_eq!(list.virtual_neighbor(&a, -1), Some(b.clone()));
        assert_eq!(list.virtual_neighbor(&x, 1), Some(y.clone()));
        assert_eq!(list.virtual_neighbor(&x, -1), Some(y.clone()));
        assert_ne!(list.virtual_neighbor(&b, 1), Some(x));
        assert_ne!(list.virtual_neighbor(&a, -1), Some(y));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn active_virtual_neighbor_prefers_loaded_then_selected() {
        let dir = temp_dir("virtual-neighbor-active");
        let (mut list, crate_id) = neighbor_crate(
            &dir,
            "Active Set",
            vec![(
                "Set",
                vec![("a.wav", false), ("b.wav", false), ("c.wav", false)],
            )],
        );
        let a = virtual_track_id(&crate_id, &[0], 0);
        let b = virtual_track_id(&crate_id, &[0], 1);
        let c = virtual_track_id(&crate_id, &[0], 2);

        assert_eq!(list.active_virtual_neighbor(1), None);
        list.selected_virtual = Some(a.clone());
        assert_eq!(list.active_virtual_neighbor(1), Some(b.clone()));
        assert_eq!(list.active_virtual_neighbor(-1), Some(c.clone()));

        // The load marker wins over the cursor.
        list.loaded_virtual = Some(c.clone());
        assert_eq!(list.active_virtual_neighbor(1), Some(a.clone()));
        assert_eq!(list.active_virtual_neighbor(-1), Some(b.clone()));

        // Lookups never mutate the active markers.
        assert_eq!(list.loaded_virtual.as_ref(), Some(&c));
        assert_eq!(list.selected_virtual.as_ref(), Some(&a));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn virtual_neighbor_ids_survive_another_import_and_resort() {
        let dir = temp_dir("virtual-neighbor-stable");
        let (mut list, crate_id) = neighbor_crate(
            &dir,
            "Stable Set",
            vec![("Set", vec![("a.wav", false), ("b.wav", false)])],
        );
        let b = virtual_track_id(&crate_id, &[0], 1);
        let expected = list.virtual_neighbor(&b, 1);
        assert_eq!(expected, Some(virtual_track_id(&crate_id, &[0], 0)));

        // A second import sorts before this crate's root row; the id still resolves.
        let other_file = dir.join("other.wav");
        write_file(&other_file);
        let mut other = ImportedPlaylist::new("Other");
        other.tracks.push(imported_track(other_file, "other"));
        list.add_imported_crate(imported_crate(
            "Aardvark Import",
            ImportSource::Serato,
            None,
            vec![other],
        ));
        list.virtual_crates.reverse();

        let neighbor = list.virtual_neighbor(&b, 1).expect("stable id neighbor");
        assert_eq!(Some(neighbor.clone()), expected);
        assert_eq!(neighbor.crate_id, crate_id);
        assert_eq!(neighbor.playlist, vec![0]);
        assert_eq!(neighbor.track, 0);
        assert_eq!(list.virtual_crate(&crate_id).unwrap().name, "Stable Set");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn clear_removes_virtual_crates_and_runtime_state() {
        let dir = temp_dir("virtual-clear");
        let track = dir.join("track.wav");
        write_file(&track);
        let mut playlist = ImportedPlaylist::new("Set");
        playlist.tracks.push(imported_track(track, "track"));
        let mut list = CrateList::new();
        list.add_imported_crate(imported_crate(
            "Clear Set",
            ImportSource::M3u,
            None,
            vec![playlist],
        ));
        let crate_id = list.virtual_crates[0].id.clone();
        let id = virtual_track_id(&crate_id, &[0], 0);
        list.reveal_virtual_track(&id).unwrap();
        list.mark_loaded_virtual(id);
        assert!(!list.virtual_crates.is_empty());
        assert!(!list.expanded_virtual.is_empty());
        assert!(list.selected_virtual.is_some());
        assert!(list.loaded_virtual.is_some());

        list.clear();
        assert!(list.entries.is_empty());
        assert!(list.folders.is_empty());
        assert!(list.virtual_crates.is_empty());
        assert!(list.expanded_virtual.is_empty());
        assert!(list.selected_virtual.is_none());
        assert!(list.loaded_virtual.is_none());
        assert!(list.expanded.is_empty());
        assert!(list.directories.is_empty());
        assert_eq!(list.selected_row, 0);
        assert!(list.visible_rows().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn schema_v3_single_crate_round_trips_virtual_crates_without_runtime_state() {
        let dir = temp_dir("virtual-single");
        let mut list = CrateList::new();
        list.virtual_crates.push(VirtualCrate {
            id: "m3u:single".to_owned(),
            name: "Single".to_owned(),
            source: ImportSource::M3u,
            origin: None,
            playlists: vec![ImportedPlaylist {
                name: "Set".to_owned(),
                tracks: vec![imported_track(dir.join("one.wav"), "one")],
                children: Vec::new(),
            }],
        });
        list.expanded_virtual
            .insert(("m3u:single".to_owned(), Vec::new()));
        list.selected_virtual = Some(virtual_track_id("m3u:single", &[0], 0));
        list.loaded_virtual = Some(virtual_track_id("m3u:single", &[0], 0));

        let json = list.to_json_pretty().unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["schema_version"].as_u64(), Some(3));
        assert_eq!(value["virtual_crates"].as_array().map(Vec::len), Some(1));
        assert!(value.get("expanded_virtual").is_none());
        assert!(value.get("selected_virtual").is_none());
        assert!(value.get("loaded_virtual").is_none());

        let restored = CrateList::from_json(&json).unwrap();
        assert_eq!(restored.virtual_crates, list.virtual_crates);
        assert!(restored.expanded_virtual.is_empty());
        assert!(restored.selected_virtual.is_none());
        assert!(restored.loaded_virtual.is_none());
        assert_eq!(
            restored
                .visible_rows()
                .iter()
                .map(|row| row.label.as_str())
                .collect::<Vec<_>>(),
            ["Single"],
            "saved imports start collapsed, like the local tree"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn schema_three_dual_files_are_accepted_and_four_is_rejected() {
        let dir = temp_dir("schema-three");
        let file = dir.join("crate.json");
        let value = serde_json::json!({
            "schema_version": 3,
            "decks": {
                "a": {"entries": [], "folders": [], "selected": 0, "auto_next": false},
                "b": {"entries": [], "folders": [], "selected": 0, "auto_next": false}
            }
        });
        std::fs::write(&file, value.to_string()).unwrap();
        let (a, b, cache) = load_crates_with_cache(&file).unwrap().unwrap();
        assert!(a.entries.is_empty());
        assert!(b.entries.is_empty());
        assert!(a.virtual_crates.is_empty());
        assert!(cache.is_empty());

        let mut future = value;
        future["schema_version"] = serde_json::json!(4);
        std::fs::write(&file, future.to_string()).unwrap();
        assert!(load_crates_with_cache(&file).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
