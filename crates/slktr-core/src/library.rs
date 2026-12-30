//! Unified Library engine: merged local collection, prepare list, user custom crates,
//! imported crate trees and scanned folders.
//!
//! All query paths here are pure in-memory operations against the shared
//! [`TrackAnalysisCache`]. Runtime-only UI state (selection, sort, search, expansion and the
//! played set) is skipped by serde and is never persisted to `library.db`.

use crate::crate_list::{CrateEntry, CrateReference, MediaKind, VirtualCrate, duration_changed};
use crate::importers::{MovePlan, TrackMove};
use crate::smart_crate::{SmartCrate, SmartCrateRule, evaluate_smart_crate, make_smart_crate_id};
use crate::track_meta::{
    AnalysisSource, BeatGrid, HarmonicMatch, ImportedPlaylist, KeyNotation, LibraryRowId,
    LibraryRowView, LibrarySidebarItem, LibrarySidebarSelection, LibrarySortColumn,
    LibraryTrackStatus, LibraryViewCache, MusicalKey, SortDirection, TrackAnalysis,
    TrackAnalysisCache, bpm_matches_window, path_cache_key,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A user-created crate persisted with the Unified Library.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomCrate {
    pub name: String,
    #[serde(default)]
    pub tracks: Vec<PathBuf>,
}

/// Outcome of applying duration changes to the cached view without a full rebuild.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DurationViewUpdate {
    /// The cached rows were updated in place and are current.
    Updated,
    /// The cached view could not be updated in place; the caller must rebuild it.
    NeedsRebuild,
}

/// Complete Unified Library state. Persisted fields are stored in `library.db`; runtime-only
/// fields always start fresh after a load.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct LibraryState {
    /// Unified, deduplicated local tracks across every folder and imported crate.
    #[serde(default)]
    pub entries: Vec<CrateEntry>,
    /// Scanned local root folders.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    /// Subtrees removed under retained roots. Tracks stay in All Tracks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) excluded_folders: Vec<PathBuf>,
    /// Imported Rekordbox/Serato/M3U trees.
    #[serde(default)]
    pub virtual_crates: Vec<VirtualCrate>,
    /// Persisted prepare list.
    #[serde(default)]
    pub prepare: Vec<PathBuf>,
    /// User-created crates, persisted in creation order.
    #[serde(default)]
    pub custom_crates: Vec<CustomCrate>,
    /// User-created rule-based Smart Crates, persisted in creation order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub smart_crates: Vec<SmartCrate>,
    /// Runtime-only normalized `path_cache_key` set of tracks played this session.
    #[serde(skip)]
    pub played_tracks: HashSet<String>,
    /// Runtime-only normalized `path_cache_key` set of local tracks whose file is missing.
    #[serde(skip)]
    pub missing_files: HashSet<String>,
    /// Runtime-only sidebar expansion state for imported trees and folder nodes.
    #[serde(skip)]
    pub expanded_nodes: HashSet<LibrarySidebarSelection>,
    /// Runtime-only active sidebar selection.
    #[serde(skip)]
    pub selection: LibrarySidebarSelection,
    /// Runtime-only active sort column.
    #[serde(skip)]
    pub sort_column: LibrarySortColumn,
    /// Runtime-only active sort direction.
    #[serde(skip)]
    pub sort_direction: SortDirection,
    /// Runtime-only search text.
    #[serde(skip)]
    pub search_text: String,
    /// Runtime-only harmonic match filter enabled state.
    #[serde(skip)]
    pub key_match_only: bool,
    /// Runtime-only BPM window tolerance percentage when active.
    #[serde(skip)]
    pub bpm_window_pct: Option<f64>,
    /// Runtime-only normalized search/sidebar/folder index data.
    #[serde(skip)]
    indexes: RefCell<LibraryIndexes>,
    /// Runtime-only memoized filtered/sorted view rows.
    #[serde(skip)]
    view_memo: RefCell<Option<ViewMemo>>,
    /// Runtime-only rows whose duration changed since the view was last updated.
    #[serde(skip)]
    duration_rows: RefCell<Vec<RowRef>>,
    /// Runtime-only data revision bumped whenever cached derived data is invalidated.
    #[serde(skip)]
    data_revision: u64,
}

impl Clone for LibraryState {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            folders: self.folders.clone(),
            excluded_folders: self.excluded_folders.clone(),
            virtual_crates: self.virtual_crates.clone(),
            prepare: self.prepare.clone(),
            custom_crates: self.custom_crates.clone(),
            smart_crates: self.smart_crates.clone(),
            played_tracks: self.played_tracks.clone(),
            missing_files: self.missing_files.clone(),
            expanded_nodes: self.expanded_nodes.clone(),
            selection: self.selection.clone(),
            sort_column: self.sort_column,
            sort_direction: self.sort_direction,
            search_text: self.search_text.clone(),
            key_match_only: self.key_match_only,
            bpm_window_pct: self.bpm_window_pct,
            indexes: RefCell::new(LibraryIndexes::default()),
            view_memo: RefCell::new(None),
            duration_rows: RefCell::new(Vec::new()),
            data_revision: self.data_revision,
        }
    }
}

impl LibraryState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops all derived search, sidebar, folder and path caches. Call this after mutating the
    /// public persisted/runtime fields directly; LibraryState's own mutating methods invalidate
    /// automatically. When only analysis values changed, prefer [`Self::invalidate_analysis`].
    pub fn invalidate_indexes(&mut self) {
        self.data_revision = self.data_revision.wrapping_add(1);
        *self.indexes.get_mut() = LibraryIndexes::default();
        *self.view_memo.get_mut() = None;
        self.duration_rows.get_mut().clear();
    }

    /// Drops only the cached analysis snapshot while keeping the search, sidebar, folder, path
    /// and prepare indexes intact. Call this after BPM, key or fallback artist values change in
    /// the shared [`TrackAnalysisCache`].
    pub fn invalidate_analysis(&mut self) {
        self.indexes.get_mut().analysis = None;
        self.bump_revision(|view| {
            matches!(
                view.sort_column,
                LibrarySortColumn::Artist | LibrarySortColumn::Bpm | LibrarySortColumn::Key
            ) || view.key_match_only
                || view.bpm_window_pct.is_some()
                || !view.needle.is_empty()
                || matches!(view.selection, LibrarySidebarSelection::SmartCrate(_))
        });
    }

    /// Marks derived data as changed. The memoized rows are dropped only when `affects` says that
    /// the change can add, remove or reorder them, so loading a track keeps a view sorted by TIME.
    fn bump_revision(&mut self, affects: impl Fn(&ViewMemoKey) -> bool) {
        let previous = self.data_revision;
        self.data_revision = previous.wrapping_add(1);
        let memo = self.view_memo.get_mut();
        if memo.as_ref().is_none_or(|memo| affects(&memo.key)) {
            *memo = None;
            self.duration_rows.get_mut().clear();
        } else if let Some(memo) = memo
            && memo.key.revision == previous
        {
            memo.key.revision = self.data_revision;
        }
    }

    pub fn create_custom_crate(&mut self, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty()
            || self
                .custom_crates
                .iter()
                .any(|custom| custom.name.to_lowercase() == trimmed.to_lowercase())
        {
            return false;
        }
        self.custom_crates.push(CustomCrate {
            name: trimmed.to_owned(),
            tracks: Vec::new(),
        });
        self.invalidate_indexes();
        true
    }

    pub fn add_to_custom_crate(&mut self, crate_name: &str, path: PathBuf) -> bool {
        if path.as_os_str().is_empty() {
            return false;
        }
        let Some(index) = self.custom_crate_index(crate_name) else {
            return false;
        };
        let key = path_cache_key(&path);
        {
            let custom = &mut self.custom_crates[index];
            if custom
                .tracks
                .iter()
                .any(|track| path_cache_key(track) == key)
            {
                return false;
            }
            custom.tracks.push(path);
        }
        self.invalidate_indexes();
        true
    }

    /// Renames a user custom crate in place, keeping its tracks and order. Returns false when the
    /// source crate is missing, the trimmed name is empty or unchanged, or another crate already
    /// uses it (case-insensitive). Shared local and imported tracks are never touched.
    pub fn rename_custom_crate(&mut self, old_name: &str, new_name: &str) -> bool {
        let Some(index) = self.custom_crate_index(old_name) else {
            return false;
        };
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let current = self.custom_crates[index].name.clone();
        if current == trimmed {
            return false;
        }
        let needle = trimmed.to_lowercase();
        if self
            .custom_crates
            .iter()
            .enumerate()
            .any(|(other, custom)| other != index && custom.name.to_lowercase() == needle)
        {
            return false;
        }
        self.custom_crates[index].name = trimmed.to_owned();
        let previous_key = current.trim().to_lowercase();
        if let LibrarySidebarSelection::CustomCrate(selected) = &self.selection
            && selected.trim().to_lowercase() == previous_key
        {
            self.selection = LibrarySidebarSelection::CustomCrate(trimmed.to_owned());
        }
        self.invalidate_indexes();
        true
    }

    /// Deletes one user custom crate. Returns false when no such crate exists. The shared tracks
    /// (`entries`, imported `virtual_crates`, `prepare` and other crates) stay untouched.
    pub fn delete_custom_crate(&mut self, name: &str) -> bool {
        let Some(index) = self.custom_crate_index(name) else {
            return false;
        };
        let removed_key = self.custom_crates.remove(index).name.trim().to_lowercase();
        if let LibrarySidebarSelection::CustomCrate(selected) = &self.selection
            && selected.trim().to_lowercase() == removed_key
        {
            self.selection = LibrarySidebarSelection::AllTracks;
        }
        self.expanded_nodes.retain(|selection| {
            !matches!(
                selection,
                LibrarySidebarSelection::CustomCrate(selected)
                    if selected.trim().to_lowercase() == removed_key
            )
        });
        self.invalidate_indexes();
        true
    }

    /// Adds a rule-based Smart Crate and returns its stable ID. Blank IDs are generated from
    /// the name; duplicate case-insensitive names and duplicate explicit IDs are rejected.
    pub fn add_smart_crate(&mut self, mut smart_crate: SmartCrate) -> Result<String, String> {
        let name = smart_crate.name.trim().to_owned();
        if name.is_empty() {
            return Err("smart crate name cannot be empty".to_owned());
        }
        let name_lower = name.to_lowercase();
        if self
            .smart_crates
            .iter()
            .any(|existing| existing.name.trim().to_lowercase() == name_lower)
        {
            return Err(format!("a smart crate named \"{name}\" already exists"));
        }
        let provided_id = smart_crate.id.trim().to_owned();
        let id = if provided_id.is_empty() {
            let existing_ids = self
                .smart_crates
                .iter()
                .map(|existing| existing.id.as_str())
                .collect::<Vec<_>>();
            make_smart_crate_id(&name, &existing_ids)
        } else {
            if self
                .smart_crates
                .iter()
                .any(|existing| existing.id == provided_id)
            {
                return Err(format!("smart crate id \"{provided_id}\" already exists"));
            }
            provided_id
        };
        smart_crate.id = id.clone();
        smart_crate.name = name;
        self.smart_crates.push(smart_crate);
        self.invalidate_indexes();
        Ok(id)
    }

    /// Replaces the Smart Crate with the same ID, validating the trimmed name and rejecting
    /// case-insensitive name collisions with other Smart Crates.
    pub fn update_smart_crate(&mut self, mut smart_crate: SmartCrate) -> Result<(), String> {
        let id = smart_crate.id.trim().to_owned();
        let name = smart_crate.name.trim().to_owned();
        if name.is_empty() {
            return Err("smart crate name cannot be empty".to_owned());
        }
        let Some(index) = self
            .smart_crates
            .iter()
            .position(|existing| existing.id == id)
        else {
            return Err(format!("smart crate \"{id}\" not found"));
        };
        let name_lower = name.to_lowercase();
        if self
            .smart_crates
            .iter()
            .enumerate()
            .any(|(other, existing)| {
                other != index && existing.name.trim().to_lowercase() == name_lower
            })
        {
            return Err(format!("a smart crate named \"{name}\" already exists"));
        }
        smart_crate.id = id;
        smart_crate.name = name;
        self.smart_crates[index] = smart_crate;
        self.invalidate_indexes();
        Ok(())
    }

    /// Removes the Smart Crate with `id`. Selecting it resets the sidebar selection to All Tracks.
    pub fn remove_smart_crate(&mut self, id: &str) -> bool {
        let id = id.trim();
        let Some(index) = self
            .smart_crates
            .iter()
            .position(|existing| existing.id == id)
        else {
            return false;
        };
        self.smart_crates.remove(index);
        if matches!(&self.selection, LibrarySidebarSelection::SmartCrate(selected) if selected == id)
        {
            self.selection = LibrarySidebarSelection::AllTracks;
        }
        self.expanded_nodes.retain(|selection| {
            !matches!(
                selection,
                LibrarySidebarSelection::SmartCrate(selected) if selected == id
            )
        });
        self.invalidate_indexes();
        true
    }

    pub fn smart_crate(&self, id: &str) -> Option<&SmartCrate> {
        self.smart_crates
            .iter()
            .find(|smart_crate| smart_crate.id == id)
    }

    /// Appends tracks to a user custom crate, skipping empty paths and duplicates already in the
    /// crate. Returns true when at least one track was added.
    pub fn add_tracks_to_crate(&mut self, crate_name: &str, paths: Vec<PathBuf>) -> bool {
        let Some(index) = self.custom_crate_index(crate_name) else {
            return false;
        };
        let mut seen: HashSet<String> = self.custom_crates[index]
            .tracks
            .iter()
            .map(|track| path_cache_key(track))
            .collect();
        let mut added = false;
        for path in paths {
            if path.as_os_str().is_empty() {
                continue;
            }
            if seen.insert(path_cache_key(&path)) {
                self.custom_crates[index].tracks.push(path);
                added = true;
            }
        }
        if added {
            self.invalidate_indexes();
        }
        added
    }

    /// Removes the listed tracks from a user custom crate without deleting them from the shared
    /// library or any other crate. Returns true when at least one membership was removed.
    pub fn remove_tracks_from_crate(&mut self, crate_name: &str, paths: Vec<PathBuf>) -> bool {
        let Some(index) = self.custom_crate_index(crate_name) else {
            return false;
        };
        let keys: HashSet<String> = paths
            .iter()
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| path_cache_key(path))
            .collect();
        if keys.is_empty() {
            return false;
        }
        let custom = &mut self.custom_crates[index];
        let before = custom.tracks.len();
        custom
            .tracks
            .retain(|track| !keys.contains(&path_cache_key(track)));
        if custom.tracks.len() == before {
            return false;
        }
        self.invalidate_indexes();
        true
    }

    pub fn folder_includes(&self, root: &Path, path: &Path) -> bool {
        path.starts_with(root) && !self.excluded_folders.iter().any(|p| path.starts_with(p))
    }

    pub fn restore_folder(&mut self, folder: &Path) {
        let before = self.excluded_folders.len();
        self.excluded_folders.retain(|p| !folder.starts_with(p));
        if before != self.excluded_folders.len() {
            self.invalidate_indexes();
        }
    }

    /// Removes `folder` from `folders` (or excludes it when nested under a remaining root) and
    /// prunes catalog tracks rooted under `folder` from `entries`, custom crates, and `prepare`
    /// unless still covered by another remaining root folder. Never deletes source files on disk.
    pub fn remove_folder(&mut self, folder: &Path) -> bool {
        if folder.as_os_str().is_empty()
            || !self
                .folders
                .iter()
                .any(|root| self.folder_includes(root, folder))
        {
            return false;
        }
        self.folders.retain(|root| !root.starts_with(folder));
        self.excluded_folders.retain(|p| !p.starts_with(folder));
        if self.folders.iter().any(|root| folder.starts_with(root)) {
            self.excluded_folders.push(folder.to_owned());
        }
        let remaining_folders = self.folders.clone();
        let excluded_folders = self.excluded_folders.clone();
        let should_prune = |path: &Path| {
            path.starts_with(folder)
                && !remaining_folders.iter().any(|root| {
                    path.starts_with(root)
                        && !excluded_folders.iter().any(|ex| path.starts_with(ex))
                })
        };
        self.entries.retain(|entry| !should_prune(&entry.path));
        for custom in &mut self.custom_crates {
            custom.tracks.retain(|track| !should_prune(track));
        }
        self.prepare.retain(|path| !should_prune(path));
        if matches!(&self.selection, LibrarySidebarSelection::Folder(p) if p.starts_with(folder)) {
            self.selection = LibrarySidebarSelection::AllTracks;
        }
        self.expanded_nodes.retain(
            |selection| !matches!(selection, LibrarySidebarSelection::Folder(p) if p.starts_with(folder)),
        );
        self.invalidate_indexes();
        true
    }

    /// Resets the catalog to a clean empty state without touching source files on disk.
    pub fn reset(&mut self) {
        self.entries.clear();
        self.folders.clear();
        self.excluded_folders.clear();
        self.custom_crates.clear();
        self.smart_crates.clear();
        self.virtual_crates.clear();
        self.prepare.clear();
        self.played_tracks.clear();
        self.missing_files.clear();
        self.expanded_nodes.clear();
        self.selection = LibrarySidebarSelection::AllTracks;
        self.search_text.clear();
        self.key_match_only = false;
        self.bpm_window_pct = None;
        self.invalidate_indexes();
    }

    /// Fast O(1) title lookup for a path via `LibraryIndexes`, falling back to file stem.
    pub fn title_for_path(&self, path: &Path) -> String {
        let key = path_cache_key(path);
        self.ensure_indexes();
        let indexes = self.indexes.borrow();
        if let Some(slots) = indexes.local_by_key.get(&key)
            && let Some(entry) = self.entries.get(slots.first)
            && !entry.title.trim().is_empty()
        {
            return entry.title.clone();
        }
        if let Some(&idx) = indexes.virtual_by_key.get(&key)
            && let Some(entry) = indexes.virtual_entries.get(idx)
            && let Some(virtual_crate) = self.virtual_crates.get(entry.crate_idx)
            && let Some(playlist) = virtual_playlist_ref(virtual_crate, &entry.playlist)
            && let Some(track) = playlist.tracks.get(entry.track)
            && !track.title.trim().is_empty()
        {
            return track.title.clone();
        }
        path.file_stem().map_or_else(
            || path.to_string_lossy().into_owned(),
            |stem| stem.to_string_lossy().into_owned(),
        )
    }

    /// Resolves a normalized `path_cache_key` to its stored path and display title using the
    /// cached indexes, preferring a local entry over an imported track. Returns `None` when the
    /// key is unknown.
    pub fn entry_meta_by_key(&self, key: &str) -> Option<(PathBuf, String)> {
        self.ensure_indexes();
        let indexes = self.indexes.borrow();
        if let Some(slots) = indexes.local_by_key.get(key)
            && let Some(entry) = self.entries.get(slots.first)
        {
            return Some((entry.path.clone(), display_title(&entry.title, &entry.path)));
        }
        if let Some(&idx) = indexes.virtual_by_key.get(key)
            && let Some(entry) = indexes.virtual_entries.get(idx)
            && let Some(virtual_crate) = self.virtual_crates.get(entry.crate_idx)
            && let Some(playlist) = virtual_playlist_ref(virtual_crate, &entry.playlist)
            && let Some(track) = playlist.tracks.get(entry.track)
        {
            return Some((track.path.clone(), display_title(&track.title, &track.path)));
        }
        None
    }

    /// Toggles `path` in the prepare list and returns whether it is now prepared.
    pub fn toggle_prepare(&mut self, path: &Path) -> bool {
        if path.as_os_str().is_empty() {
            return false;
        }
        let key = path_cache_key(path);
        let existing = self.prepare_position_for_key(&key);
        let added = if let Some(position) = existing {
            self.prepare.remove(position);
            false
        } else {
            self.prepare.push(path.to_path_buf());
            true
        };
        self.prepare_changed();
        added
    }

    /// Appends paths to the PREPARE FIFO queue, skipping empty paths and duplicates already in
    /// the queue or earlier in `paths`. Returns true when at least one path was added.
    pub fn add_to_prepare(&mut self, paths: Vec<PathBuf>) -> bool {
        let mut seen: HashSet<String> = self
            .prepare
            .iter()
            .map(|path| path_cache_key(path))
            .collect();
        let before = self.prepare.len();
        for path in paths {
            if path.as_os_str().is_empty() {
                continue;
            }
            if seen.insert(path_cache_key(&path)) {
                self.prepare.push(path);
            }
        }
        if self.prepare.len() == before {
            return false;
        }
        self.prepare_changed();
        true
    }

    /// Removes every path matching `paths` from the PREPARE FIFO queue. Returns true when at
    /// least one entry was removed.
    pub fn remove_from_prepare(&mut self, paths: Vec<PathBuf>) -> bool {
        let keys: HashSet<String> = paths
            .iter()
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| path_cache_key(path))
            .collect();
        if keys.is_empty() || self.prepare.is_empty() {
            return false;
        }
        let before = self.prepare.len();
        self.prepare
            .retain(|path| !keys.contains(&path_cache_key(path)));
        if self.prepare.len() == before {
            return false;
        }
        self.prepare_changed();
        true
    }

    pub fn is_in_prepare(&self, path: &Path) -> bool {
        if path.as_os_str().is_empty() {
            return false;
        }
        self.is_in_prepare_key(&path_cache_key(path))
    }

    /// Reorders one track in the PREPARE FIFO queue by `delta` (-1 up, +1 down).
    pub fn move_prepare(&mut self, index: usize, delta: isize) -> bool {
        if index >= self.prepare.len() || delta == 0 {
            return false;
        }
        let target = index.saturating_add_signed(delta);
        if target >= self.prepare.len() || target == index {
            return false;
        }
        self.prepare.swap(index, target);
        self.prepare_changed();
        true
    }

    /// Moves the entry at `from` to `insert_index` (slot index before removal, in `0..=len`).
    pub fn reorder_prepare(&mut self, from: usize, insert_index: usize) -> bool {
        if from >= self.prepare.len() {
            return false;
        }
        let clamped = insert_index.min(self.prepare.len());
        if clamped == from || clamped == from + 1 {
            return false;
        }
        let item = self.prepare.remove(from);
        let dest = if clamped > from { clamped - 1 } else { clamped };
        self.prepare.insert(dest, item);
        self.prepare_changed();
        true
    }

    /// Inserts `path` into the PREPARE FIFO queue at `insert_index` (moving it if already present).
    pub fn insert_prepare_at(&mut self, path: &Path, insert_index: usize) -> bool {
        if path.as_os_str().is_empty() {
            return false;
        }
        let key = path_cache_key(path);
        let existing = self.prepare_position_for_key(&key);
        if let Some(from) = existing {
            return self.reorder_prepare(from, insert_index);
        }
        let dest = insert_index.min(self.prepare.len());
        self.prepare.insert(dest, path.to_path_buf());
        self.prepare_changed();
        true
    }

    /// Removes the entry at `index` from the PREPARE FIFO queue.
    pub fn remove_prepare_at(&mut self, index: usize) -> bool {
        if index >= self.prepare.len() {
            return false;
        }
        self.prepare.remove(index);
        self.prepare_changed();
        true
    }

    /// Clears all entries from the PREPARE FIFO queue.
    pub fn clear_prepare(&mut self) -> bool {
        if self.prepare.is_empty() {
            return false;
        }
        self.prepare.clear();
        self.prepare_changed();
        true
    }

    /// Finds the first prepare position for `key` without forcing a full index build.
    fn prepare_position_for_key(&self, key: &str) -> Option<usize> {
        {
            let indexes = self.indexes.borrow();
            if indexes.built {
                return indexes.prepare_position.get(key).copied();
            }
        }
        self.prepare
            .iter()
            .position(|path| path_cache_key(path) == key)
    }

    /// Refreshes view-dependent state after a prepare mutation. When the full index is already
    /// built, only the prepare fields are rebuilt so local, imported, folder, custom-crate and
    /// analysis caches survive.
    fn prepare_changed(&mut self) {
        self.data_revision = self.data_revision.wrapping_add(1);
        *self.view_memo.get_mut() = None;
        self.duration_rows.get_mut().clear();
        let indexes = self.indexes.get_mut();
        if !indexes.built {
            return;
        }
        indexes.prepare_keys.clear();
        indexes.prepare_position.clear();
        indexes.prepare_rows.clear();
        for (position, path) in self.prepare.iter().enumerate() {
            let key = path_cache_key(path);
            if !indexes.prepare_keys.insert(key.clone()) {
                continue;
            }
            indexes.prepare_position.insert(key.clone(), position);
            if let Some(slots) = indexes.local_by_key.get(&key) {
                indexes.prepare_rows.push(RowRef::Local(slots.last));
            } else if let Some(&virtual_index) = indexes.virtual_by_key.get(&key) {
                indexes.prepare_rows.push(RowRef::Virtual(virtual_index));
            }
        }
    }

    fn is_in_prepare_key(&self, path_key: &str) -> bool {
        {
            let indexes = self.indexes.borrow();
            if indexes.built {
                return indexes.prepare_keys.contains(path_key);
            }
        }
        self.prepare
            .iter()
            .any(|path| path_cache_key(path) == path_key)
    }

    /// Replaces the missing file set. Returns whether it changed and refreshes a STATUS sort.
    pub fn set_missing_files(&mut self, paths: &[PathBuf]) -> bool {
        let next: HashSet<String> = paths
            .iter()
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| path_cache_key(path))
            .collect();
        if next == self.missing_files {
            return false;
        }
        self.missing_files = next;
        self.bump_revision(|view| view.sort_column == LibrarySortColumn::Status);
        true
    }

    pub fn is_file_missing(&self, path: &Path) -> bool {
        !path.as_os_str().is_empty() && self.missing_files.contains(&path_cache_key(path))
    }

    pub fn mark_played(&mut self, path: &Path) {
        if !path.as_os_str().is_empty() && self.played_tracks.insert(path_cache_key(path)) {
            self.bump_revision(|view| view.sort_column == LibrarySortColumn::Status);
        }
    }

    pub fn clear_played(&mut self) {
        if !self.played_tracks.is_empty() {
            self.played_tracks.clear();
            self.bump_revision(|view| view.sort_column == LibrarySortColumn::Status);
        }
    }

    /// The analysis an imported crate brought along for `path`.
    pub fn imported_analysis(&self, path: &Path) -> Option<&TrackAnalysis> {
        let key = path_cache_key(path);
        self.ensure_indexes();
        let (crate_idx, playlist, track) = {
            let indexes = self.indexes.borrow();
            let entry = indexes
                .virtual_entries
                .get(*indexes.virtual_by_key.get(&key)?)?;
            (entry.crate_idx, entry.playlist.clone(), entry.track)
        };
        let virtual_crate = self.virtual_crates.get(crate_idx)?;
        let playlist = virtual_playlist_ref(virtual_crate, &playlist)?;
        playlist.tracks.get(track).map(|track| &track.analysis)
    }

    /// Moves local entries, crate and queue references, played markers and missing flags to
    /// their new paths. Applying the same moves again changes nothing.
    pub fn move_tracks(&mut self, moves: &[TrackMove]) {
        let plan = MovePlan::new(moves);
        let mut paths = plan
            .apply(self.entries.iter().map(|entry| &entry.path))
            .into_iter();
        self.entries
            .retain_mut(|entry| match paths.next().flatten() {
                Some(path) => {
                    entry.path = path;
                    true
                }
                None => false,
            });
        let lists = self
            .custom_crates
            .iter_mut()
            .map(|custom| &mut custom.tracks);
        for list in lists.chain([&mut self.prepare]) {
            *list = plan.apply(list.iter()).into_iter().flatten().collect();
        }
        for (step, old_key) in moves.iter().map(|step| (step, path_cache_key(&step.old))) {
            let new_key = path_cache_key(&step.new);
            self.missing_files.remove(&old_key);
            self.missing_files.remove(&new_key);
            if self.played_tracks.remove(&old_key) {
                self.played_tracks.insert(new_key);
            }
        }
        self.invalidate_indexes();
    }

    pub fn is_played(&self, path: &Path) -> bool {
        !path.as_os_str().is_empty() && self.played_tracks.contains(&path_cache_key(path))
    }

    /// Sets the cached thumbnail hash for the local entry matching `path` (normalized with
    /// `path_cache_key`). Returns true only when an entry matched and its hash changed.
    /// Pure in-memory: no filesystem access.
    pub fn set_thumb_hash(&mut self, path: &Path, thumb_hash: Option<String>) -> bool {
        let key = path_cache_key(path);
        self.ensure_indexes();
        let entry_index = {
            self.indexes
                .borrow()
                .local_by_key
                .get(&key)
                .map(|slots| slots.first)
        };
        let Some(entry) = entry_index.and_then(|index| self.entries.get_mut(index)) else {
            return false;
        };
        if entry.thumb_hash == thumb_hash {
            return false;
        }
        entry.thumb_hash = thumb_hash;
        true
    }

    /// Stores a track's length. A collection entry takes any real change; an imported track only
    /// has a missing length filled in, so what the DJ software exported stays. Returns true when
    /// something changed.
    pub fn set_duration(&mut self, path: &Path, seconds: f64) -> bool {
        let key = path_cache_key(path);
        self.ensure_indexes();
        let local = {
            let indexes = self.indexes.borrow();
            indexes.local_by_key.get(&key).map(|slots| slots.first)
        };
        if let Some(index) = local {
            let Some(entry) = self.entries.get_mut(index) else {
                return false;
            };
            if !duration_changed(entry.duration, seconds) {
                return false;
            }
            entry.duration = Some(seconds);
            self.duration_rows.get_mut().push(RowRef::Local(index));
        } else {
            let (imported, virtual_indices) = {
                let indexes = self.indexes.borrow();
                (
                    indexes
                        .virtual_by_key
                        .get(&key)
                        .is_some_and(|&index| indexes.virtual_entries[index].duration.is_none()),
                    indexes
                        .virtual_indices_by_key
                        .get(&key)
                        .cloned()
                        .unwrap_or_default(),
                )
            };
            if !imported || !duration_changed(None, seconds) {
                return false;
            }
            let changed = {
                let indexes = self.indexes.borrow();
                let mut changed = Vec::new();
                for &virtual_index in &virtual_indices {
                    let entry = &indexes.virtual_entries[virtual_index];
                    if entry.duration.is_none() {
                        changed.push((
                            virtual_index,
                            entry.crate_idx,
                            entry.playlist.clone(),
                            entry.track,
                        ));
                    }
                }
                changed
            };
            for (_, crate_idx, playlist, track) in &changed {
                if let Some(virtual_crate) = self.virtual_crates.get_mut(*crate_idx)
                    && let Some(node) = virtual_playlist_mut(virtual_crate, playlist)
                    && let Some(entry) = node.tracks.get_mut(*track)
                {
                    entry.duration = Some(seconds);
                }
            }
            let indexes = self.indexes.get_mut();
            let duration_rows = self.duration_rows.get_mut();
            for &(virtual_index, ..) in &changed {
                indexes.virtual_entries[virtual_index].duration = Some(seconds);
                duration_rows.push(RowRef::Virtual(virtual_index));
            }
        }
        // Sorting and the TIME column read the entry itself; the memoized view stays as the old
        // snapshot until `apply_duration_changes_to_view_cache` moves the changed rows or a
        // rebuild replaces it. Its key still carries the old revision, so a rebuild cannot reuse it.
        self.data_revision = self.data_revision.wrapping_add(1);
        true
    }

    /// Returns the stored thumbnail hash for the local entry matching `path` (normalized with
    /// `path_cache_key`), or `None` when the entry is missing or has no hash.
    /// Pure in-memory: no filesystem access.
    pub fn thumb_hash_for_path(&self, path: &Path) -> Option<&str> {
        let key = path_cache_key(path);
        self.ensure_indexes();
        let entry_index = {
            self.indexes
                .borrow()
                .local_by_key
                .get(&key)
                .map(|slots| slots.first)
        };
        entry_index.and_then(|index| self.entries[index].thumb_hash.as_deref())
    }

    /// Total local + imported tracks in the library independent of selection and filters.
    pub fn total_track_count(&self) -> usize {
        self.entries.len()
            + self
                .virtual_crates
                .iter()
                .flat_map(|virtual_crate| &virtual_crate.playlists)
                .map(ImportedPlaylist::track_count)
                .sum::<usize>()
    }

    /// Builds the memo key for the current runtime view fields and the supplied reference/decks.
    /// The reference only matters to the key and BPM filters, and the decks to STATUS order.
    fn view_memo_key(
        &self,
        reference: CrateReference,
        deck_keys: [Option<String>; 2],
        needle: String,
    ) -> ViewMemoKey {
        let filtered = self.key_match_only || self.bpm_window_pct.is_some();
        let by_status = self.sort_column == LibrarySortColumn::Status;
        ViewMemoKey {
            revision: self.data_revision,
            selection: self.selection.clone(),
            sort_column: self.sort_column,
            sort_direction: self.sort_direction,
            needle,
            key_match_only: self.key_match_only,
            bpm_window_pct: self.bpm_window_pct,
            reference: if filtered {
                reference
            } else {
                CrateReference::default()
            },
            deck_keys: if by_status { deck_keys } else { [None, None] },
        }
    }

    /// Rebuilds the cached filtered and sorted row list for the active selection and query.
    /// Pure in-memory: only reads the shared analysis cache and bumps `cache.version`.
    pub fn rebuild_view_cache(
        &self,
        analysis_cache: &TrackAnalysisCache,
        reference: CrateReference,
        deck_paths: [&Option<PathBuf>; 2],
        _key_notation: KeyNotation,
        cache: &mut LibraryViewCache,
    ) {
        self.ensure_indexes();
        self.duration_rows.borrow_mut().clear();
        let deck_keys = [
            deck_paths[0].as_ref().map(|path| path_cache_key(path)),
            deck_paths[1].as_ref().map(|path| path_cache_key(path)),
        ];
        let needle = self.search_text.trim().to_lowercase();
        let memo_key = self.view_memo_key(reference, deck_keys.clone(), needle.clone());
        if let Some(memo) = self.view_memo.borrow().as_ref()
            && memo.key == memo_key
        {
            let indexes = self.indexes.borrow();
            cache.rows.clear();
            cache.rows.reserve(memo.rows.len());
            for entry in &memo.rows {
                cache.rows.push(materialize_row(&indexes, self, entry.row));
            }
            cache.total_tracks = memo.total_tracks;
            cache.version = cache.version.wrapping_add(1);
            return;
        }

        let (has_missing_artist, sort_needs_analysis) = {
            let indexes = self.indexes.borrow();
            (
                indexes.has_missing_artist,
                matches!(
                    self.sort_column,
                    LibrarySortColumn::Bpm | LibrarySortColumn::Key
                ),
            )
        };
        let filter_active = self.key_match_only || self.bpm_window_pct.is_some();
        let filter_possible = (!self.key_match_only || reference.key.is_some())
            && (self.bpm_window_pct.is_none() || reference.bpm.is_some());
        let need_snapshot = sort_needs_analysis
            || (filter_active && filter_possible)
            || (has_missing_artist
                && (!needle.is_empty() || self.sort_column == LibrarySortColumn::Artist));
        if need_snapshot {
            self.ensure_analysis_snapshot(analysis_cache);
        }

        let indexes = self.indexes.borrow();
        let snapshot = indexes.analysis.as_ref();
        let mut matching_mask = 0_u64;
        let mut matching_fallback: Option<HashSet<String>> = None;
        if !needle.is_empty() {
            if indexes.custom_crates.len() <= 64 {
                for (index, custom) in indexes.custom_crates.iter().enumerate() {
                    if custom.name_lower.contains(&needle) {
                        matching_mask |= 1_u64 << index;
                    }
                }
            } else {
                let mut keys = HashSet::new();
                for (index, custom) in indexes.custom_crates.iter().enumerate() {
                    if custom.name_lower.contains(&needle) {
                        for path in &self.custom_crates[index].tracks {
                            keys.insert(path_cache_key(path));
                        }
                    }
                }
                matching_fallback = Some(keys);
            }
        }
        let filter = ViewFilter {
            library: self,
            indexes: &indexes,
            snapshot,
            needle: needle.as_str(),
            matching_mask,
            matching_fallback: matching_fallback.as_ref(),
            reference,
            deck_keys: &deck_keys,
            key_match_only: self.key_match_only,
            bpm_window_pct: self.bpm_window_pct,
            sort_column: self.sort_column,
        };

        let mut candidates: Vec<TrackCandidate<'_>> = Vec::new();
        let total_tracks;
        match &self.selection {
            LibrarySidebarSelection::AllTracks => {
                total_tracks = self.entries.len();
                for index in 0..self.entries.len() {
                    if let Some(candidate) = filter.local_candidate(index, index) {
                        candidates.push(candidate);
                    }
                }
            }
            LibrarySidebarSelection::Prepare => {
                total_tracks = indexes.prepare_rows.len();
                for (order, row) in indexes.prepare_rows.iter().enumerate() {
                    if let Some(candidate) = filter.row_candidate(*row, order) {
                        candidates.push(candidate);
                    }
                }
            }
            LibrarySidebarSelection::CustomCrate(name) => {
                let rows = self
                    .custom_crate_index(name)
                    .map(|index| indexes.custom_crates[index].row_refs.as_slice())
                    .unwrap_or(&[]);
                total_tracks = rows.len();
                for (order, &row) in rows.iter().enumerate() {
                    if let Some(candidate) = filter.row_candidate(row, order) {
                        candidates.push(candidate);
                    }
                }
            }
            LibrarySidebarSelection::SmartCrate(id) => {
                let matched_keys = self
                    .smart_crates
                    .iter()
                    .find(|smart_crate| smart_crate.id == *id)
                    .map(|smart_crate| evaluate_smart_crate(self, analysis_cache, smart_crate))
                    .unwrap_or_default();
                total_tracks = matched_keys.len();
                for (order, key) in matched_keys.iter().enumerate() {
                    let row = indexes
                        .local_by_key
                        .get(key)
                        .map(|slots| RowRef::Local(slots.last))
                        .or_else(|| {
                            indexes
                                .virtual_by_key
                                .get(key)
                                .map(|&virtual_index| RowRef::Virtual(virtual_index))
                        });
                    if let Some(row) = row
                        && let Some(candidate) = filter.row_candidate(row, order)
                    {
                        candidates.push(candidate);
                    }
                }
            }
            LibrarySidebarSelection::ImportedCrate { crate_id, playlist } => {
                let range = indexes
                    .virtual_crate_by_id
                    .get(crate_id.as_str())
                    .and_then(|&crate_index| {
                        indexes.virtual_ranges[crate_index].get(playlist.as_slice())
                    })
                    .copied();
                match range {
                    Some((start, end)) => {
                        total_tracks = end - start;
                        for (order, virtual_index) in (start..end).enumerate() {
                            if let Some(candidate) = filter.virtual_candidate(virtual_index, order)
                            {
                                candidates.push(candidate);
                            }
                        }
                    }
                    None => total_tracks = 0,
                }
            }
            LibrarySidebarSelection::Folder(folder) => {
                if let Some(rows) = indexes.folder_entry_rows.get(folder) {
                    total_tracks = rows.len();
                    for (order, &local_index) in rows.iter().enumerate() {
                        if let Some(candidate) = filter.local_candidate(local_index, order) {
                            candidates.push(candidate);
                        }
                    }
                } else {
                    let mut order = 0_usize;
                    for (local_index, entry) in self.entries.iter().enumerate() {
                        if self.folder_includes(folder, &entry.path) {
                            if let Some(candidate) = filter.local_candidate(local_index, order) {
                                candidates.push(candidate);
                            }
                            order += 1;
                        }
                    }
                    total_tracks = order;
                }
            }
        }

        let sort_column = self.sort_column;
        let sort_direction = self.sort_direction;
        if sort_column != LibrarySortColumn::Default {
            candidates.sort_unstable_by(|left, right| {
                compare_candidates(left, right, sort_column, sort_direction)
            });
        }
        let mut ordered_rows = Vec::with_capacity(candidates.len());
        if sort_column == LibrarySortColumn::Default && sort_direction == SortDirection::Desc {
            for candidate in candidates.iter().rev() {
                ordered_rows.push(MemoRow {
                    row: candidate.row,
                    order: candidate.order,
                });
            }
        } else {
            for candidate in &candidates {
                ordered_rows.push(MemoRow {
                    row: candidate.row,
                    order: candidate.order,
                });
            }
        }
        cache.rows.clear();
        cache.rows.reserve(ordered_rows.len());
        for entry in &ordered_rows {
            cache.rows.push(materialize_row(&indexes, self, entry.row));
        }
        *self.view_memo.borrow_mut() = Some(ViewMemo {
            key: memo_key,
            rows: ordered_rows,
            total_tracks,
        });
        cache.total_tracks = total_tracks;
        cache.version = cache.version.wrapping_add(1);
    }

    /// Applies pending duration changes to the memoized view without filtering or sorting the
    /// whole library. Only TIME order can move rows: other sort columns, the search, and the
    /// analysis filters never read durations. Returns [`DurationViewUpdate::NeedsRebuild`] when
    /// the cached view is missing, out of date for another reason, or a duration-based filter
    /// would need a full pass.
    pub fn apply_duration_changes_to_view_cache(
        &self,
        reference: CrateReference,
        deck_paths: [&Option<PathBuf>; 2],
        cache: &mut LibraryViewCache,
    ) -> DurationViewUpdate {
        let pending = std::mem::take(&mut *self.duration_rows.borrow_mut());
        self.ensure_indexes();
        if self.sort_column != LibrarySortColumn::Time || self.duration_membership_changes() {
            return DurationViewUpdate::NeedsRebuild;
        }
        let needle = self.search_text.trim().to_lowercase();
        let deck_keys = [
            deck_paths[0].as_ref().map(|path| path_cache_key(path)),
            deck_paths[1].as_ref().map(|path| path_cache_key(path)),
        ];
        let current_key = self.view_memo_key(reference, deck_keys, needle);
        {
            let memo = self.view_memo.borrow();
            let Some(memo) = memo.as_ref() else {
                return DurationViewUpdate::NeedsRebuild;
            };
            let same_view = ViewMemoKey {
                revision: current_key.revision,
                ..memo.key.clone()
            };
            if same_view != current_key {
                return DurationViewUpdate::NeedsRebuild;
            }
            if memo.rows.len() != cache.rows.len() {
                return DurationViewUpdate::NeedsRebuild;
            }
            if pending.is_empty() && memo.key.revision != self.data_revision {
                return DurationViewUpdate::NeedsRebuild;
            }
            if !pending.is_empty() && memo.key.revision == self.data_revision {
                return DurationViewUpdate::NeedsRebuild;
            }
        }

        let mut pending = pending;
        pending.sort_unstable();
        pending.dedup();
        let mut updates = Vec::new();
        {
            let memo = self.view_memo.borrow();
            let memo = memo.as_ref().expect("checked above");
            let indexes = self.indexes.borrow();
            if pending.len() == 1 {
                let row = pending[0];
                if let Some(pos) = memo.rows.iter().position(|entry| entry.row == row) {
                    if !cache_row_matches(&indexes, &self.virtual_crates, &cache.rows[pos], row) {
                        return DurationViewUpdate::NeedsRebuild;
                    }
                    updates.push((
                        pos,
                        memo.rows[pos],
                        row_duration(&indexes, &self.entries, row),
                    ));
                }
            } else if !pending.is_empty() {
                let pending_set: HashSet<RowRef> = pending.iter().copied().collect();
                for (pos, &entry) in memo.rows.iter().enumerate() {
                    if pending_set.contains(&entry.row) {
                        if !cache_row_matches(
                            &indexes,
                            &self.virtual_crates,
                            &cache.rows[pos],
                            entry.row,
                        ) {
                            return DurationViewUpdate::NeedsRebuild;
                        }
                        updates.push((
                            pos,
                            entry,
                            row_duration(&indexes, &self.entries, entry.row),
                        ));
                    }
                }
            }
        }

        let mut memo = self.view_memo.borrow_mut();
        let memo = memo.as_mut().expect("checked above");
        if updates.is_empty() {
            memo.key = current_key;
            cache.total_tracks = memo.total_tracks;
            cache.version = cache.version.wrapping_add(1);
            return DurationViewUpdate::Updated;
        }
        updates.sort_unstable_by_key(|&(position, ..)| std::cmp::Reverse(position));
        let mut moved = Vec::with_capacity(updates.len());
        for (pos, entry, duration) in updates {
            let removed = memo.rows.remove(pos);
            debug_assert_eq!(removed.row, entry.row);
            let id = cache.rows.remove(pos);
            moved.push((entry, duration, id));
        }
        let direction = self.sort_direction;
        let indexes = self.indexes.borrow();
        for (entry, duration, id) in moved {
            let candidate = time_sort_candidate(entry.order, duration);
            let mut low = 0;
            let mut high = memo.rows.len();
            while low < high {
                let mid = low + (high - low) / 2;
                let middle = memo.rows[mid];
                let middle_duration = row_duration(&indexes, &self.entries, middle.row);
                let middle_candidate = time_sort_candidate(middle.order, middle_duration);
                if compare_candidates(
                    &middle_candidate,
                    &candidate,
                    LibrarySortColumn::Time,
                    direction,
                ) == Ordering::Less
                {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            memo.rows.insert(low, entry);
            cache.rows.insert(low, id);
        }
        memo.key = current_key;
        cache.total_tracks = memo.total_tracks;
        cache.version = cache.version.wrapping_add(1);
        DurationViewUpdate::Updated
    }

    /// True when the active view's membership can depend on a track's duration. Current filters
    /// and Smart Crate rules never read duration; the exhaustive rule match makes a future
    /// duration rule fail to compile until it is handled here.
    fn duration_membership_changes(&self) -> bool {
        let LibrarySidebarSelection::SmartCrate(id) = &self.selection else {
            return false;
        };
        let Some(smart_crate) = self
            .smart_crates
            .iter()
            .find(|smart_crate| smart_crate.id == *id)
        else {
            return false;
        };
        smart_crate.rules.iter().any(|rule| match rule {
            SmartCrateRule::Bpm { .. }
            | SmartCrateRule::Key { .. }
            | SmartCrateRule::Genre { .. }
            | SmartCrateRule::RiddimTag { .. } => false,
        })
    }

    /// Builds the read-only table row view for one cached row id.
    pub fn row_view(
        &self,
        row_id: &LibraryRowId,
        analysis_cache: &TrackAnalysisCache,
        reference: CrateReference,
        deck_paths: [&Option<PathBuf>; 2],
        key_notation: KeyNotation,
    ) -> Option<LibraryRowView> {
        struct RowFacts {
            id: LibraryRowId,
            path: PathBuf,
            title: String,
            artist: String,
            bpm_text: String,
            key_text: String,
            key: Option<MusicalKey>,
            duration: Option<f64>,
            missing: bool,
        }

        let facts = match row_id {
            LibraryRowId::Local(index) => {
                let entry = self.entries.get(*index)?;
                let analysis = analysis_cache.get(&entry.path);
                let (key, bpm_text, key_text) = analysis_texts(analysis, key_notation);
                RowFacts {
                    id: row_id.clone(),
                    path: entry.path.clone(),
                    title: display_title(&entry.title, &entry.path),
                    artist: effective_artist(
                        entry.artist.as_deref(),
                        analysis.and_then(|analysis| analysis.artist.as_deref()),
                    ),
                    bpm_text,
                    key_text,
                    key,
                    duration: entry.duration,
                    missing: self.is_file_missing(&entry.path),
                }
            }
            LibraryRowId::Virtual {
                crate_id,
                playlist,
                track,
            } => {
                let virtual_crate = self
                    .virtual_crates
                    .iter()
                    .find(|virtual_crate| virtual_crate.id == *crate_id)?;
                let playlist = virtual_playlist_ref(virtual_crate, playlist)?;
                let track = playlist.tracks.get(*track)?;
                let analysis = analysis_cache.get(&track.path).or(Some(&track.analysis));
                let (key, bpm_text, key_text) = analysis_texts(analysis, key_notation);
                RowFacts {
                    id: row_id.clone(),
                    path: track.path.clone(),
                    title: display_title(&track.title, &track.path),
                    artist: effective_artist(
                        Some(track.artist.as_str()),
                        analysis.and_then(|analysis| analysis.artist.as_deref()),
                    ),
                    bpm_text,
                    key_text,
                    key,
                    duration: track.duration,
                    missing: track.missing,
                }
            }
        };

        let deck_keys = [
            deck_paths[0].as_ref().map(|path| path_cache_key(path)),
            deck_paths[1].as_ref().map(|path| path_cache_key(path)),
        ];
        let path_key = path_cache_key(&facts.path);
        let status = track_status_for(&deck_keys, &self.played_tracks, &path_key, facts.missing);
        let harmonic = match (facts.key, reference.key) {
            (Some(key), Some(reference_key)) => key.harmonic_match(reference_key),
            _ => HarmonicMatch::None,
        };
        Some(LibraryRowView {
            id: facts.id,
            key: row_key(row_id),
            path: facts.path,
            status,
            title: facts.title,
            artist: facts.artist,
            bpm_text: facts.bpm_text,
            key_text: facts.key_text,
            harmonic,
            time_text: format_duration_text(facts.duration),
            missing: facts.missing,
            in_prepare: self.is_in_prepare_key(&path_key),
        })
    }

    pub fn sidebar_custom_crates(&self) -> Vec<LibrarySidebarItem> {
        self.ensure_indexes();
        self.indexes.borrow().custom_items.clone()
    }

    pub fn sidebar_imported_items(&self) -> Vec<LibrarySidebarItem> {
        self.ensure_indexes();
        let indexes = self.indexes.borrow();
        if indexes.imported_roots.is_empty() {
            return Vec::new();
        }
        let mut items = Vec::new();
        for &root in &indexes.imported_roots {
            push_imported_sidebar_items_from_index(
                &mut items,
                &self.virtual_crates,
                &self.expanded_nodes,
                &indexes,
                root,
                0,
            );
        }
        items
    }

    pub fn sidebar_folder_items(&self) -> Vec<LibrarySidebarItem> {
        self.ensure_indexes();
        let indexes = self.indexes.borrow();
        if indexes.folder_node_roots.is_empty() {
            return Vec::new();
        }
        let mut items = Vec::new();
        for &root in &indexes.folder_node_roots {
            push_folder_sidebar_items_from_index(
                &mut items,
                &self.expanded_nodes,
                &indexes,
                root,
                0,
            );
        }
        items
    }

    /// Generates a deterministic stress fixture of dub/reggae/jungle tracks with realistic
    /// metadata, folders, analyses, custom crates and a few prepared cuts.
    pub fn seed_stress_fixture(&mut self, count: usize, analysis_cache: &mut TrackAnalysisCache) {
        const ARTISTS: &[&str] = &[
            "King Tubby",
            "Augustus Pablo",
            "Lee Scratch Perry",
            "Scientist",
            "Mad Professor",
            "Prince Jammy",
            "Sly & Robbie",
            "Burning Spear",
            "Max Romeo",
            "Junior Murvin",
            "Black Uhuru",
            "Steel Pulse",
            "Gorgon Sound",
            "Channel One",
            "Ras Michael",
            "Yellowman",
            "Eek-A-Mouse",
            "Roni Size",
            "LTJ Bukem",
            "Shy FX",
            "Andy C",
            "Dillinja",
            "Photek",
            "Aphrodite",
            "Calibre",
            "High Contrast",
            "DJ Krust",
            "Source Direct",
            "Remarc",
            "Digital",
        ];
        const DUB_PREFIXES: &[&str] = &[
            "Dub",
            "King",
            "Jah",
            "Roots",
            "Echo",
            "Siren",
            "Rasta",
            "Zion",
            "Militant",
            "Heavy",
            "Steppers",
            "Conqueror",
            "Ruling",
            "Earth",
            "Revelation",
            "Fire",
        ];
        const DUB_WORDS: &[&str] = &[
            "Plate",
            "Chamber",
            "Vibration",
            "Melodica",
            "Organ",
            "Bass",
            "Riddim",
            "Thunder",
            "Storm",
            "Lion",
            "Prophet",
            "Tribulation",
            "Version",
            "Mix",
            "Dub",
            "Sound",
            "System",
            "Echo",
            "Roots",
            "Flame",
        ];
        const REGGAE_PREFIXES: &[&str] = &[
            "Sweet", "True", "One", "Love", "Jah", "Rasta", "Island", "Freedom", "Rebel",
            "Rockers", "Culture", "Soul", "Roots", "Higher", "Trodding", "Babylon",
        ];
        const REGGAE_WORDS: &[&str] = &[
            "Reggae",
            "Rockers",
            "Vibes",
            "Dub",
            "Riddim",
            "Sound",
            "Soul",
            "Feeling",
            "Movement",
            "Mystic",
            "Kings",
            "Children",
            "Revolution",
            "Chant",
            "Rhythm",
            "Blues",
        ];
        const JUNGLE_PREFIXES: &[&str] = &[
            "Dark", "Deep", "Rolling", "Amen", "Rinse", "Junglist", "Ragga", "Dread", "Heavy",
            "Liquid", "Bright", "Raw", "Ruff", "Selector", "Soundboy", "Tribal",
        ];
        const JUNGLE_WORDS: &[&str] = &[
            "Rollers", "Break", "Chop", "Riddim", "Business", "Pressure", "Vibes", "Rinse",
            "Selector", "Dread", "Ragga", "Jungle", "Amen", "Bassline", "Ting", "Massive",
            "Rewind", "Pon", "Time", "Sound",
        ];
        const FOLDERS: [&str; 4] = [
            "SLKTR Stress/Dub",
            "SLKTR Stress/Reggae",
            "SLKTR Stress/Jungle",
            "SLKTR Stress/Dubplates",
        ];
        const CUSTOM_CRATE_NAMES: [&str; 4] = [
            "Dub Weapons",
            "Roots & Reggae",
            "Jungle Rollers",
            "Dubplate Specials",
        ];

        for folder in FOLDERS {
            let folder = PathBuf::from(folder);
            if !self
                .folders
                .iter()
                .any(|existing| path_cache_key(existing) == path_cache_key(&folder))
            {
                self.folders.push(folder);
            }
        }
        for name in CUSTOM_CRATE_NAMES {
            self.create_custom_crate(name);
        }

        let mut used_keys: HashSet<String> = self
            .entries
            .iter()
            .map(|entry| path_cache_key(&entry.path))
            .collect();
        let mut rng = FixtureRng::new(0x9E37_79B9_7F4A_7C15 ^ count as u64);
        let mut custom_buckets: [Vec<PathBuf>; 4] = std::array::from_fn(|_| Vec::new());
        let mut generated_paths = Vec::with_capacity(count);

        for index in 0..count {
            let genre = match rng.pick(100) {
                0..=34 => 0,
                35..=54 => 1,
                55..=84 => 2,
                _ => 3,
            };
            let (prefixes, words) = match genre {
                0 | 3 => (DUB_PREFIXES, DUB_WORDS),
                1 => (REGGAE_PREFIXES, REGGAE_WORDS),
                _ => (JUNGLE_PREFIXES, JUNGLE_WORDS),
            };
            let prefix = prefixes[rng.pick(prefixes.len())];
            let word = words[rng.pick(words.len())];
            let mut title = format!("{prefix} {word}");
            if rng.pick(8) == 0 {
                title.push_str(match genre {
                    0 => " Dub",
                    1 => " Mix",
                    2 => " (VIP)",
                    _ => " Plate",
                });
            }
            let artist = ARTISTS[rng.pick(ARTISTS.len())];
            let format = match rng.pick(10) {
                0..=4 => "FLAC",
                5..=7 => "WAV",
                8 => "MP3",
                _ => "AIFF",
            };
            let extension = format.to_ascii_lowercase();
            let folder = PathBuf::from(FOLDERS[genre]);
            let filename = format!("{artist} - {title}.{extension}");
            let mut path = folder.join(filename);
            if !used_keys.insert(path_cache_key(&path)) {
                path = folder.join(format!("{artist} - {title} ({}).{extension}", index + 1));
                used_keys.insert(path_cache_key(&path));
            }
            let bpm = fixture_bpm(genre, &mut rng);
            let key = if rng.pick(2) == 0 {
                MusicalKey::major(rng.pick(12) as u8)
            } else {
                MusicalKey::minor(rng.pick(12) as u8)
            };
            let duration = match genre {
                0 => 150.0 + rng.pick(260) as f64,
                1 => 140.0 + rng.pick(200) as f64,
                2 => 240.0 + rng.pick(260) as f64,
                _ => 180.0 + rng.pick(240) as f64,
            };

            let mut analysis = TrackAnalysis::default();
            analysis.set_bpm(bpm, 0.92);
            analysis.set_key(key, 0.86);
            analysis.beat_grid = BeatGrid::constant(bpm, 0.05);
            analysis.artist = Some(artist.to_owned());
            analysis.source = AnalysisSource::Tags;
            analysis_cache.insert_analysis(path.clone(), analysis);

            self.entries.push(CrateEntry {
                path: path.clone(),
                title,
                artist: Some(artist.to_owned()),
                format: format.to_owned(),
                duration: Some(duration),
                media_kind: MediaKind::Audio,
                thumb_hash: None,
            });
            custom_buckets[genre].push(path.clone());
            generated_paths.push(path);
        }

        for (name, bucket) in CUSTOM_CRATE_NAMES.iter().zip(custom_buckets) {
            let Some(index) = self.custom_crate_index(name) else {
                continue;
            };
            let custom = &mut self.custom_crates[index];
            let mut seen = custom
                .tracks
                .iter()
                .map(|path| path_cache_key(path))
                .collect::<HashSet<_>>();
            for path in bucket {
                if seen.insert(path_cache_key(&path)) {
                    custom.tracks.push(path);
                }
            }
        }
        let mut prepare_seen = self
            .prepare
            .iter()
            .map(|path| path_cache_key(path))
            .collect::<HashSet<_>>();
        for (index, path) in generated_paths.iter().enumerate() {
            if index % 97 == 0 && prepare_seen.insert(path_cache_key(path)) {
                self.prepare.push(path.clone());
            }
        }
        self.invalidate_indexes();
    }

    fn ensure_indexes(&self) {
        if self.indexes.borrow().built {
            return;
        }
        let built = self.build_indexes();
        *self.indexes.borrow_mut() = built;
    }

    fn build_indexes(&self) -> LibraryIndexes {
        let mut indexes = LibraryIndexes {
            built: true,
            ..LibraryIndexes::default()
        };
        let mut has_missing_artist = false;

        indexes.local.reserve(self.entries.len());
        for (index, entry) in self.entries.iter().enumerate() {
            let path_key = path_cache_key(&entry.path);
            let slots = indexes
                .local_by_key
                .entry(path_key.clone())
                .or_insert(LocalKeySlots {
                    first: index,
                    last: index,
                });
            slots.last = index;
            let title = display_title(&entry.title, &entry.path);
            let artist_lower = effective_artist(entry.artist.as_deref(), None).to_lowercase();
            if artist_lower.is_empty() {
                has_missing_artist = true;
            }
            let format = effective_format(&entry.format, &entry.path);
            indexes.local.push(LocalIndexEntry {
                path_key,
                path_lower: entry.path.to_string_lossy().to_lowercase(),
                title_lower: title.to_lowercase(),
                artist_lower,
                format_lower: format.to_lowercase(),
                crate_mask: 0,
            });
        }

        indexes.virtual_ranges = vec![HashMap::new(); self.virtual_crates.len()];
        for (crate_index, virtual_crate) in self.virtual_crates.iter().enumerate() {
            indexes
                .virtual_crate_by_id
                .entry(virtual_crate.id.clone())
                .or_insert(crate_index);
            let root_start = indexes.virtual_entries.len();
            let mut playlist_path = Vec::new();
            for (playlist_index, playlist) in virtual_crate.playlists.iter().enumerate() {
                playlist_path.push(playlist_index);
                build_virtual_playlist_index(
                    crate_index,
                    playlist,
                    &mut playlist_path,
                    &mut indexes.virtual_entries,
                    &mut indexes.virtual_by_key,
                    &mut indexes.virtual_ranges[crate_index],
                    &mut has_missing_artist,
                );
                playlist_path.pop();
            }
            let root_end = indexes.virtual_entries.len();
            indexes.virtual_ranges[crate_index].insert(Vec::new(), (root_start, root_end));
        }
        indexes
            .virtual_indices_by_key
            .reserve(indexes.virtual_entries.len());
        for (index, entry) in indexes.virtual_entries.iter().enumerate() {
            indexes
                .virtual_indices_by_key
                .entry(entry.path_key.clone())
                .or_default()
                .push(index);
        }
        indexes.has_missing_artist = has_missing_artist;

        let custom_count = self.custom_crates.len();
        let mut mask_by_key: HashMap<String, u64> = HashMap::new();
        indexes.custom_crates.reserve(custom_count);
        for (crate_index, custom) in self.custom_crates.iter().enumerate() {
            let mut seen = HashSet::new();
            let mut row_refs = Vec::new();
            for path in &custom.tracks {
                let key = path_cache_key(path);
                if !seen.insert(key.clone()) {
                    continue;
                }
                if crate_index < 64 {
                    *mask_by_key.entry(key.clone()).or_insert(0) |= 1_u64 << crate_index;
                }
                if let Some(slots) = indexes.local_by_key.get(&key) {
                    row_refs.push(RowRef::Local(slots.last));
                } else if let Some(&virtual_index) = indexes.virtual_by_key.get(&key) {
                    row_refs.push(RowRef::Virtual(virtual_index));
                }
            }
            indexes.custom_crates.push(CustomCrateIndex {
                name_lower: custom.name.to_lowercase(),
                row_refs,
            });
        }
        if !mask_by_key.is_empty() {
            for entry in &mut indexes.local {
                if let Some(&mask) = mask_by_key.get(&entry.path_key) {
                    entry.crate_mask = mask;
                }
            }
            for entry in &mut indexes.virtual_entries {
                if let Some(&mask) = mask_by_key.get(&entry.path_key) {
                    entry.crate_mask = mask;
                }
            }
        }
        indexes.custom_items = self
            .custom_crates
            .iter()
            .zip(&indexes.custom_crates)
            .map(|(custom, indexed)| LibrarySidebarItem {
                selection: LibrarySidebarSelection::CustomCrate(custom.name.clone()),
                label: custom.name.clone(),
                count: indexed.row_refs.len(),
                depth: 0,
                expandable: false,
                expanded: false,
            })
            .collect();

        let mut prepare_seen = HashSet::new();
        for (position, path) in self.prepare.iter().enumerate() {
            let key = path_cache_key(path);
            indexes
                .prepare_position
                .entry(key.clone())
                .or_insert(position);
            indexes.prepare_keys.insert(key.clone());
            if !prepare_seen.insert(key.clone()) {
                continue;
            }
            if let Some(slots) = indexes.local_by_key.get(&key) {
                indexes.prepare_rows.push(RowRef::Local(slots.last));
            } else if let Some(&virtual_index) = indexes.virtual_by_key.get(&key) {
                indexes.prepare_rows.push(RowRef::Virtual(virtual_index));
            }
        }

        let mut roots = self.folders.clone();
        roots.retain(|path| !path.as_os_str().is_empty());
        roots.sort_by_key(|path| (path.to_string_lossy().to_ascii_lowercase(), path.clone()));
        roots.dedup();
        let mut folder_roots: Vec<PathBuf> = Vec::new();
        for root in roots {
            if folder_roots
                .iter()
                .any(|parent| root == *parent || root.starts_with(parent))
            {
                continue;
            }
            folder_roots.push(root);
        }
        let mut counts: BTreeMap<PathBuf, usize> = BTreeMap::new();
        let mut rows_by_folder: HashMap<PathBuf, Vec<usize>> = HashMap::new();
        for root in &folder_roots {
            counts.insert(root.clone(), 0);
            rows_by_folder.entry(root.clone()).or_default();
        }
        for (index, entry) in self.entries.iter().enumerate() {
            let Some(root) = folder_roots
                .iter()
                .find(|root| self.folder_includes(root, &entry.path))
            else {
                continue;
            };
            *counts.entry(root.clone()).or_insert(0) += 1;
            rows_by_folder.entry(root.clone()).or_default().push(index);
            if let Some(parent) = entry.path.parent()
                && let Ok(relative) = parent.strip_prefix(root)
            {
                let mut current = root.clone();
                for component in relative.components() {
                    current.push(component.as_os_str());
                    *counts.entry(current.clone()).or_insert(0) += 1;
                    rows_by_folder
                        .entry(current.clone())
                        .or_default()
                        .push(index);
                }
            }
        }
        let mut children_by_parent: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        for path in counts.keys() {
            if let Some(parent) = path.parent() {
                children_by_parent
                    .entry(parent.to_path_buf())
                    .or_default()
                    .push(path.clone());
            }
        }
        for children in children_by_parent.values_mut() {
            children.sort_by_key(|path| (folder_label(path).to_ascii_lowercase(), path.clone()));
        }
        let mut folder_nodes = Vec::new();
        let mut folder_node_roots = Vec::with_capacity(folder_roots.len());
        for root in &folder_roots {
            folder_node_roots.push(build_folder_node(
                root,
                &counts,
                &children_by_parent,
                &mut folder_nodes,
            ));
        }

        let mut sorted_crates: Vec<usize> = (0..self.virtual_crates.len()).collect();
        sorted_crates.sort_by_key(|&index| {
            let virtual_crate = &self.virtual_crates[index];
            (virtual_crate.name.to_lowercase(), virtual_crate.id.clone())
        });
        let mut imported_nodes = Vec::new();
        let mut imported_roots = Vec::with_capacity(sorted_crates.len());
        for crate_index in sorted_crates {
            let virtual_crate = &self.virtual_crates[crate_index];
            let node_index = imported_nodes.len();
            imported_nodes.push(ImportedSidebarNode {
                crate_idx: crate_index,
                playlist: Vec::new(),
                label: virtual_crate.name.clone(),
                count: 0,
                children: Vec::new(),
            });
            let mut children = Vec::with_capacity(virtual_crate.playlists.len());
            let mut count = 0;
            for (playlist_index, playlist) in virtual_crate.playlists.iter().enumerate() {
                let mut playlist_path = vec![playlist_index];
                let (child, child_count) = build_imported_playlist_node(
                    crate_index,
                    playlist,
                    &mut playlist_path,
                    &mut imported_nodes,
                );
                children.push(child);
                count += child_count;
            }
            imported_nodes[node_index].count = count;
            imported_nodes[node_index].children = children;
            imported_roots.push(node_index);
        }

        indexes.folder_entry_rows = rows_by_folder;
        indexes.folder_nodes = folder_nodes;
        indexes.folder_node_roots = folder_node_roots;
        indexes.imported_nodes = imported_nodes;
        indexes.imported_roots = imported_roots;
        indexes
    }

    fn ensure_analysis_snapshot(&self, analysis_cache: &TrackAnalysisCache) {
        if self.indexes.borrow().analysis.is_some() {
            return;
        }
        let snapshot = {
            let indexes = self.indexes.borrow();
            let mut local = Vec::with_capacity(self.entries.len());
            for (index, entry) in self.entries.iter().enumerate() {
                let capture_artist = indexes
                    .local
                    .get(index)
                    .is_some_and(|entry| entry.artist_lower.is_empty());
                local.push(analysis_value(
                    analysis_cache.get(&entry.path),
                    capture_artist,
                ));
            }
            let mut virtual_entries = Vec::with_capacity(indexes.virtual_entries.len());
            for entry in &indexes.virtual_entries {
                let track =
                    virtual_playlist_ref(&self.virtual_crates[entry.crate_idx], &entry.playlist)
                        .and_then(|playlist| playlist.tracks.get(entry.track));
                let value = match track {
                    Some(track) => analysis_value(
                        analysis_cache.get(&track.path).or(Some(&track.analysis)),
                        entry.artist_lower.is_empty(),
                    ),
                    None => AnalysisValue::default(),
                };
                virtual_entries.push(value);
            }
            AnalysisSnapshot {
                local,
                virtual_entries,
            }
        };
        self.indexes.borrow_mut().analysis = Some(snapshot);
    }

    fn custom_crate_index(&self, name: &str) -> Option<usize> {
        let trimmed = name.trim();
        self.custom_crates
            .iter()
            .position(|custom| custom.name == trimmed)
            .or_else(|| {
                let needle = trimmed.to_lowercase();
                self.custom_crates
                    .iter()
                    .position(|custom| custom.name.to_lowercase() == needle)
            })
    }
}

#[derive(Debug, Default)]
struct LibraryIndexes {
    built: bool,
    local: Vec<LocalIndexEntry>,
    local_by_key: HashMap<String, LocalKeySlots>,
    virtual_entries: Vec<VirtualIndexEntry>,
    virtual_by_key: HashMap<String, usize>,
    virtual_indices_by_key: HashMap<String, Vec<usize>>,
    virtual_crate_by_id: HashMap<String, usize>,
    virtual_ranges: Vec<HashMap<Vec<usize>, (usize, usize)>>,
    has_missing_artist: bool,
    prepare_keys: HashSet<String>,
    prepare_position: HashMap<String, usize>,
    prepare_rows: Vec<RowRef>,
    custom_crates: Vec<CustomCrateIndex>,
    custom_items: Vec<LibrarySidebarItem>,
    folder_entry_rows: HashMap<PathBuf, Vec<usize>>,
    folder_nodes: Vec<FolderNode>,
    folder_node_roots: Vec<usize>,
    imported_nodes: Vec<ImportedSidebarNode>,
    imported_roots: Vec<usize>,
    analysis: Option<AnalysisSnapshot>,
}

#[derive(Debug)]
struct LocalIndexEntry {
    path_key: String,
    path_lower: String,
    title_lower: String,
    artist_lower: String,
    format_lower: String,
    crate_mask: u64,
}

#[derive(Debug)]
struct LocalKeySlots {
    first: usize,
    last: usize,
}

#[derive(Debug)]
struct VirtualIndexEntry {
    crate_idx: usize,
    playlist: Vec<usize>,
    track: usize,
    path_key: String,
    path_lower: String,
    title_lower: String,
    artist_lower: String,
    format_lower: String,
    duration: Option<f64>,
    missing: bool,
    crate_mask: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum RowRef {
    Local(usize),
    Virtual(usize),
}

#[derive(Debug)]
struct CustomCrateIndex {
    name_lower: String,
    row_refs: Vec<RowRef>,
}

#[derive(Debug)]
struct FolderNode {
    path: PathBuf,
    label: String,
    count: usize,
    children: Vec<usize>,
}

#[derive(Debug)]
struct ImportedSidebarNode {
    crate_idx: usize,
    playlist: Vec<usize>,
    label: String,
    count: usize,
    children: Vec<usize>,
}

#[derive(Debug, Default)]
struct AnalysisSnapshot {
    local: Vec<AnalysisValue>,
    virtual_entries: Vec<AnalysisValue>,
}

#[derive(Debug, Default)]
struct AnalysisValue {
    bpm: Option<f64>,
    key: Option<MusicalKey>,
    artist_lower: Option<String>,
}

#[derive(Debug)]
struct ViewMemo {
    key: ViewMemoKey,
    rows: Vec<MemoRow>,
    total_tracks: usize,
}

#[derive(Clone, Copy, Debug)]
struct MemoRow {
    row: RowRef,
    order: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct ViewMemoKey {
    revision: u64,
    selection: LibrarySidebarSelection,
    sort_column: LibrarySortColumn,
    sort_direction: SortDirection,
    needle: String,
    key_match_only: bool,
    bpm_window_pct: Option<f64>,
    reference: CrateReference,
    deck_keys: [Option<String>; 2],
}

struct TrackCandidate<'a> {
    order: usize,
    row: RowRef,
    sort_key: CandidateSortKey<'a>,
}

#[derive(Clone, Copy)]
enum CandidateSortKey<'a> {
    None,
    Text(Option<&'a str>),
    Status(Option<u8>),
    Bpm(Option<f64>),
    Key(Option<MusicalKey>),
    Duration(Option<f64>),
}

#[derive(Clone, Copy)]
struct ViewFilter<'a> {
    library: &'a LibraryState,
    indexes: &'a LibraryIndexes,
    snapshot: Option<&'a AnalysisSnapshot>,
    needle: &'a str,
    matching_mask: u64,
    matching_fallback: Option<&'a HashSet<String>>,
    reference: CrateReference,
    deck_keys: &'a [Option<String>; 2],
    key_match_only: bool,
    bpm_window_pct: Option<f64>,
    sort_column: LibrarySortColumn,
}

impl<'a> ViewFilter<'a> {
    fn matches(
        &self,
        title_lower: &str,
        artist_lower: &str,
        path_lower: &str,
        format_lower: &str,
        path_key: &str,
        crate_mask: u64,
    ) -> bool {
        if !self.needle.is_empty() {
            let field_match = title_lower.contains(self.needle)
                || artist_lower.contains(self.needle)
                || path_lower.contains(self.needle)
                || format_lower.contains(self.needle);
            if !field_match {
                let crate_match = (self.matching_mask != 0
                    && (crate_mask & self.matching_mask) != 0)
                    || self
                        .matching_fallback
                        .is_some_and(|keys| keys.contains(path_key));
                if !crate_match {
                    return false;
                }
            }
        }
        true
    }

    fn matches_analysis(&self, value: Option<&AnalysisValue>) -> bool {
        if self.key_match_only {
            let Some(reference_key) = self.reference.key else {
                return false;
            };
            let key = value.and_then(|value| value.key);
            if !key.is_some_and(|key| key.harmonic_match(reference_key).is_compatible()) {
                return false;
            }
        }
        if let Some(window_pct) = self.bpm_window_pct {
            let Some(reference_bpm) = self.reference.bpm else {
                return false;
            };
            let bpm = value.and_then(|value| value.bpm);
            if !bpm.is_some_and(|bpm| bpm_matches_window(bpm, reference_bpm, window_pct)) {
                return false;
            }
        }
        true
    }

    fn row_candidate(&self, row: RowRef, order: usize) -> Option<TrackCandidate<'a>> {
        match row {
            RowRef::Local(index) => self.local_candidate(index, order),
            RowRef::Virtual(index) => self.virtual_candidate(index, order),
        }
    }

    fn local_candidate(&self, local_index: usize, order: usize) -> Option<TrackCandidate<'a>> {
        let entry = self.library.entries.get(local_index)?;
        let indexed = self.indexes.local.get(local_index)?;
        let value = self
            .snapshot
            .and_then(|snapshot| snapshot.local.get(local_index));
        let artist_lower = effective_artist_lower(
            &indexed.artist_lower,
            value.and_then(|value| value.artist_lower.as_deref()),
        );
        if !self.matches(
            &indexed.title_lower,
            artist_lower,
            &indexed.path_lower,
            &indexed.format_lower,
            &indexed.path_key,
            indexed.crate_mask,
        ) {
            return None;
        }
        if (self.key_match_only || self.bpm_window_pct.is_some()) && !self.matches_analysis(value) {
            return None;
        }
        let sort_key = match self.sort_column {
            LibrarySortColumn::Default => CandidateSortKey::None,
            LibrarySortColumn::Status => CandidateSortKey::Status(status_rank(track_status_for(
                self.deck_keys,
                &self.library.played_tracks,
                &indexed.path_key,
                self.library.missing_files.contains(&indexed.path_key),
            ))),
            LibrarySortColumn::Title => CandidateSortKey::Text(sort_text(&indexed.title_lower)),
            LibrarySortColumn::Artist => CandidateSortKey::Text(sort_text(artist_lower)),
            LibrarySortColumn::Bpm => CandidateSortKey::Bpm(value.and_then(|value| value.bpm)),
            LibrarySortColumn::Key => CandidateSortKey::Key(value.and_then(|value| value.key)),
            LibrarySortColumn::Time => CandidateSortKey::Duration(entry.duration),
        };
        Some(TrackCandidate {
            order,
            row: RowRef::Local(local_index),
            sort_key,
        })
    }

    fn virtual_candidate(&self, virtual_index: usize, order: usize) -> Option<TrackCandidate<'a>> {
        let indexed = self.indexes.virtual_entries.get(virtual_index)?;
        let value = self
            .snapshot
            .and_then(|snapshot| snapshot.virtual_entries.get(virtual_index));
        let artist_lower = effective_artist_lower(
            &indexed.artist_lower,
            value.and_then(|value| value.artist_lower.as_deref()),
        );
        if !self.matches(
            &indexed.title_lower,
            artist_lower,
            &indexed.path_lower,
            &indexed.format_lower,
            &indexed.path_key,
            indexed.crate_mask,
        ) {
            return None;
        }
        if (self.key_match_only || self.bpm_window_pct.is_some()) && !self.matches_analysis(value) {
            return None;
        }
        let sort_key = match self.sort_column {
            LibrarySortColumn::Default => CandidateSortKey::None,
            LibrarySortColumn::Status => CandidateSortKey::Status(status_rank(track_status_for(
                self.deck_keys,
                &self.library.played_tracks,
                &indexed.path_key,
                indexed.missing,
            ))),
            LibrarySortColumn::Title => CandidateSortKey::Text(sort_text(&indexed.title_lower)),
            LibrarySortColumn::Artist => CandidateSortKey::Text(sort_text(artist_lower)),
            LibrarySortColumn::Bpm => CandidateSortKey::Bpm(value.and_then(|value| value.bpm)),
            LibrarySortColumn::Key => CandidateSortKey::Key(value.and_then(|value| value.key)),
            LibrarySortColumn::Time => CandidateSortKey::Duration(indexed.duration),
        };
        Some(TrackCandidate {
            order,
            row: RowRef::Virtual(virtual_index),
            sort_key,
        })
    }
}

fn compare_candidates(
    left: &TrackCandidate<'_>,
    right: &TrackCandidate<'_>,
    column: LibrarySortColumn,
    direction: SortDirection,
) -> Ordering {
    let descending = direction == SortDirection::Desc;
    if column == LibrarySortColumn::Default {
        let ordering = left.order.cmp(&right.order);
        return if descending {
            ordering.reverse()
        } else {
            ordering
        };
    }
    let ordering = match (column, left.sort_key, right.sort_key) {
        (
            LibrarySortColumn::Status,
            CandidateSortKey::Status(left),
            CandidateSortKey::Status(right),
        ) => compare_option_known_first(left, right, descending, |left, right| left.cmp(&right)),
        (
            LibrarySortColumn::Title | LibrarySortColumn::Artist,
            CandidateSortKey::Text(left),
            CandidateSortKey::Text(right),
        ) => compare_option_known_first(left, right, descending, |left, right| left.cmp(right)),
        (LibrarySortColumn::Bpm, CandidateSortKey::Bpm(left), CandidateSortKey::Bpm(right)) => {
            compare_option_known_first(left, right, descending, |left, right| {
                left.total_cmp(&right)
            })
        }
        (LibrarySortColumn::Key, CandidateSortKey::Key(left), CandidateSortKey::Key(right)) => {
            compare_option_known_first(left, right, descending, |left, right| {
                key_sort_key(left).cmp(&key_sort_key(right))
            })
        }
        (
            LibrarySortColumn::Time,
            CandidateSortKey::Duration(left),
            CandidateSortKey::Duration(right),
        ) => compare_option_known_first(left, right, descending, |left, right| {
            left.total_cmp(&right)
        }),
        _ => Ordering::Equal,
    };
    ordering.then_with(|| left.order.cmp(&right.order))
}

fn materialize_row(indexes: &LibraryIndexes, library: &LibraryState, row: RowRef) -> LibraryRowId {
    match row {
        RowRef::Local(index) => LibraryRowId::Local(index),
        RowRef::Virtual(index) => {
            let entry = &indexes.virtual_entries[index];
            LibraryRowId::Virtual {
                crate_id: library.virtual_crates[entry.crate_idx].id.clone(),
                playlist: entry.playlist.clone(),
                track: entry.track,
            }
        }
    }
}

/// A TIME sort candidate owning only its duration key and scope order, for in-place row moves.
fn time_sort_candidate(order: usize, duration: Option<f64>) -> TrackCandidate<'static> {
    TrackCandidate {
        order,
        row: RowRef::Local(0),
        sort_key: CandidateSortKey::Duration(duration),
    }
}

fn row_duration(indexes: &LibraryIndexes, entries: &[CrateEntry], row: RowRef) -> Option<f64> {
    match row {
        RowRef::Local(index) => entries.get(index).and_then(|entry| entry.duration),
        RowRef::Virtual(index) => indexes
            .virtual_entries
            .get(index)
            .and_then(|entry| entry.duration),
    }
}

fn cache_row_matches(
    indexes: &LibraryIndexes,
    virtual_crates: &[VirtualCrate],
    id: &LibraryRowId,
    row: RowRef,
) -> bool {
    match (row, id) {
        (RowRef::Local(index), LibraryRowId::Local(id_index)) => index == *id_index,
        (
            RowRef::Virtual(index),
            LibraryRowId::Virtual {
                crate_id,
                playlist,
                track,
            },
        ) => indexes.virtual_entries.get(index).is_some_and(|entry| {
            virtual_crates
                .get(entry.crate_idx)
                .is_some_and(|virtual_crate| virtual_crate.id == *crate_id)
                && entry.playlist == *playlist
                && entry.track == *track
        }),
        _ => false,
    }
}

fn effective_artist_lower<'a>(primary: &'a str, fallback: Option<&'a str>) -> &'a str {
    if primary.is_empty() {
        fallback.unwrap_or("")
    } else {
        primary
    }
}

fn sort_text(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn analysis_value(analysis: Option<&TrackAnalysis>, capture_artist: bool) -> AnalysisValue {
    let Some(analysis) = analysis else {
        return AnalysisValue::default();
    };
    let artist_lower = if capture_artist {
        analysis
            .artist
            .as_deref()
            .map(str::trim)
            .filter(|artist| !artist.is_empty())
            .map(str::to_lowercase)
    } else {
        None
    };
    AnalysisValue {
        bpm: analysis.effective_bpm(),
        key: analysis.key,
        artist_lower,
    }
}

fn compare_option_known_first<T: Copy>(
    left: Option<T>,
    right: Option<T>,
    descending: bool,
    compare: impl Fn(T, T) -> Ordering,
) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => {
            let ordering = compare(left, right);
            if descending {
                ordering.reverse()
            } else {
                ordering
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn status_rank(status: LibraryTrackStatus) -> Option<u8> {
    match status {
        LibraryTrackStatus::DeckA => Some(0),
        LibraryTrackStatus::DeckB => Some(1),
        LibraryTrackStatus::BothDecks => Some(2),
        LibraryTrackStatus::Missing => Some(3),
        LibraryTrackStatus::Played => Some(4),
        LibraryTrackStatus::None => None,
    }
}

fn key_sort_key(key: MusicalKey) -> (u8, u8) {
    // A (minor) precedes B (major) at each Camelot number so relative keys sit together.
    (key.camelot_number(), u8::from(!key.is_minor()))
}

fn track_status_for(
    deck_keys: &[Option<String>; 2],
    played: &HashSet<String>,
    path_key: &str,
    missing: bool,
) -> LibraryTrackStatus {
    let on_deck_a = deck_keys[0].as_deref() == Some(path_key);
    let on_deck_b = deck_keys[1].as_deref() == Some(path_key);
    if on_deck_a && on_deck_b {
        LibraryTrackStatus::BothDecks
    } else if on_deck_a {
        LibraryTrackStatus::DeckA
    } else if on_deck_b {
        LibraryTrackStatus::DeckB
    } else if missing {
        LibraryTrackStatus::Missing
    } else if played.contains(path_key) {
        LibraryTrackStatus::Played
    } else {
        LibraryTrackStatus::None
    }
}

fn row_key(row_id: &LibraryRowId) -> String {
    match row_id {
        LibraryRowId::Local(index) => format!("local:{index}"),
        LibraryRowId::Virtual {
            crate_id,
            playlist,
            track,
        } => {
            let playlist_text = playlist
                .iter()
                .map(|index| index.to_string())
                .collect::<Vec<_>>()
                .join(".");
            format!("virtual:{crate_id}:{playlist_text}:{track}")
        }
    }
}

fn analysis_texts(
    analysis: Option<&TrackAnalysis>,
    key_notation: KeyNotation,
) -> (Option<MusicalKey>, String, String) {
    match analysis {
        Some(analysis) => (
            analysis.key,
            analysis.bpm_text(),
            analysis.key_text(key_notation),
        ),
        None => (None, "—".to_owned(), "—".to_owned()),
    }
}

fn format_duration_text(seconds: Option<f64>) -> String {
    match seconds.filter(|seconds| seconds.is_finite() && *seconds >= 0.0) {
        Some(seconds) => format!("{:.0}:{:02.0}", (seconds / 60.0).floor(), seconds % 60.0),
        None => "—".to_owned(),
    }
}

fn display_title(title: &str, path: &Path) -> String {
    if !title.trim().is_empty() {
        return title.to_owned();
    }
    path.file_stem().map_or_else(
        || path.to_string_lossy().into_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    )
}

fn effective_artist(primary: Option<&str>, fallback: Option<&str>) -> String {
    let artist = primary
        .filter(|artist| !artist.trim().is_empty())
        .or_else(|| fallback.filter(|artist| !artist.trim().is_empty()))
        .unwrap_or_default();
    artist.trim().to_owned()
}

fn effective_format(format: &str, path: &Path) -> String {
    if format.trim().is_empty() {
        format_from_path(path)
    } else {
        format.trim().to_ascii_uppercase()
    }
}

fn format_from_path(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_uppercase)
        .unwrap_or_default()
}

fn folder_label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn virtual_playlist_ref<'a>(
    virtual_crate: &'a VirtualCrate,
    playlist_path: &[usize],
) -> Option<&'a ImportedPlaylist> {
    let mut current = virtual_crate.playlists.get(*playlist_path.first()?)?;
    for index in &playlist_path[1..] {
        current = current.children.get(*index)?;
    }
    Some(current)
}

fn virtual_playlist_mut<'a>(
    virtual_crate: &'a mut VirtualCrate,
    playlist_path: &[usize],
) -> Option<&'a mut ImportedPlaylist> {
    let mut current = virtual_crate.playlists.get_mut(*playlist_path.first()?)?;
    for index in &playlist_path[1..] {
        current = current.children.get_mut(*index)?;
    }
    Some(current)
}

fn build_virtual_playlist_index(
    crate_idx: usize,
    playlist: &ImportedPlaylist,
    playlist_path: &mut Vec<usize>,
    entries: &mut Vec<VirtualIndexEntry>,
    by_key: &mut HashMap<String, usize>,
    ranges: &mut HashMap<Vec<usize>, (usize, usize)>,
    has_missing_artist: &mut bool,
) {
    let start = entries.len();
    for (track_index, track) in playlist.tracks.iter().enumerate() {
        let path_key = path_cache_key(&track.path);
        let title = display_title(&track.title, &track.path);
        let artist_lower = effective_artist(Some(track.artist.as_str()), None).to_lowercase();
        if artist_lower.is_empty() {
            *has_missing_artist = true;
        }
        let index = entries.len();
        entries.push(VirtualIndexEntry {
            crate_idx,
            playlist: playlist_path.clone(),
            track: track_index,
            path_key: path_key.clone(),
            path_lower: track.path.to_string_lossy().to_lowercase(),
            title_lower: title.to_lowercase(),
            artist_lower,
            format_lower: format_from_path(&track.path).to_lowercase(),
            duration: track.duration,
            missing: track.missing,
            crate_mask: 0,
        });
        by_key.entry(path_key).or_insert(index);
    }
    for (child_index, child) in playlist.children.iter().enumerate() {
        playlist_path.push(child_index);
        build_virtual_playlist_index(
            crate_idx,
            child,
            playlist_path,
            entries,
            by_key,
            ranges,
            has_missing_artist,
        );
        playlist_path.pop();
    }
    let end = entries.len();
    ranges.insert(playlist_path.clone(), (start, end));
}

fn build_folder_node(
    path: &Path,
    counts: &BTreeMap<PathBuf, usize>,
    children_by_parent: &HashMap<PathBuf, Vec<PathBuf>>,
    nodes: &mut Vec<FolderNode>,
) -> usize {
    let node_index = nodes.len();
    nodes.push(FolderNode {
        path: path.to_path_buf(),
        label: folder_label(path),
        count: counts.get(path).copied().unwrap_or(0),
        children: Vec::new(),
    });
    let child_paths = children_by_parent
        .get(path)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut children = Vec::with_capacity(child_paths.len());
    for child in child_paths {
        children.push(build_folder_node(child, counts, children_by_parent, nodes));
    }
    nodes[node_index].children = children;
    node_index
}

fn build_imported_playlist_node(
    crate_idx: usize,
    playlist: &ImportedPlaylist,
    playlist_path: &mut Vec<usize>,
    nodes: &mut Vec<ImportedSidebarNode>,
) -> (usize, usize) {
    let node_index = nodes.len();
    nodes.push(ImportedSidebarNode {
        crate_idx,
        playlist: playlist_path.clone(),
        label: playlist.name.clone(),
        count: 0,
        children: Vec::new(),
    });
    let mut children = Vec::with_capacity(playlist.children.len());
    let mut count = playlist.tracks.len();
    for (child_index, child) in playlist.children.iter().enumerate() {
        playlist_path.push(child_index);
        let (child_node, child_count) =
            build_imported_playlist_node(crate_idx, child, playlist_path, nodes);
        playlist_path.pop();
        children.push(child_node);
        count += child_count;
    }
    nodes[node_index].count = count;
    nodes[node_index].children = children;
    (node_index, count)
}

fn push_imported_sidebar_items_from_index(
    items: &mut Vec<LibrarySidebarItem>,
    virtual_crates: &[VirtualCrate],
    expanded_nodes: &HashSet<LibrarySidebarSelection>,
    indexes: &LibraryIndexes,
    node_index: usize,
    depth: usize,
) {
    let node = &indexes.imported_nodes[node_index];
    let selection = LibrarySidebarSelection::ImportedCrate {
        crate_id: virtual_crates[node.crate_idx].id.clone(),
        playlist: node.playlist.clone(),
    };
    let expandable = !node.children.is_empty();
    let expanded = expandable && expanded_nodes.contains(&selection);
    items.push(LibrarySidebarItem {
        selection,
        label: node.label.clone(),
        count: node.count,
        depth,
        expandable,
        expanded,
    });
    if expanded {
        for &child in &node.children {
            push_imported_sidebar_items_from_index(
                items,
                virtual_crates,
                expanded_nodes,
                indexes,
                child,
                depth + 1,
            );
        }
    }
}

fn push_folder_sidebar_items_from_index(
    items: &mut Vec<LibrarySidebarItem>,
    expanded_nodes: &HashSet<LibrarySidebarSelection>,
    indexes: &LibraryIndexes,
    node_index: usize,
    depth: usize,
) {
    let node = &indexes.folder_nodes[node_index];
    let selection = LibrarySidebarSelection::Folder(node.path.clone());
    let expandable = !node.children.is_empty();
    let expanded = expandable && expanded_nodes.contains(&selection);
    items.push(LibrarySidebarItem {
        selection,
        label: node.label.clone(),
        count: node.count,
        depth,
        expandable,
        expanded,
    });
    if expanded {
        for &child in &node.children {
            push_folder_sidebar_items_from_index(items, expanded_nodes, indexes, child, depth + 1);
        }
    }
}

struct FixtureRng {
    state: u64,
}

impl FixtureRng {
    fn new(seed: u64) -> Self {
        Self { state: seed.max(1) }
    }

    fn next(&mut self) -> u64 {
        let mut value = self.state;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.state = value;
        value
    }

    fn pick(&mut self, len: usize) -> usize {
        if len == 0 {
            0
        } else {
            (self.next() % len as u64) as usize
        }
    }
}

fn fixture_bpm(genre: usize, rng: &mut FixtureRng) -> f64 {
    let bpm = match genre {
        0 => {
            if rng.pick(4) == 0 {
                138.0 + rng.pick(150) as f64 / 10.0
            } else {
                68.0 + rng.pick(150) as f64 / 10.0
            }
        }
        1 => 66.0 + rng.pick(380) as f64 / 10.0,
        2 => {
            if rng.pick(10) == 0 {
                79.0 + rng.pick(110) as f64 / 10.0
            } else {
                160.0 + rng.pick(190) as f64 / 10.0
            }
        }
        _ => {
            if rng.pick(2) == 0 {
                70.0 + rng.pick(110) as f64 / 10.0
            } else {
                140.0 + rng.pick(120) as f64 / 10.0
            }
        }
    };
    (bpm * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::FileFingerprint;

    fn local_entry(
        path: &str,
        title: &str,
        artist: &str,
        format: &str,
        duration: Option<f64>,
    ) -> CrateEntry {
        CrateEntry {
            path: PathBuf::from(path),
            title: title.to_owned(),
            artist: (!artist.is_empty()).then(|| artist.to_owned()),
            format: format.to_owned(),
            duration,
            media_kind: MediaKind::Audio,
            thumb_hash: None,
        }
    }

    fn insert_analysis(
        cache: &mut TrackAnalysisCache,
        path: &str,
        bpm: Option<f64>,
        key: Option<MusicalKey>,
    ) {
        let mut analysis = TrackAnalysis::default();
        if let Some(bpm) = bpm {
            analysis.set_bpm(bpm, 0.9);
        }
        if let Some(key) = key {
            analysis.set_key(key, 0.8);
        }
        cache.insert_analysis(PathBuf::from(path), analysis);
    }

    #[test]
    fn filters_and_sorts_narrow_rows() {
        {
            // Search harmonic and bpm window filters narrow rows and keep scope total.
            let mut library = LibraryState::new();
            library.entries = vec![
                local_entry(
                    "Library/Jungle/Alpha.flac",
                    "Alpha Dub",
                    "King Tubby",
                    "FLAC",
                    Some(240.0),
                ),
                local_entry(
                    "Library/Dub/Beta.wav",
                    "Beta Stepper",
                    "Scientist",
                    "WAV",
                    Some(300.0),
                ),
                local_entry(
                    "Library/Dub/Gamma.flac",
                    "Gamma Echo",
                    "Mad Professor",
                    "FLAC",
                    None,
                ),
            ];
            let mut cache = TrackAnalysisCache::new();
            insert_analysis(
                &mut cache,
                "Library/Jungle/Alpha.flac",
                Some(170.0),
                Some(MusicalKey::minor(9)),
            );
            insert_analysis(
                &mut cache,
                "Library/Dub/Beta.wav",
                Some(70.0),
                Some(MusicalKey::major(0)),
            );
            insert_analysis(
                &mut cache,
                "Library/Dub/Gamma.flac",
                Some(128.0),
                Some(MusicalKey::minor(6)),
            );
            let reference = CrateReference {
                key: Some(MusicalKey::minor(9)),
                bpm: Some(140.0),
            };
            let no_deck = None::<PathBuf>;
            let deck_paths = [&no_deck, &no_deck];
            let mut view = LibraryViewCache::default();

            library.rebuild_view_cache(
                &cache,
                reference,
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(view.rows.len(), 3);
            assert_eq!(view.total_tracks, 3);
            assert_eq!(view.version, 1);

            library.create_custom_crate("Late Night");
            library.add_to_custom_crate("Late Night", "Library/Dub/Beta.wav".into());
            for (needle, expected_path) in [
                ("late NIGHT", "Library/Dub/Beta.wav"),
                ("alpha DUB", "Library/Jungle/Alpha.flac"),
                ("SCIENTIST", "Library/Dub/Beta.wav"),
                ("jungle", "Library/Jungle/Alpha.flac"),
                ("wAv", "Library/Dub/Beta.wav"),
            ] {
                library.search_text = needle.to_owned();
                library.rebuild_view_cache(
                    &cache,
                    reference,
                    deck_paths,
                    KeyNotation::Standard,
                    &mut view,
                );
                assert_eq!(view.rows.len(), 1, "search {needle}");
                assert_eq!(view.total_tracks, 3, "filters keep the scope total");
                let path = match &view.rows[0] {
                    LibraryRowId::Local(index) => &library.entries[*index].path,
                    _ => panic!("expected local row"),
                };
                assert_eq!(path, &PathBuf::from(expected_path), "search {needle}");
            }

            library.search_text.clear();
            library.key_match_only = true;
            library.rebuild_view_cache(
                &cache,
                reference,
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(
                view.rows,
                vec![LibraryRowId::Local(0), LibraryRowId::Local(1)],
                "Am keeps exact Am and relative C major, dropping F#m"
            );

            library.key_match_only = false;
            library.bpm_window_pct = Some(6.0);
            library.rebuild_view_cache(
                &cache,
                reference,
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(
                view.rows,
                vec![LibraryRowId::Local(1)],
                "±6% around 140 includes half-time 70"
            );

            library.key_match_only = true;
            library.search_text = "Scientist".to_owned();
            library.rebuild_view_cache(
                &cache,
                reference,
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(view.rows, vec![LibraryRowId::Local(1)]);
            assert_eq!(view.total_tracks, 3);

            let empty_reference = CrateReference::default();
            library.search_text.clear();
            library.bpm_window_pct = None;
            library.rebuild_view_cache(
                &cache,
                empty_reference,
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert!(
                view.rows.is_empty(),
                "missing reference key matches nothing"
            );
            library.key_match_only = false;
            library.bpm_window_pct = Some(6.0);
            library.rebuild_view_cache(
                &cache,
                empty_reference,
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert!(
                view.rows.is_empty(),
                "missing reference BPM matches nothing"
            );
            assert_eq!(view.total_tracks, 3);
            let _ = library;
        }
        {
            // Multi column sort places missing values last in both directions.
            let mut library = LibraryState::new();
            library.entries = vec![
                local_entry("sort/a.wav", "Zebra Dub", "King Tubby", "WAV", Some(300.0)),
                local_entry("sort/b.wav", "alpha Stepper", "", "FLAC", None),
                local_entry(
                    "sort/c.wav",
                    "Beta Echo",
                    "Augustus Pablo",
                    "MP3",
                    Some(180.0),
                ),
                local_entry("sort/d.wav", "Delta Version", "", "WAV", Some(240.0)),
            ];
            let mut cache = TrackAnalysisCache::new();
            insert_analysis(
                &mut cache,
                "sort/a.wav",
                Some(174.0),
                Some(MusicalKey::minor(9)),
            );
            insert_analysis(
                &mut cache,
                "sort/b.wav",
                Some(70.0),
                Some(MusicalKey::major(0)),
            );
            insert_analysis(&mut cache, "sort/c.wav", None, Some(MusicalKey::minor(6)));
            insert_analysis(&mut cache, "sort/d.wav", Some(90.0), None);

            let played_path = library.entries[1].path.clone();
            library.mark_played(&played_path);
            let deck_a = Some(library.entries[0].path.clone());
            let deck_b = Some(library.entries[3].path.clone());
            let deck_paths = [&deck_a, &deck_b];
            let mut view = LibraryViewCache::default();

            let cases = [
                (
                    LibrarySortColumn::Default,
                    SortDirection::Asc,
                    vec![0, 1, 2, 3],
                ),
                (
                    LibrarySortColumn::Default,
                    SortDirection::Desc,
                    vec![3, 2, 1, 0],
                ),
                (
                    LibrarySortColumn::Status,
                    SortDirection::Asc,
                    vec![0, 3, 1, 2],
                ),
                (
                    LibrarySortColumn::Status,
                    SortDirection::Desc,
                    vec![1, 3, 0, 2],
                ),
                (
                    LibrarySortColumn::Title,
                    SortDirection::Asc,
                    vec![1, 2, 3, 0],
                ),
                (
                    LibrarySortColumn::Title,
                    SortDirection::Desc,
                    vec![0, 3, 2, 1],
                ),
                (
                    LibrarySortColumn::Artist,
                    SortDirection::Asc,
                    vec![2, 0, 1, 3],
                ),
                (
                    LibrarySortColumn::Artist,
                    SortDirection::Desc,
                    vec![0, 2, 1, 3],
                ),
                (LibrarySortColumn::Bpm, SortDirection::Asc, vec![1, 3, 0, 2]),
                (
                    LibrarySortColumn::Bpm,
                    SortDirection::Desc,
                    vec![0, 3, 1, 2],
                ),
                (LibrarySortColumn::Key, SortDirection::Asc, vec![0, 1, 2, 3]),
                (
                    LibrarySortColumn::Key,
                    SortDirection::Desc,
                    vec![2, 1, 0, 3],
                ),
                (
                    LibrarySortColumn::Time,
                    SortDirection::Asc,
                    vec![2, 3, 0, 1],
                ),
                (
                    LibrarySortColumn::Time,
                    SortDirection::Desc,
                    vec![0, 3, 2, 1],
                ),
            ];
            for (column, direction, expected) in cases {
                library.sort_column = column;
                library.sort_direction = direction;
                library.rebuild_view_cache(
                    &cache,
                    CrateReference::default(),
                    deck_paths,
                    KeyNotation::Standard,
                    &mut view,
                );
                let actual = view
                    .rows
                    .iter()
                    .map(|row| match row {
                        LibraryRowId::Local(index) => *index,
                        _ => panic!("expected local row"),
                    })
                    .collect::<Vec<_>>();
                assert_eq!(actual, expected, "sort {column:?} {direction:?}");
            }
        }
    }

    #[test]
    fn in_place_row_updates_match_a_full_rebuild() {
        {
            // Duration change moves time sorted row in place like a full rebuild.
            const COUNT: usize = 50_000;
            let mut library = LibraryState::new();
            library.entries = (0..COUNT)
                .map(|index| {
                    let path = if index >= 333 && index % 1000 == 333 {
                        format!("Library/Set/Artist - Track {}.flac", index - 333)
                    } else {
                        format!("Library/Set/Artist - Track {index}.flac")
                    };
                    let title = if index % 3 == 0 {
                        format!("Dub Stepper {index}")
                    } else {
                        format!("Jungle Roller {index}")
                    };
                    let duration = if index % 13 == 0 {
                        None
                    } else if index % 3 == 0 {
                        Some(120.0 + (index % 5) as f64)
                    } else {
                        Some(60.0 + (index % 97) as f64 * 0.5)
                    };
                    local_entry(&path, &title, "Artist", "FLAC", duration)
                })
                .collect();
            let cache = TrackAnalysisCache::new();
            let reference = CrateReference::default();
            let no_deck = None::<PathBuf>;
            let deck_paths = [&no_deck, &no_deck];
            let mut view = LibraryViewCache::default();

            fn check_move(
                library: &mut LibraryState,
                cache: &TrackAnalysisCache,
                view: &mut LibraryViewCache,
                target: usize,
                seconds: f64,
                context: &str,
            ) {
                let reference = CrateReference::default();
                let deck_paths = [&None, &None];
                let path = library.entries[target].path.clone();
                // A load marks the track as played before its new length arrives.
                library.mark_played(&path);
                assert!(
                    library.set_duration(&path, seconds),
                    "{context}: duration must change"
                );
                assert_eq!(
                    library.apply_duration_changes_to_view_cache(reference, deck_paths, view),
                    DurationViewUpdate::Updated,
                    "{context}: must not take the full rebuild path"
                );
                let incremental_rows = view.rows.clone();
                library.view_memo.get_mut().take();
                library.rebuild_view_cache(
                    cache,
                    reference,
                    deck_paths,
                    KeyNotation::Standard,
                    view,
                );
                assert_eq!(
                    incremental_rows, view.rows,
                    "{context}: row order must match a full rebuild"
                );
            }

            library.sort_column = LibrarySortColumn::Time;
            library.sort_direction = SortDirection::Asc;
            library.search_text = "dub stepper".to_owned();
            library.rebuild_view_cache(
                &cache,
                reference,
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            // An unknown duration on a path shared by several rows moves into a tied value.
            check_move(
                &mut library,
                &cache,
                &mut view,
                0,
                120.0,
                "asc unknown duplicate",
            );
            // A known duration moves into another tied value, keeping order tie-breaks.
            check_move(&mut library, &cache, &mut view, 24_000, 121.0, "asc tie");

            library.sort_direction = SortDirection::Desc;
            library.view_memo.get_mut().take();
            library.rebuild_view_cache(
                &cache,
                reference,
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            check_move(&mut library, &cache, &mut view, 3, 121.0, "desc tie");
            check_move(&mut library, &cache, &mut view, 48_000, 123.0, "desc tie");
        }
        {
            // Duration change moves every duplicate imported row in place.
            let mut library = LibraryState::new();
            let mut playlist = ImportedPlaylist::new("Set");
            for index in 0..300 {
                let path = if index < 60 {
                    PathBuf::from("Imported/Dup A.flac")
                } else if index < 120 {
                    PathBuf::from("Imported/Dup B.flac")
                } else {
                    PathBuf::from(format!("Imported/Unique {index}.wav"))
                };
                let mut track = crate::track_meta::ImportedTrack::new(path);
                track.title = format!("Track {index}");
                track.duration = if index < 120 || index % 7 == 0 {
                    None
                } else {
                    Some(120.0 + (index % 5) as f64)
                };
                playlist.tracks.push(track);
            }
            library.virtual_crates = vec![VirtualCrate {
                id: "m3u:dup".to_owned(),
                name: "Imported".to_owned(),
                source: crate::track_meta::ImportSource::M3u,
                origin: None,
                playlists: vec![playlist],
            }];
            library.selection = LibrarySidebarSelection::ImportedCrate {
                crate_id: "m3u:dup".to_owned(),
                playlist: Vec::new(),
            };
            library.sort_column = LibrarySortColumn::Time;
            let cache = TrackAnalysisCache::new();
            let reference = CrateReference::default();
            let no_deck = None::<PathBuf>;
            let deck_paths = [&no_deck, &no_deck];
            let mut view = LibraryViewCache::default();
            let cases = [
                (SortDirection::Asc, "Imported/Dup A.flac", 210.5),
                (SortDirection::Desc, "Imported/Dup B.flac", 330.25),
            ];
            for (direction, path, seconds) in cases {
                library.sort_direction = direction;
                library.view_memo.get_mut().take();
                library.rebuild_view_cache(
                    &cache,
                    reference,
                    deck_paths,
                    KeyNotation::Standard,
                    &mut view,
                );
                assert!(library.set_duration(Path::new(path), seconds));
                assert_eq!(
                    library.apply_duration_changes_to_view_cache(reference, deck_paths, &mut view),
                    DurationViewUpdate::Updated,
                    "direction {direction:?}"
                );
                let incremental_rows = view.rows.clone();
                library.view_memo.get_mut().take();
                library.rebuild_view_cache(
                    &cache,
                    reference,
                    deck_paths,
                    KeyNotation::Standard,
                    &mut view,
                );
                assert_eq!(incremental_rows, view.rows, "direction {direction:?}");
            }
        }
        {
            // Thumb hashes update for video and audio entries.
            let missing = PathBuf::from("Library/missing.wav");
            let video = CrateEntry {
                media_kind: MediaKind::Video,
                thumb_hash: Some("0123abcd".to_owned()),
                ..local_entry(
                    "Library/Clips/intro.mp4",
                    "Intro Clip",
                    "",
                    "MP4",
                    Some(15.0),
                )
            };
            let audio_path = PathBuf::from("Library/Dub/alpha.wav");
            let audio = local_entry(
                "Library/Dub/alpha.wav",
                "Alpha",
                "King Tubby",
                "WAV",
                Some(200.0),
            );
            let mut library = LibraryState::new();
            library.entries = vec![video, audio];
            let video_path = PathBuf::from("Library/Clips/intro.mp4");
            assert_eq!(library.thumb_hash_for_path(&video_path), Some("0123abcd"));
            assert_eq!(library.thumb_hash_for_path(&audio_path), None);
            assert!(!library.set_thumb_hash(&video_path, Some("0123abcd".to_owned())));
            assert!(library.set_thumb_hash(&video_path, Some("ffff0000".to_owned())));
            assert_eq!(library.thumb_hash_for_path(&video_path), Some("ffff0000"));
            assert!(library.set_thumb_hash(&video_path, None));
            assert_eq!(library.thumb_hash_for_path(&video_path), None);
            assert!(library.set_thumb_hash(&audio_path, Some("feedbeef".to_owned())));
            assert_eq!(library.thumb_hash_for_path(&audio_path), Some("feedbeef"));
            assert!(!library.set_thumb_hash(&missing, Some("x".to_owned())));
            assert_eq!(library.thumb_hash_for_path(&missing), None);
        }
    }

    #[test]
    fn indexes_refresh_after_library_and_analysis_changes() {
        {
            // Indexed sidebar prepare search caches refresh after mutations.
            let mut library = LibraryState::new();
            library.entries = vec![
                local_entry(
                    "Library/Dub/Alpha.flac",
                    "Alpha Dub",
                    "King Tubby",
                    "FLAC",
                    Some(200.0),
                ),
                local_entry(
                    "Library/Dub/Beta.wav",
                    "Beta Stepper",
                    "Scientist",
                    "WAV",
                    Some(300.0),
                ),
                local_entry("Library/Jungle/Gamma.flac", "Gamma Echo", "", "", None),
            ];
            library.folders = vec![PathBuf::from("Library")];
            let mut delta =
                crate::track_meta::ImportedTrack::new(PathBuf::from("Imported/Delta.wav"));
            delta.title = "Delta Dub".to_owned();
            delta.artist = "Augustus Pablo".to_owned();
            let mut nested = ImportedPlaylist::new("Nested");
            nested.tracks.push(delta.clone());
            let mut warmup = ImportedPlaylist::new("Warmup");
            warmup.tracks.push(delta);
            warmup.children.push(nested);
            library.virtual_crates = vec![VirtualCrate {
                id: "m3u:imported".to_owned(),
                name: "Imported Set".to_owned(),
                source: crate::track_meta::ImportSource::M3u,
                origin: None,
                playlists: vec![warmup],
            }];
            let mut cache = TrackAnalysisCache::new();
            insert_analysis(
                &mut cache,
                "Library/Jungle/Gamma.flac",
                Some(128.0),
                Some(MusicalKey::minor(6)),
            );
            if let Some(analysis) = cache.get_mut(Path::new("Library/Jungle/Gamma.flac")) {
                analysis.artist = Some("Mad Professor".to_owned());
            }

            assert!(library.create_custom_crate("Dub Weapons"));
            assert!(library.add_to_custom_crate("Dub Weapons", "Library/Dub/Alpha.flac".into()));
            assert!(library.add_to_custom_crate("Dub Weapons", "Imported/Delta.wav".into()));
            assert!(library.toggle_prepare(Path::new("Library/Dub/Alpha.flac")));
            assert!(library.toggle_prepare(Path::new("Imported/Delta.wav")));
            assert!(library.is_in_prepare(Path::new("Imported/Delta.wav")));
            assert!(!library.is_in_prepare(Path::new("Library/Dub/Beta.wav")));

            let custom = library.sidebar_custom_crates();
            assert_eq!(custom.len(), 1);
            assert_eq!(custom[0].label, "Dub Weapons");
            assert_eq!(custom[0].count, 2);

            let folders = library.sidebar_folder_items();
            assert_eq!(folders.len(), 1);
            assert_eq!(
                (folders[0].label.as_str(), folders[0].count),
                ("Library", 3)
            );
            assert!(folders[0].expandable && !folders[0].expanded);
            library
                .expanded_nodes
                .insert(LibrarySidebarSelection::Folder(PathBuf::from("Library")));
            let folders = library.sidebar_folder_items();
            assert_eq!(
                folders
                    .iter()
                    .map(|item| (item.label.as_str(), item.count, item.depth))
                    .collect::<Vec<_>>(),
                vec![("Library", 3, 0), ("Dub", 2, 1), ("Jungle", 1, 1)]
            );

            let imported = library.sidebar_imported_items();
            assert_eq!(imported.len(), 1);
            assert_eq!(
                (
                    imported[0].label.as_str(),
                    imported[0].count,
                    imported[0].expandable
                ),
                ("Imported Set", 2, true)
            );
            let root_selection = LibrarySidebarSelection::ImportedCrate {
                crate_id: "m3u:imported".to_owned(),
                playlist: Vec::new(),
            };
            library.expanded_nodes.insert(root_selection);
            let imported = library.sidebar_imported_items();
            assert_eq!(
                imported
                    .iter()
                    .map(|item| (item.label.as_str(), item.count, item.depth))
                    .collect::<Vec<_>>(),
                vec![("Imported Set", 2, 0), ("Warmup", 2, 1)]
            );
            library
                .expanded_nodes
                .insert(LibrarySidebarSelection::ImportedCrate {
                    crate_id: "m3u:imported".to_owned(),
                    playlist: vec![0],
                });
            assert_eq!(library.sidebar_imported_items().len(), 3);

            let no_deck = None::<PathBuf>;
            let deck_paths = [&no_deck, &no_deck];
            let mut view = LibraryViewCache::default();
            library.sort_column = LibrarySortColumn::Title;
            library.sort_direction = SortDirection::Asc;
            library.search_text = "mad professor".to_owned();
            library.rebuild_view_cache(
                &cache,
                CrateReference::default(),
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(
                view.rows,
                vec![LibraryRowId::Local(2)],
                "analysis artist fallback participates in search"
            );

            library.selection = LibrarySidebarSelection::CustomCrate("Dub Weapons".to_owned());
            library.search_text = "dub weapons".to_owned();
            library.rebuild_view_cache(
                &cache,
                CrateReference::default(),
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(
                view.rows,
                vec![
                    LibraryRowId::Local(0),
                    LibraryRowId::Virtual {
                        crate_id: "m3u:imported".to_owned(),
                        playlist: vec![0],
                        track: 0,
                    }
                ]
            );

            library.search_text.clear();
            library.selection = LibrarySidebarSelection::Prepare;
            library.rebuild_view_cache(
                &cache,
                CrateReference::default(),
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(
                view.rows,
                vec![
                    LibraryRowId::Local(0),
                    LibraryRowId::Virtual {
                        crate_id: "m3u:imported".to_owned(),
                        playlist: vec![0],
                        track: 0,
                    }
                ]
            );
            assert!(!library.toggle_prepare(Path::new("Library/Dub/Alpha.flac")));
            assert!(
                library.indexes.borrow().built,
                "prepare toggle keeps indexes"
            );
            assert!(!library.is_in_prepare(Path::new("Library/Dub/Alpha.flac")));
            assert_eq!(library.indexes.borrow().prepare_rows.len(), 1);
            assert!(library.add_to_custom_crate("Dub Weapons", "Library/Dub/Beta.wav".into()));
            assert_eq!(library.sidebar_custom_crates()[0].count, 3);

            // External persisted data and analysis-cache edits require the parent to invalidate.
            library.entries[2].artist = Some("New Artist".to_owned());
            library.search_text = "new artist".to_owned();
            library.selection = LibrarySidebarSelection::AllTracks;
            library.invalidate_indexes();
            library.rebuild_view_cache(
                &cache,
                CrateReference::default(),
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(view.rows, vec![LibraryRowId::Local(2)]);
            let version_before = view.version;
            library.rebuild_view_cache(
                &cache,
                CrateReference::default(),
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(view.rows, vec![LibraryRowId::Local(2)]);
            assert_eq!(view.version, version_before.wrapping_add(1));
        }
        {
            // External analysis and library invalidation refreshes filters and sidebar.
            let mut library = LibraryState::new();
            library.entries = vec![local_entry(
                "Music/one.flac",
                "One",
                "Artist",
                "FLAC",
                Some(180.0),
            )];
            library.folders = vec![PathBuf::from("Music")];
            let mut cache = TrackAnalysisCache::new();
            insert_analysis(
                &mut cache,
                "Music/one.flac",
                Some(140.0),
                Some(MusicalKey::minor(9)),
            );
            let no_deck = None::<PathBuf>;
            let deck_paths = [&no_deck, &no_deck];
            let mut view = LibraryViewCache::default();
            library.key_match_only = false;
            library.bpm_window_pct = Some(6.0);
            library.rebuild_view_cache(
                &cache,
                CrateReference {
                    key: Some(MusicalKey::minor(9)),
                    bpm: Some(140.0),
                },
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(view.rows, vec![LibraryRowId::Local(0)]);
            insert_analysis(
                &mut cache,
                "Music/one.flac",
                Some(100.0),
                Some(MusicalKey::minor(9)),
            );
            library.invalidate_analysis();
            assert!(
                library.indexes.borrow().built,
                "analysis invalidation keeps search and folder indexes"
            );
            assert_eq!(library.sidebar_folder_items()[0].count, 1);
            library.rebuild_view_cache(
                &cache,
                CrateReference {
                    key: Some(MusicalKey::minor(9)),
                    bpm: Some(140.0),
                },
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert!(
                view.rows.is_empty(),
                "stale BPM snapshot must be invalidated"
            );
            library.bpm_window_pct = None;
            library.entries.push(local_entry(
                "Music/two.wav",
                "Two",
                "Artist",
                "WAV",
                Some(120.0),
            ));
            library.invalidate_indexes();
            assert_eq!(library.sidebar_folder_items()[0].count, 2);
            library.rebuild_view_cache(
                &cache,
                CrateReference::default(),
                deck_paths,
                KeyNotation::Standard,
                &mut view,
            );
            assert_eq!(view.rows.len(), 2);
        }
    }

    #[test]
    fn removals_and_moves_keep_the_library_consistent() {
        {
            // Crate mutations invalidate indexes and preserve shared tracks.
            let mut library = LibraryState::new();
            library.entries = vec![
                local_entry("Music/one.wav", "One", "Artist", "WAV", Some(120.0)),
                local_entry("Music/two.wav", "Two", "Artist", "WAV", Some(180.0)),
            ];
            library.folders = vec![PathBuf::from("Music")];
            assert!(library.create_custom_crate("Dub"));
            assert!(library.create_custom_crate("Jungle"));
            let one = PathBuf::from("Music/one.wav");
            let two = PathBuf::from("Music/two.wav");
            assert!(library.add_tracks_to_crate("dub", vec![one.clone(), two.clone()]));
            assert!(library.prepare.is_empty());
            assert!(library.toggle_prepare(&one));
            assert!(!library.indexes.borrow().built);

            // Add skips duplicates and empty paths; removing a membership keeps the shared track.
            assert!(!library.add_tracks_to_crate("Dub", vec![one.clone(), PathBuf::new()]));
            assert!(!library.add_tracks_to_crate("Missing", vec![two.clone()]));
            assert!(library.remove_tracks_from_crate("DUB", vec![two.clone()]));
            assert_eq!(library.custom_crates[0].tracks, vec![one.clone()]);
            assert!(!library.remove_tracks_from_crate("Dub", vec![two]));
            assert_eq!(library.entries.len(), 2);
            assert_eq!(library.prepare, vec![one.clone()]);
            assert!(!library.indexes.borrow().built);

            // Rename validates uniqueness, updates the active selection and refreshes the sidebar.
            library.selection = LibrarySidebarSelection::CustomCrate("Dub".to_owned());
            assert!(!library.rename_custom_crate("Dub", "  "));
            assert!(!library.rename_custom_crate("Dub", "jungle"));
            assert!(!library.rename_custom_crate("Dub", "Dub"));
            assert!(!library.rename_custom_crate("Missing", "Other"));
            assert!(library.rename_custom_crate("Dub", "  Peak Time  "));
            assert_eq!(library.custom_crates[0].name, "Peak Time");
            assert_eq!(library.custom_crates[0].tracks, vec![one.clone()]);
            assert_eq!(
                library.selection,
                LibrarySidebarSelection::CustomCrate("Peak Time".to_owned())
            );
            assert_eq!(
                library
                    .sidebar_custom_crates()
                    .into_iter()
                    .map(|item| item.label)
                    .collect::<Vec<_>>(),
                vec!["Peak Time".to_owned(), "Jungle".to_owned()]
            );

            // Delete only drops the crate and falls back to All Tracks when it was selected.
            assert!(library.delete_custom_crate("peak time"));
            assert_eq!(library.selection, LibrarySidebarSelection::AllTracks);
            assert_eq!(library.entries.len(), 2);
            assert_eq!(library.folders, vec![PathBuf::from("Music")]);
            assert_eq!(library.prepare, vec![one]);
            assert_eq!(library.custom_crates.len(), 1);
            assert_eq!(library.custom_crates[0].name, "Jungle");
            assert!(!library.delete_custom_crate("Peak Time"));
            assert!(!library.indexes.borrow().built);
        }
        {
            // Remove folder prunes tracks crates prepare and selection.
            let mut library = LibraryState::new();
            let dub_one = PathBuf::from("Library/Dub/one.flac");
            let dubstep_two = PathBuf::from("Library/Dubstep/two.wav");
            let other_three = PathBuf::from("Other/three.wav");
            library.entries = vec![
                local_entry("Library/Dub/one.flac", "One", "Artist", "FLAC", None),
                local_entry("Library/Dubstep/two.wav", "Two", "Artist", "WAV", None),
                local_entry("Other/three.wav", "Three", "Artist", "WAV", None),
            ];
            library.folders = vec![PathBuf::from("Library"), PathBuf::from("Other")];
            library.create_custom_crate("Set");
            library.add_tracks_to_crate("Set", vec![dub_one.clone(), other_three.clone()]);
            library.toggle_prepare(&dub_one);
            library.toggle_prepare(&other_three);
            let nested = PathBuf::from("Library/Dub");
            library.selection = LibrarySidebarSelection::Folder(nested.clone());
            library
                .expanded_nodes
                .insert(LibrarySidebarSelection::Folder(nested.clone()));
            assert_eq!(library.sidebar_folder_items().len(), 2);

            // Removing a nested subfolder excludes it under the root and prunes only its tracks.
            assert!(library.remove_folder(&nested));
            assert_eq!(library.folders.len(), 2);
            assert_eq!(library.entries.len(), 2);
            assert!(library.entries.iter().all(|e| e.path != dub_one));
            assert_eq!(library.custom_crates[0].tracks, vec![other_three.clone()]);
            assert_eq!(library.prepare, vec![other_three.clone()]);
            assert_eq!(library.selection, LibrarySidebarSelection::AllTracks);
            assert!(library.expanded_nodes.is_empty());
            assert!(!library.indexes.borrow().built);

            let json = serde_json::to_vec(&library).unwrap();
            let mut library: LibraryState = serde_json::from_slice(&json).unwrap();
            let root = Path::new("Library");
            assert!(!library.folder_includes(root, &nested));
            assert!(library.folder_includes(root, &dubstep_two));
            assert!(!library.remove_folder(&nested));
            library.restore_folder(&nested);
            assert!(library.folder_includes(root, &nested));

            // Removing both roots prunes every track rooted under them.
            assert!(library.remove_folder(root));
            assert_eq!(library.entries.len(), 1);
            assert!(library.remove_folder(&PathBuf::from("Other")));
            assert!(library.folders.is_empty());
            assert!(library.entries.is_empty());
            assert!(library.custom_crates[0].tracks.is_empty());
            assert!(library.prepare.is_empty());
            assert!(!library.remove_folder(&PathBuf::from("Other")));

            // Queue FIFO reorder/remove/clear and full reset.
            let a = PathBuf::from("A.wav");
            let b = PathBuf::from("B.wav");
            let c = PathBuf::from("C.wav");
            library.toggle_prepare(&a);
            library.toggle_prepare(&b);
            library.toggle_prepare(&c);
            assert!(library.move_prepare(2, -1));
            assert_eq!(library.prepare, vec![a.clone(), c.clone(), b.clone()]);
            assert!(library.remove_prepare_at(1));
            assert_eq!(library.prepare, vec![a, b]);
            assert!(library.clear_prepare());
            assert!(library.prepare.is_empty());
            assert!(!library.clear_prepare());

            library.folders.push(PathBuf::from("Music"));
            library.reset();
            assert!(library.folders.is_empty());
            assert!(library.custom_crates.is_empty());
            assert!(library.prepare.is_empty());
        }
        {
            // Missing files are runtime only and follow moved tracks.
            let mut library = LibraryState::new();
            let old = PathBuf::from("Music/old.wav");
            let new = PathBuf::from("Moved/old.wav");
            let other = PathBuf::from("Music/other.wav");
            library.entries = vec![
                local_entry("Music/old.wav", "Old", "A", "WAV", Some(10.0)),
                local_entry("Music/other.wav", "Other", "B", "WAV", None),
            ];
            library.folders = vec![PathBuf::from("Music")];
            library.custom_crates.push(CustomCrate {
                name: "Set".into(),
                tracks: vec![old.clone(), other.clone()],
            });
            library.prepare = vec![old.clone()];
            library.mark_played(&old);

            let revision = library.data_revision;
            assert!(library.set_missing_files(std::slice::from_ref(&old)));
            assert!(library.data_revision != revision);
            let clone = library.clone();
            assert!(clone.is_file_missing(&old));
            assert!(!library.set_missing_files(std::slice::from_ref(&old)));
            assert!(!library.is_file_missing(&other));

            let moves = [TrackMove {
                old: old.clone(),
                new: new.clone(),
                fingerprint: FileFingerprint {
                    size: 10,
                    modified_unix_ms: Some(1),
                },
            }];
            library.move_tracks(&moves);
            assert!(!library.is_file_missing(&old));
            assert!(!library.is_file_missing(&new));
            assert!(library.is_played(&new));
            assert!(!library.is_played(&old));
            assert_eq!(library.prepare, vec![new.clone()]);
            assert_eq!(library.custom_crates[0].tracks, vec![new.clone(), other]);
            assert_eq!(library.entries[0].path, new);
            library.move_tracks(&moves);
            assert_eq!(library.entries[0].path, new);

            let json = serde_json::to_vec(&library).unwrap();
            assert!(!String::from_utf8(json).unwrap().contains("missing_files"));
            assert!(library.set_missing_files(std::slice::from_ref(&new)));
            library.reset();
            assert!(library.missing_files.is_empty());
        }
    }
}
