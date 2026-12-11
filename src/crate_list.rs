//! Persistent DJ crate: supported-file filtering, folder scanning and crate JSON.

use crate::preset::config_dir;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const CRATE_SCHEMA_VERSION: u32 = 2;

pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "flac", "m4a", "aac", "ogg", "opus", "aiff", "aif",
];

const MAX_SCAN_DEPTH: usize = 64;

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
}

pub fn is_supported_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            SUPPORTED_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
        })
}

/// Recursively scans a folder. Failures in individual entries are skipped.
pub fn scan_folder(folder: &Path) -> CrateScanResult {
    let mut entries = Vec::new();
    scan_into(folder, &mut entries, 0);
    entries.sort_by_key(|entry| (entry.title.to_ascii_lowercase(), entry.path.clone()));
    CrateScanResult {
        folder: folder.to_path_buf(),
        entries,
    }
}

fn scan_into(folder: &Path, entries: &mut Vec<CrateEntry>, depth: usize) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            scan_into(&path, entries, depth + 1);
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
        Self {
            entries: sanitized,
            folders,
            selected,
            loaded,
            auto_next,
        }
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
        if !self.folders.iter().any(|folder| folder == &result.folder) {
            self.folders.push(result.folder);
        }
        self.add_entries(result.entries)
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
        added
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.folders.clear();
        self.selected = 0;
        self.loaded = None;
    }

    pub fn select(&mut self, index: usize) {
        if index < self.entries.len() {
            self.selected = index;
        }
    }

    pub fn prev(&mut self) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        self.selected = (self.selected + self.entries.len() - 1) % self.entries.len();
        Some(self.selected)
    }

    pub fn next(&mut self) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        self.selected = (self.selected + 1) % self.entries.len();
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

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        std::fs::write(path, self.to_json_pretty()?)
            .map_err(|error| format!("could not write {}: {error}", path.display()))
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
    std::fs::write(path, json)
        .map_err(|error| format!("could not write {}: {error}", path.display()))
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
}
