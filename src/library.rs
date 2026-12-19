//! Unified Library engine: merged local collection, prepare list, user custom crates,
//! imported crate trees and scanned folders.
//!
//! All query paths here are pure in-memory operations against the shared
//! [`TrackAnalysisCache`]. Runtime-only UI state (selection, sort, search, expansion and the
//! played set) is skipped by serde and never leaks into `crate.json`.

use crate::crate_list::{CrateEntry, CrateList, CrateReference, MediaKind, VirtualCrate};
use crate::track_meta::{
    AnalysisSource, BeatGrid, HarmonicMatch, ImportedPlaylist, KeyNotation, LibraryRowId,
    LibraryRowView, LibrarySidebarItem, LibrarySidebarSelection, LibrarySortColumn,
    LibraryTrackStatus, LibraryViewCache, MusicalKey, SortDirection, TrackAnalysis,
    TrackAnalysisCache, bpm_matches_window, path_cache_key,
};
use serde::{Deserialize, Serialize};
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

/// Complete Unified Library state. Persisted fields round-trip through schema v4; runtime-only
/// fields always start fresh after a load.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LibraryState {
    /// Unified, deduplicated local tracks across every folder and legacy crate.
    #[serde(default)]
    pub entries: Vec<CrateEntry>,
    /// Scanned local root folders.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    /// Imported Rekordbox/Serato/M3U trees.
    #[serde(default)]
    pub virtual_crates: Vec<VirtualCrate>,
    /// Persisted prepare list.
    #[serde(default)]
    pub prepare: Vec<PathBuf>,
    /// User-created crates, persisted in creation order.
    #[serde(default)]
    pub custom_crates: Vec<CustomCrate>,
    /// Runtime-only normalized `path_cache_key` set of tracks played this session.
    #[serde(skip)]
    pub played_tracks: HashSet<String>,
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
}

impl LibraryState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Merges two legacy deck crates into one Unified Library, deduplicating entries by
    /// normalized path, folders by normalized path and imported crates by stable id while
    /// preserving first-seen order.
    pub fn from_legacy_crates(a: &CrateList, b: &CrateList) -> Self {
        let mut entries = Vec::new();
        let mut entry_keys = HashSet::new();
        let mut folders = Vec::new();
        let mut folder_keys = HashSet::new();
        let mut virtual_crates = Vec::new();
        let mut crate_ids = HashSet::new();
        for list in [a, b] {
            for entry in &list.entries {
                if entry_keys.insert(path_cache_key(&entry.path)) {
                    entries.push(entry.clone());
                }
            }
            for folder in &list.folders {
                if folder_keys.insert(path_cache_key(folder)) {
                    folders.push(folder.clone());
                }
            }
            for virtual_crate in &list.virtual_crates {
                if crate_ids.insert(virtual_crate.id.clone()) {
                    virtual_crates.push(virtual_crate.clone());
                }
            }
        }
        Self {
            entries,
            folders,
            virtual_crates,
            ..Self::default()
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
        let custom = &mut self.custom_crates[index];
        if custom
            .tracks
            .iter()
            .any(|track| path_cache_key(track) == key)
        {
            return false;
        }
        custom.tracks.push(path);
        true
    }

    /// Toggles `path` in the prepare list and returns whether it is now prepared.
    pub fn toggle_prepare(&mut self, path: &Path) -> bool {
        if path.as_os_str().is_empty() {
            return false;
        }
        let key = path_cache_key(path);
        if let Some(position) = self
            .prepare
            .iter()
            .position(|prepared| path_cache_key(prepared) == key)
        {
            self.prepare.remove(position);
            false
        } else {
            self.prepare.push(path.to_path_buf());
            true
        }
    }

    pub fn is_in_prepare(&self, path: &Path) -> bool {
        if path.as_os_str().is_empty() {
            return false;
        }
        self.is_in_prepare_key(&path_cache_key(path))
    }

    fn is_in_prepare_key(&self, path_key: &str) -> bool {
        self.prepare
            .iter()
            .any(|prepared| path_cache_key(prepared) == path_key)
    }

    pub fn mark_played(&mut self, path: &Path) {
        if !path.as_os_str().is_empty() {
            self.played_tracks.insert(path_cache_key(path));
        }
    }

    pub fn is_played(&self, path: &Path) -> bool {
        !path.as_os_str().is_empty() && self.played_tracks.contains(&path_cache_key(path))
    }

    /// Sets the cached thumbnail hash for the local entry matching `path` (normalized with
    /// `path_cache_key`). Returns true only when an entry matched and its hash changed.
    /// Pure in-memory: no filesystem access.
    pub fn set_thumb_hash(&mut self, path: &Path, thumb_hash: Option<String>) -> bool {
        let key = path_cache_key(path);
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| path_cache_key(&entry.path) == key)
        else {
            return false;
        };
        if entry.thumb_hash == thumb_hash {
            return false;
        }
        entry.thumb_hash = thumb_hash;
        true
    }

    /// Returns the stored thumbnail hash for the local entry matching `path` (normalized with
    /// `path_cache_key`), or `None` when the entry is missing or has no hash.
    /// Pure in-memory: no filesystem access.
    pub fn thumb_hash_for_path(&self, path: &Path) -> Option<&str> {
        let key = path_cache_key(path);
        self.entries
            .iter()
            .find(|entry| path_cache_key(&entry.path) == key)
            .and_then(|entry| entry.thumb_hash.as_deref())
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
        let deck_keys = [
            deck_paths[0].as_ref().map(|path| path_cache_key(path)),
            deck_paths[1].as_ref().map(|path| path_cache_key(path)),
        ];
        let needle = self.search_text.trim().to_lowercase();
        let matching_crate_paths = self
            .custom_crates
            .iter()
            .filter(|c| !needle.is_empty() && c.name.to_lowercase().contains(&needle))
            .flat_map(|c| c.tracks.iter().map(|path| path_cache_key(path)))
            .collect();
        let context = ViewContext {
            analysis_cache,
            reference,
            deck_keys,
            needle,
            matching_crate_paths,
            key_match_only: self.key_match_only,
            bpm_window_pct: self.bpm_window_pct,
            played: &self.played_tracks,
        };

        let mut ids = Vec::new();
        match &self.selection {
            LibrarySidebarSelection::AllTracks => {
                ids.extend((0..self.entries.len()).map(LibraryRowId::Local));
            }
            LibrarySidebarSelection::Prepare => self.collect_path_rows(&self.prepare, &mut ids),
            LibrarySidebarSelection::CustomCrate(name) => {
                if let Some(index) = self.custom_crate_index(name) {
                    self.collect_path_rows(&self.custom_crates[index].tracks, &mut ids);
                }
            }
            LibrarySidebarSelection::ImportedCrate { crate_id, playlist } => {
                self.collect_imported_selection_rows(crate_id, playlist, &mut ids);
            }
            LibrarySidebarSelection::Folder(folder) => {
                for (index, entry) in self.entries.iter().enumerate() {
                    if entry.path.starts_with(folder) {
                        ids.push(LibraryRowId::Local(index));
                    }
                }
            }
        }

        let total_tracks = ids.len();
        let mut candidates = Vec::new();
        for (order, id) in ids.into_iter().enumerate() {
            let candidate = match &id {
                LibraryRowId::Local(index) => self.local_candidate(*index, order, &context),
                LibraryRowId::Virtual {
                    crate_id,
                    playlist,
                    track,
                } => self.virtual_candidate(crate_id, playlist, *track, order, &context),
            };
            if let Some(candidate) = candidate {
                candidates.push(candidate);
            }
        }
        candidates.sort_by(|left, right| {
            compare_candidates(left, right, self.sort_column, self.sort_direction)
        });

        cache.rows = candidates
            .into_iter()
            .map(|candidate| candidate.id)
            .collect();
        cache.total_tracks = total_tracks;
        cache.version = cache.version.wrapping_add(1);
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
                    missing: false,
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
        if self.custom_crates.is_empty() {
            return Vec::new();
        }
        let local_by_key = self.local_entry_index_by_key();
        let mut virtual_keys: Option<HashSet<String>> = None;
        let mut items = Vec::with_capacity(self.custom_crates.len());
        for custom in &self.custom_crates {
            let mut seen = HashSet::new();
            let mut count = 0;
            for path in &custom.tracks {
                let key = path_cache_key(path);
                if !seen.insert(key.clone()) {
                    continue;
                }
                if local_by_key.contains_key(&key) {
                    count += 1;
                } else {
                    let keys = virtual_keys.get_or_insert_with(|| self.virtual_path_keys());
                    if keys.contains(&key) {
                        count += 1;
                    }
                }
            }
            items.push(LibrarySidebarItem {
                selection: LibrarySidebarSelection::CustomCrate(custom.name.clone()),
                label: custom.name.clone(),
                count,
                depth: 0,
                expandable: false,
                expanded: false,
            });
        }
        items
    }

    pub fn sidebar_imported_items(&self) -> Vec<LibrarySidebarItem> {
        let mut crates = self.virtual_crates.iter().collect::<Vec<_>>();
        crates.sort_by_key(|virtual_crate| {
            (virtual_crate.name.to_lowercase(), virtual_crate.id.clone())
        });
        let mut items = Vec::new();
        for virtual_crate in crates {
            let root_selection = LibrarySidebarSelection::ImportedCrate {
                crate_id: virtual_crate.id.clone(),
                playlist: Vec::new(),
            };
            let expandable = !virtual_crate.playlists.is_empty();
            let expanded = expandable && self.expanded_nodes.contains(&root_selection);
            items.push(LibrarySidebarItem {
                selection: root_selection,
                label: virtual_crate.name.clone(),
                count: virtual_crate
                    .playlists
                    .iter()
                    .map(ImportedPlaylist::track_count)
                    .sum(),
                depth: 0,
                expandable,
                expanded,
            });
            if expanded {
                for (index, playlist) in virtual_crate.playlists.iter().enumerate() {
                    let mut path = vec![index];
                    push_imported_sidebar_items(
                        &mut items,
                        &self.expanded_nodes,
                        &virtual_crate.id,
                        playlist,
                        &mut path,
                        1,
                    );
                }
            }
        }
        items
    }

    pub fn sidebar_folder_items(&self) -> Vec<LibrarySidebarItem> {
        let mut items = Vec::new();
        for root in self.folder_roots() {
            let counts = self.folder_tree_counts(&root);
            push_folder_sidebar_items(&mut items, &self.expanded_nodes, &counts, &root, 0);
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

    fn local_entry_index_by_key(&self) -> HashMap<String, usize> {
        self.entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (path_cache_key(&entry.path), index))
            .collect()
    }

    fn collect_path_rows(&self, paths: &[PathBuf], out: &mut Vec<LibraryRowId>) {
        let local_by_key = self.local_entry_index_by_key();
        let mut seen = HashSet::new();
        for path in paths {
            let key = path_cache_key(path);
            if !seen.insert(key.clone()) {
                continue;
            }
            if let Some(&index) = local_by_key.get(&key) {
                out.push(LibraryRowId::Local(index));
            } else if let Some(id) = self.find_virtual_track_by_key(&key) {
                out.push(id);
            }
        }
    }

    fn collect_imported_selection_rows(
        &self,
        crate_id: &str,
        playlist_path: &[usize],
        out: &mut Vec<LibraryRowId>,
    ) {
        let Some(virtual_crate) = self
            .virtual_crates
            .iter()
            .find(|virtual_crate| virtual_crate.id == crate_id)
        else {
            return;
        };
        if playlist_path.is_empty() {
            for (index, playlist) in virtual_crate.playlists.iter().enumerate() {
                let mut path = vec![index];
                collect_playlist_rows(&virtual_crate.id, playlist, &mut path, out);
            }
            return;
        }
        let Some(playlist) = virtual_playlist_ref(virtual_crate, playlist_path) else {
            return;
        };
        let mut path = playlist_path.to_vec();
        collect_playlist_rows(&virtual_crate.id, playlist, &mut path, out);
    }

    fn find_virtual_track_by_key(&self, path_key: &str) -> Option<LibraryRowId> {
        for virtual_crate in &self.virtual_crates {
            let mut path = Vec::new();
            if let Some(id) = find_virtual_track_in_playlists(
                &virtual_crate.id,
                &virtual_crate.playlists,
                path_key,
                &mut path,
            ) {
                return Some(id);
            }
        }
        None
    }

    fn virtual_path_keys(&self) -> HashSet<String> {
        let mut keys = HashSet::new();
        for virtual_crate in &self.virtual_crates {
            collect_playlist_path_keys(&virtual_crate.playlists, &mut keys);
        }
        keys
    }

    fn local_candidate(
        &self,
        index: usize,
        order: usize,
        context: &ViewContext<'_>,
    ) -> Option<TrackCandidate> {
        let entry = self.entries.get(index)?;
        let analysis = context.analysis_cache.get(&entry.path);
        let title = display_title(&entry.title, &entry.path);
        let artist = effective_artist(
            entry.artist.as_deref(),
            analysis.and_then(|analysis| analysis.artist.as_deref()),
        );
        let format = effective_format(&entry.format, &entry.path);
        let bpm = analysis.and_then(TrackAnalysis::effective_bpm);
        let key = analysis.and_then(|analysis| analysis.key);
        if !candidate_matches(context, &title, &artist, &entry.path, &format, bpm, key) {
            return None;
        }
        let path_key = path_cache_key(&entry.path);
        let status = track_status_for(&context.deck_keys, context.played, &path_key, false);
        Some(TrackCandidate {
            order,
            id: LibraryRowId::Local(index),
            title_sort: sort_text_key(&title),
            artist_sort: sort_text_key(&artist),
            bpm,
            key,
            duration: entry.duration,
            status,
        })
    }

    fn virtual_candidate(
        &self,
        crate_id: &str,
        playlist_path: &[usize],
        track_index: usize,
        order: usize,
        context: &ViewContext<'_>,
    ) -> Option<TrackCandidate> {
        let virtual_crate = self
            .virtual_crates
            .iter()
            .find(|virtual_crate| virtual_crate.id == crate_id)?;
        let playlist = virtual_playlist_ref(virtual_crate, playlist_path)?;
        let track = playlist.tracks.get(track_index)?;
        let analysis = context
            .analysis_cache
            .get(&track.path)
            .or(Some(&track.analysis));
        let title = display_title(&track.title, &track.path);
        let artist = effective_artist(
            Some(track.artist.as_str()),
            analysis.and_then(|analysis| analysis.artist.as_deref()),
        );
        let format = format_from_path(&track.path);
        let bpm = analysis.and_then(TrackAnalysis::effective_bpm);
        let key = analysis.and_then(|analysis| analysis.key);
        if !candidate_matches(context, &title, &artist, &track.path, &format, bpm, key) {
            return None;
        }
        let path_key = path_cache_key(&track.path);
        let status = track_status_for(&context.deck_keys, context.played, &path_key, track.missing);
        Some(TrackCandidate {
            order,
            id: LibraryRowId::Virtual {
                crate_id: crate_id.to_owned(),
                playlist: playlist_path.to_vec(),
                track: track_index,
            },
            title_sort: sort_text_key(&title),
            artist_sort: sort_text_key(&artist),
            bpm,
            key,
            duration: track.duration,
            status,
        })
    }

    fn folder_roots(&self) -> Vec<PathBuf> {
        let mut roots = self.folders.clone();
        roots.retain(|path| !path.as_os_str().is_empty());
        roots.sort_by_key(|path| (path.to_string_lossy().to_ascii_lowercase(), path.clone()));
        roots.dedup();
        let mut kept: Vec<PathBuf> = Vec::new();
        for root in roots {
            if kept
                .iter()
                .any(|parent| root == *parent || root.starts_with(parent))
            {
                continue;
            }
            kept.push(root);
        }
        kept
    }

    fn folder_tree_counts(&self, root: &Path) -> BTreeMap<PathBuf, usize> {
        let mut counts = BTreeMap::new();
        counts.insert(root.to_path_buf(), 0);
        for entry in &self.entries {
            if !entry.path.starts_with(root) {
                continue;
            }
            *counts.entry(root.to_path_buf()).or_insert(0) += 1;
            if let Some(parent) = entry.path.parent()
                && let Ok(relative) = parent.strip_prefix(root)
            {
                let mut current = root.to_path_buf();
                for component in relative.components() {
                    current.push(component.as_os_str());
                    *counts.entry(current.clone()).or_insert(0) += 1;
                }
            }
        }
        counts
    }
}

struct ViewContext<'a> {
    analysis_cache: &'a TrackAnalysisCache,
    reference: CrateReference,
    deck_keys: [Option<String>; 2],
    needle: String,
    matching_crate_paths: HashSet<String>,
    key_match_only: bool,
    bpm_window_pct: Option<f64>,
    played: &'a HashSet<String>,
}

struct TrackCandidate {
    order: usize,
    id: LibraryRowId,
    title_sort: Option<String>,
    artist_sort: Option<String>,
    bpm: Option<f64>,
    key: Option<MusicalKey>,
    duration: Option<f64>,
    status: LibraryTrackStatus,
}

fn compare_candidates(
    left: &TrackCandidate,
    right: &TrackCandidate,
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
    let ordering = match column {
        LibrarySortColumn::Default => Ordering::Equal,
        LibrarySortColumn::Status => compare_option_known_first(
            status_rank(left.status),
            status_rank(right.status),
            descending,
            |left, right| left.cmp(&right),
        ),
        LibrarySortColumn::Title => compare_option_known_first(
            left.title_sort.as_deref(),
            right.title_sort.as_deref(),
            descending,
            |left, right| left.cmp(right),
        ),
        LibrarySortColumn::Artist => compare_option_known_first(
            left.artist_sort.as_deref(),
            right.artist_sort.as_deref(),
            descending,
            |left, right| left.cmp(right),
        ),
        LibrarySortColumn::Bpm => {
            compare_option_known_first(left.bpm, right.bpm, descending, |left, right| {
                left.total_cmp(&right)
            })
        }
        LibrarySortColumn::Key => {
            compare_option_known_first(left.key, right.key, descending, |left, right| {
                key_sort_key(left).cmp(&key_sort_key(right))
            })
        }
        LibrarySortColumn::Time => {
            compare_option_known_first(left.duration, right.duration, descending, |left, right| {
                left.total_cmp(&right)
            })
        }
    };
    ordering.then_with(|| left.order.cmp(&right.order))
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

fn candidate_matches(
    context: &ViewContext<'_>,
    title: &str,
    artist: &str,
    path: &Path,
    format: &str,
    bpm: Option<f64>,
    key: Option<MusicalKey>,
) -> bool {
    if !context.needle.is_empty() {
        let path_text = path.to_string_lossy();
        let fields = [title, artist, path_text.as_ref(), format];
        if !fields
            .iter()
            .any(|field| field.to_lowercase().contains(&context.needle))
            && (context.matching_crate_paths.is_empty()
                || !context.matching_crate_paths.contains(&path_cache_key(path)))
        {
            return false;
        }
    }
    if context.key_match_only {
        let Some(reference_key) = context.reference.key else {
            return false;
        };
        if !key.is_some_and(|key| key.harmonic_match(reference_key).is_compatible()) {
            return false;
        }
    }
    if let Some(window_pct) = context.bpm_window_pct {
        let Some(reference_bpm) = context.reference.bpm else {
            return false;
        };
        if !bpm.is_some_and(|bpm| bpm_matches_window(bpm, reference_bpm, window_pct)) {
            return false;
        }
    }
    true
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

fn sort_text_key(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_lowercase())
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

fn collect_playlist_rows(
    crate_id: &str,
    playlist: &ImportedPlaylist,
    playlist_path: &mut Vec<usize>,
    out: &mut Vec<LibraryRowId>,
) {
    for track_index in 0..playlist.tracks.len() {
        out.push(LibraryRowId::Virtual {
            crate_id: crate_id.to_owned(),
            playlist: playlist_path.clone(),
            track: track_index,
        });
    }
    for (child_index, child) in playlist.children.iter().enumerate() {
        playlist_path.push(child_index);
        collect_playlist_rows(crate_id, child, playlist_path, out);
        playlist_path.pop();
    }
}

fn find_virtual_track_in_playlists(
    crate_id: &str,
    playlists: &[ImportedPlaylist],
    path_key: &str,
    playlist_path: &mut Vec<usize>,
) -> Option<LibraryRowId> {
    for (playlist_index, playlist) in playlists.iter().enumerate() {
        playlist_path.push(playlist_index);
        for (track_index, track) in playlist.tracks.iter().enumerate() {
            if path_cache_key(&track.path) == path_key {
                let id = LibraryRowId::Virtual {
                    crate_id: crate_id.to_owned(),
                    playlist: playlist_path.clone(),
                    track: track_index,
                };
                playlist_path.pop();
                return Some(id);
            }
        }
        if let Some(id) =
            find_virtual_track_in_playlists(crate_id, &playlist.children, path_key, playlist_path)
        {
            playlist_path.pop();
            return Some(id);
        }
        playlist_path.pop();
    }
    None
}

fn collect_playlist_path_keys(playlists: &[ImportedPlaylist], keys: &mut HashSet<String>) {
    for playlist in playlists {
        for track in &playlist.tracks {
            keys.insert(path_cache_key(&track.path));
        }
        collect_playlist_path_keys(&playlist.children, keys);
    }
}

fn push_imported_sidebar_items(
    items: &mut Vec<LibrarySidebarItem>,
    expanded_nodes: &HashSet<LibrarySidebarSelection>,
    crate_id: &str,
    playlist: &ImportedPlaylist,
    playlist_path: &mut Vec<usize>,
    depth: usize,
) {
    let selection = LibrarySidebarSelection::ImportedCrate {
        crate_id: crate_id.to_owned(),
        playlist: playlist_path.clone(),
    };
    let expandable = !playlist.children.is_empty();
    let expanded = expandable && expanded_nodes.contains(&selection);
    items.push(LibrarySidebarItem {
        selection,
        label: playlist.name.clone(),
        count: playlist.track_count(),
        depth,
        expandable,
        expanded,
    });
    if expanded {
        for (index, child) in playlist.children.iter().enumerate() {
            playlist_path.push(index);
            push_imported_sidebar_items(
                items,
                expanded_nodes,
                crate_id,
                child,
                playlist_path,
                depth + 1,
            );
            playlist_path.pop();
        }
    }
}

fn push_folder_sidebar_items(
    items: &mut Vec<LibrarySidebarItem>,
    expanded_nodes: &HashSet<LibrarySidebarSelection>,
    counts: &BTreeMap<PathBuf, usize>,
    folder: &Path,
    depth: usize,
) {
    let selection = LibrarySidebarSelection::Folder(folder.to_path_buf());
    let mut children = counts
        .keys()
        .filter(|path| path.as_path() != folder && path.parent() == Some(folder))
        .cloned()
        .collect::<Vec<_>>();
    children.sort_by_key(|path| (folder_label(path).to_ascii_lowercase(), path.clone()));
    let expandable = !children.is_empty();
    let expanded = expandable && expanded_nodes.contains(&selection);
    items.push(LibrarySidebarItem {
        selection,
        label: folder_label(folder),
        count: counts.get(folder).copied().unwrap_or(0),
        depth,
        expandable,
        expanded,
    });
    if expanded {
        for child in children {
            push_folder_sidebar_items(items, expanded_nodes, counts, &child, depth + 1);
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
    use crate::crate_list::{CRATE_SCHEMA_VERSION_V4, load_library_v4, save_library_v4};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "slktr-library-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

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
    fn schema_v3_migrates_to_v4_and_omits_runtime_state() {
        let dir = temp_dir("v3-to-v4");
        let alpha = dir.join("alpha.wav");
        let beta = dir.join("beta.flac");
        let gamma = dir.join("gamma.mp3");
        let folder_a = dir.join("music-a");
        let folder_b = dir.join("music-b");

        let mut legacy_cache = TrackAnalysisCache::new();
        let mut cached = TrackAnalysis::default();
        cached.set_bpm(140.0, 0.9);
        cached.set_key(MusicalKey::minor(9), 0.8);
        legacy_cache.insert_analysis(alpha.clone(), cached);

        let legacy = serde_json::json!({
            "schema_version": 3,
            "decks": {
                "a": {
                    "entries": [
                        {
                            "path": alpha,
                            "title": "Alpha",
                            "artist": "King Tubby",
                            "format": "WAV",
                            "duration": 200.0
                        },
                        {"path": beta, "title": "Beta", "format": "FLAC"}
                    ],
                    "folders": [folder_a],
                    "selected": 1,
                    "loaded": 0,
                    "auto_next": true,
                    "virtual_crates": [{
                        "id": "m3u:set",
                        "name": "Imported Set",
                        "playlists": [{
                            "name": "Set",
                            "tracks": [{"path": gamma, "title": "Gamma"}]
                        }]
                    }]
                },
                "b": {
                    "entries": [
                        {"path": alpha, "title": "Alpha Duplicate", "format": "WAV"},
                        {"path": gamma, "title": "Gamma", "format": "MP3"}
                    ],
                    "folders": [folder_a, folder_b],
                    "selected": 1,
                    "loaded": null,
                    "auto_next": false,
                    "virtual_crates": [{
                        "id": "m3u:set",
                        "name": "Duplicate Import",
                        "playlists": []
                    }]
                }
            },
            "analysis": serde_json::to_value(&legacy_cache).unwrap()
        });
        let legacy_path = dir.join("legacy-v3.json");
        std::fs::write(&legacy_path, legacy.to_string()).unwrap();

        let (mut library, a, b, cache) = load_library_v4(&legacy_path).unwrap().unwrap();
        assert_eq!(
            library
                .entries
                .iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>(),
            vec![alpha.clone(), beta.clone(), gamma.clone()],
            "legacy decks merge without duplicating Alpha"
        );
        assert_eq!(library.entries[0].artist.as_deref(), Some("King Tubby"));
        assert_eq!(library.folders, vec![folder_a.clone(), folder_b.clone()]);
        assert_eq!(library.virtual_crates.len(), 1);
        assert_eq!(library.virtual_crates[0].name, "Imported Set");
        assert_eq!(a.selected, 1);
        assert_eq!(a.loaded, Some(0));
        assert!(a.auto_next);
        assert_eq!(b.selected, 1);
        assert_eq!(b.loaded, None);
        assert_eq!(b.entries.len(), 2);
        assert_eq!(b.folders, vec![folder_a.clone(), folder_b.clone()]);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(&alpha).unwrap().bpm, Some(140.0));

        assert!(library.create_custom_crate("Peak Time"));
        assert!(!library.create_custom_crate("peak time"));
        let peak = dir.join("peak.wav");
        assert!(library.add_to_custom_crate("Peak Time", peak.clone()));
        assert!(!library.add_to_custom_crate("Peak Time", peak.clone()));
        assert!(library.toggle_prepare(&beta));
        library.selection = LibrarySidebarSelection::Prepare;
        library.sort_column = LibrarySortColumn::Bpm;
        library.sort_direction = SortDirection::Desc;
        library.search_text = "dub".to_owned();
        library.key_match_only = true;
        library.bpm_window_pct = Some(6.0);
        library
            .expanded_nodes
            .insert(LibrarySidebarSelection::Folder(folder_a.clone()));
        library.mark_played(&gamma);

        let v4_path = dir.join("v4").join("crate.json");
        save_library_v4(&library, &a, &b, &cache, &v4_path).unwrap();
        let raw = std::fs::read_to_string(&v4_path).unwrap();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            value["schema_version"].as_u64(),
            Some(u64::from(CRATE_SCHEMA_VERSION_V4))
        );
        assert!(value["library"].is_object());
        for runtime_key in [
            "played_tracks",
            "expanded_nodes",
            "selection",
            "sort_column",
            "sort_direction",
            "search_text",
            "key_match_only",
            "bpm_window_pct",
        ] {
            assert!(
                !raw.contains(&format!("\"{runtime_key}\"")),
                "runtime field {runtime_key} leaked into v4 JSON"
            );
        }

        let (restored, restored_a, restored_b, restored_cache) =
            load_library_v4(&v4_path).unwrap().unwrap();
        assert_eq!(restored.entries, library.entries);
        assert_eq!(restored.folders, library.folders);
        assert_eq!(restored.virtual_crates, library.virtual_crates);
        assert_eq!(restored.prepare, library.prepare);
        assert_eq!(restored.custom_crates, library.custom_crates);
        assert_eq!(restored.custom_crates[0].tracks, vec![peak]);
        assert!(restored.played_tracks.is_empty());
        assert!(restored.expanded_nodes.is_empty());
        assert_eq!(restored.selection, LibrarySidebarSelection::AllTracks);
        assert_eq!(restored.sort_column, LibrarySortColumn::Default);
        assert_eq!(restored.sort_direction, SortDirection::Asc);
        assert!(restored.search_text.is_empty());
        assert!(!restored.key_match_only);
        assert_eq!(restored.bpm_window_pct, None);
        assert_eq!(restored_a.entries, a.entries);
        assert_eq!(restored_a.folders, a.folders);
        assert_eq!(restored_a.selected, a.selected);
        assert_eq!(restored_a.loaded, a.loaded);
        assert_eq!(restored_a.auto_next, a.auto_next);
        assert_eq!(restored_a.virtual_crates, a.virtual_crates);
        assert_eq!(restored_b.entries, b.entries);
        assert_eq!(restored_b.selected, b.selected);
        assert_eq!(restored_b.auto_next, b.auto_next);
        assert_eq!(restored_cache, cache);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn search_harmonic_and_bpm_window_filters_narrow_rows_and_keep_scope_total() {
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

    #[test]
    fn multi_column_sort_places_missing_values_last_in_both_directions() {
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

    #[test]
    fn v4_media_fields_load_legacy_and_round_trip() {
        let dir = temp_dir("v4-media-fields");
        let alpha = dir.join("alpha.wav");
        let beta = dir.join("beta.flac");
        let gamma = dir.join("gamma.mp3");

        let mut legacy_cache = TrackAnalysisCache::new();
        let mut cached = TrackAnalysis::default();
        cached.set_bpm(140.0, 0.9);
        cached.set_key(MusicalKey::minor(9), 0.8);
        legacy_cache.insert_analysis(alpha.clone(), cached);

        let legacy_path = dir.join("legacy-v4.json");
        let legacy = serde_json::json!({
            "schema_version": CRATE_SCHEMA_VERSION_V4,
            "library": {
                "entries": [
                    {
                        "path": alpha,
                        "title": "Alpha",
                        "artist": "King Tubby",
                        "format": "WAV",
                        "duration": 200.0
                    },
                    {"path": beta, "title": "Beta", "format": "FLAC"}
                ],
                "folders": [dir.join("music")]
            },
            "decks": {
                "a": {
                    "entries": [{
                        "path": alpha,
                        "title": "Alpha",
                        "artist": "King Tubby",
                        "format": "WAV",
                        "duration": 200.0
                    }],
                    "folders": [],
                    "selected": 0,
                    "loaded": 0,
                    "auto_next": true
                },
                "b": {
                    "entries": [
                        {"path": gamma, "title": "Gamma", "format": "MP3", "duration": 12.0}
                    ],
                    "folders": [],
                    "selected": 0,
                    "loaded": null,
                    "auto_next": false
                }
            },
            "analysis": serde_json::to_value(&legacy_cache).unwrap()
        });
        std::fs::write(&legacy_path, legacy.to_string()).unwrap();

        let (library, mut a, b, cache) = load_library_v4(&legacy_path).unwrap().unwrap();
        assert!(
            library
                .entries
                .iter()
                .all(|entry| entry.media_kind == MediaKind::Audio && entry.thumb_hash.is_none()),
            "legacy library entries default to audio without a thumbnail hash"
        );
        assert_eq!(library.entries[0].title, "Alpha");
        assert_eq!(library.entries[0].artist.as_deref(), Some("King Tubby"));
        assert_eq!(library.entries[0].format, "WAV");
        assert_eq!(library.entries[0].duration, Some(200.0));
        assert_eq!(cache.get(&alpha).unwrap().bpm, Some(140.0));
        assert_eq!(cache.get(&alpha).unwrap().key, Some(MusicalKey::minor(9)));
        assert_eq!(a.entries.len(), 1);
        assert_eq!(a.entries[0].media_kind, MediaKind::Audio);
        assert_eq!(a.entries[0].thumb_hash, None);
        assert_eq!(a.entries[0].duration, Some(200.0));
        assert_eq!(a.loaded, Some(0));
        assert!(a.auto_next);
        assert_eq!(b.entries.len(), 1);
        assert_eq!(b.entries[0].media_kind, MediaKind::Audio);
        assert_eq!(b.entries[0].thumb_hash, None);
        assert_eq!(b.entries[0].title, "Gamma");
        assert_eq!(b.entries[0].duration, Some(12.0));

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
        let mut round_trip = LibraryState::new();
        round_trip.entries = vec![video, audio];
        assert!(a.set_thumb_hash(&alpha, Some("deckhash".to_owned())));
        assert!(!a.set_thumb_hash(&alpha, Some("deckhash".to_owned())));
        assert!(!a.set_thumb_hash(&dir.join("missing.wav"), Some("x".to_owned())));

        let v4_path = dir.join("v4").join("crate.json");
        save_library_v4(&round_trip, &a, &b, &cache, &v4_path).unwrap();
        let raw = std::fs::read_to_string(&v4_path).unwrap();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let entries = value["library"]["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["media_kind"], "video");
        assert_eq!(entries[0]["thumb_hash"], "0123abcd");
        assert_eq!(entries[1]["media_kind"], "audio");
        assert!(entries[1].get("thumb_hash").is_none());
        assert_eq!(value["decks"]["a"]["entries"][0]["media_kind"], "audio");
        assert_eq!(value["decks"]["a"]["entries"][0]["thumb_hash"], "deckhash");

        let (mut restored, restored_a, restored_b, restored_cache) =
            load_library_v4(&v4_path).unwrap().unwrap();
        assert_eq!(restored.entries, round_trip.entries);
        assert_eq!(restored_a.entries, a.entries);
        assert_eq!(restored_b.entries, b.entries);
        assert_eq!(
            restored_a.entries[0].thumb_hash.as_deref(),
            Some("deckhash")
        );
        assert_eq!(restored_cache, cache);

        let video_path = PathBuf::from("Library/Clips/intro.mp4");
        assert_eq!(restored.thumb_hash_for_path(&video_path), Some("0123abcd"));
        assert_eq!(restored.thumb_hash_for_path(&audio_path), None);
        assert!(!restored.set_thumb_hash(&video_path, Some("0123abcd".to_owned())));
        assert!(restored.set_thumb_hash(&video_path, Some("ffff0000".to_owned())));
        assert_eq!(restored.thumb_hash_for_path(&video_path), Some("ffff0000"));
        assert!(restored.set_thumb_hash(&video_path, None));
        assert_eq!(restored.thumb_hash_for_path(&video_path), None);
        assert!(restored.set_thumb_hash(&audio_path, Some("feedbeef".to_owned())));
        assert_eq!(restored.thumb_hash_for_path(&audio_path), Some("feedbeef"));
        assert!(!restored.set_thumb_hash(&dir.join("missing.wav"), Some("x".to_owned())));
        assert_eq!(restored.thumb_hash_for_path(&dir.join("missing.wav")), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
