//! Persistent DJ crate: supported-file filtering, folder scanning and crate JSON.

use crate::preset::config_dir;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

pub const CRATE_SCHEMA_VERSION: u32 = 2;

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

/// One row in the expanded crate tree. Folders precede their children; track rows carry the
/// flat `entries` index so loading and the persisted `loaded` marker stay schema-compatible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrateRowKind {
    Folder,
    Track { index: usize },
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
}

impl CrateRow {
    pub fn is_folder(&self) -> bool {
        matches!(self.kind, CrateRowKind::Folder)
    }

    pub fn track_index(&self) -> Option<usize> {
        match self.kind {
            CrateRowKind::Track { index } => Some(index),
            CrateRowKind::Folder => None,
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
}

/// One deck's payload inside the dual-crate file.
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
}

impl DeckCrateFile {
    fn from_list(list: &CrateList) -> Self {
        Self {
            entries: list.entries.clone(),
            folders: list.folders.clone(),
            selected: list.selected,
            loaded: list.loaded,
            auto_next: list.auto_next,
        }
    }

    fn into_list(self) -> CrateList {
        CrateList::from_parts(
            self.entries,
            self.folders,
            self.selected,
            self.loaded,
            self.auto_next,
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

/// Schema v2 file. The legacy v1 fields remain deserializable at the top level so a
/// single-crate `crate.json` still loads and migrates into Deck A.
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
}

#[derive(Clone, Debug)]
pub struct CrateList {
    pub entries: Vec<CrateEntry>,
    pub folders: Vec<PathBuf>,
    pub selected: usize,
    pub loaded: Option<usize>,
    pub auto_next: bool,
    /// Runtime folder expansion state. It is intentionally not serialized, so schema v2
    /// `crate.json` files stay byte-compatible with every earlier build.
    pub expanded: HashSet<PathBuf>,
    /// Nested directories discovered by a scan. Like `expanded`, this is runtime-only; it
    /// lets `visible_rows` know about zero-track artwork folders and prune their rows.
    pub directories: HashSet<PathBuf>,
    /// Index into [`CrateList::visible_rows`]. `selected` remains the persisted entry index.
    pub selected_row: usize,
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
        }
    }

    pub fn from_file(file: CrateFile) -> Result<Self, String> {
        if file.schema_version == 0 || file.schema_version > CRATE_SCHEMA_VERSION {
            return Err(format!(
                "unsupported crate schema version {}",
                file.schema_version
            ));
        }
        Ok(Self::from_parts(
            file.entries,
            file.folders,
            file.selected,
            file.loaded,
            file.auto_next,
        ))
    }

    /// Normalizes, filters and sorts entries, then clamps the selection indices.
    fn from_parts(
        entries: Vec<CrateEntry>,
        folders: Vec<PathBuf>,
        selected: usize,
        loaded: Option<usize>,
        auto_next: bool,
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
    }

    pub fn select(&mut self, index: usize) {
        if index < self.entries.len() {
            self.selected = index;
            self.sync_selection();
        }
    }

    pub fn prev(&mut self) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        self.selected = (self.selected + self.entries.len() - 1) % self.entries.len();
        self.sync_selection();
        Some(self.selected)
    }

    pub fn next(&mut self) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        self.selected = (self.selected + 1) % self.entries.len();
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
        }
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
        rows
    }

    /// Reconciles `selected_row` with the persisted `selected` entry after a tree edit.
    pub fn sync_selection(&mut self) {
        let rows = self.visible_rows();
        if rows.is_empty() {
            self.selected_row = 0;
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
            && let Some(row) = rows
                .iter()
                .rposition(|row| row.is_folder() && entry.path.starts_with(&row.path))
        {
            self.selected_row = row;
            return;
        }
        self.selected_row = self.selected_row.min(rows.len() - 1);
    }

    pub fn selected_visible(&self) -> Option<CrateRow> {
        self.visible_rows().get(self.selected_row).cloned()
    }

    /// Selects a visible row. Track rows also update the persisted entry selection.
    pub fn select_visible(&mut self, row: usize) -> Option<usize> {
        let kind = self.visible_rows().get(row)?.kind.clone();
        self.selected_row = row;
        if let CrateRowKind::Track { index } = kind {
            self.selected = index;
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
                Some(CrateActivation::Track { index, path, title })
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

/// Saves both deck crates to one JSON file.
pub fn save_crates_to_path(a: &CrateList, b: &CrateList, path: &Path) -> Result<(), String> {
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
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(&file).map_err(|error| format!("{error}"))?;
    atomic_write_string(path, &json)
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

/// Loads both deck crates. Legacy v1 single-crate files migrate into Deck A and Deck B
/// starts empty.
pub fn load_crates_from_path(path: &Path) -> Result<Option<(CrateList, CrateList)>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let json = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    parse_crates_json(&json).map(Some)
}

pub fn save_default_crates(a: &CrateList, b: &CrateList) -> Result<(), String> {
    save_crates_to_path(a, b, &crate_path())
}

pub fn load_default_crates() -> Result<Option<(CrateList, CrateList)>, String> {
    load_crates_from_path(&crate_path())
}

fn parse_crates_json(json: &str) -> Result<(CrateList, CrateList), String> {
    let file: CratesFile =
        serde_json::from_str(json).map_err(|error| format!("invalid crate JSON: {error}"))?;
    if file.schema_version == 0 || file.schema_version > CRATE_SCHEMA_VERSION {
        return Err(format!(
            "unsupported crate schema version {}",
            file.schema_version
        ));
    }
    if let Some(decks) = file.decks {
        return Ok((decks.a.into_list(), decks.b.into_list()));
    }
    // Legacy v1 files keep the crate fields at the top level. A v2 single-crate file
    // (as written by `CrateList::to_json_pretty`) migrates the same way.
    let a = CrateList::from_parts(
        file.entries,
        file.folders,
        file.selected,
        file.loaded,
        file.auto_next,
    );
    Ok((a, CrateList::new()))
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

        value["schema_version"] = serde_json::json!(3);
        assert!(CrateList::from_json(&value.to_string()).is_err());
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

        let json = std::fs::read_to_string(&file).unwrap();
        assert!(json.contains("\"schema_version\": 2"));
        assert!(json.contains("\"decks\""));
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
        for version in [0_u32, 3] {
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
    fn schema_v2_round_trip_keeps_tree_state_runtime_only() {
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
        assert_eq!(value["schema_version"].as_u64(), Some(2));
        assert!(value.get("expanded").is_none());
        assert!(value.get("directories").is_none());
        assert!(value.get("selected_row").is_none());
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

        let file = dir.join("crates.json");
        save_crates_to_path(&list, &CrateList::new(), &file).unwrap();
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(!raw.contains("\"expanded\""));
        assert!(!raw.contains("\"directories\""));
        assert!(!raw.contains("\"selected_row\""));
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let decks = value["decks"].as_object().unwrap();
        for deck in ["a", "b"] {
            let deck = decks.get(deck).unwrap().as_object().unwrap();
            assert!(deck.get("expanded").is_none());
            assert!(deck.get("directories").is_none());
            assert!(deck.get("selected_row").is_none());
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
        assert!(restored_b.entries.is_empty());
        assert!(restored_b.expanded.is_empty());
        assert!(restored_b.directories.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
