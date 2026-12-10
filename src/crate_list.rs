//! Persistent DJ crate: supported-file filtering, folder scanning and crate JSON.

use crate::preset::config_dir;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const CRATE_SCHEMA_VERSION: u32 = 1;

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
    pub auto_next: bool,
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
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        for mut entry in file.entries {
            entry.normalize();
            if !is_supported_audio(&entry.path) || !seen.insert(path_key(&entry.path)) {
                continue;
            }
            entries.push(entry);
        }
        entries.sort_by_key(|entry| (entry.title.to_ascii_lowercase(), entry.path.clone()));
        let selected = if entries.is_empty() {
            0
        } else {
            file.selected.min(entries.len() - 1)
        };
        Ok(Self {
            entries,
            folders: file.folders,
            selected,
            loaded: None,
            auto_next: file.auto_next,
        })
    }

    pub fn to_file(&self) -> CrateFile {
        CrateFile {
            schema_version: CRATE_SCHEMA_VERSION,
            entries: self.entries.clone(),
            folders: self.folders.clone(),
            selected: self.selected,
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

fn path_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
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
        crate_list.auto_next = true;
        crate_list.folders.push(dir.clone());

        let json = crate_list.to_json_pretty().unwrap();
        let restored = CrateList::from_json(&json).unwrap();
        assert_eq!(restored.entries.len(), 2);
        assert_eq!(restored.selected, 1);
        assert!(restored.auto_next);
        assert_eq!(restored.folders, vec![dir.clone()]);

        let file = dir.join("crate.json");
        crate_list.save_to_path(&file).unwrap();
        let from_file = CrateList::load_from_path(&file).unwrap().unwrap();
        assert_eq!(from_file.entries.len(), 2);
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
            "auto_next": false
        });
        let restored = CrateList::from_json(&value.to_string()).unwrap();
        assert_eq!(restored.entries.len(), 2);
        assert_eq!(restored.selected, 1);

        value["schema_version"] = serde_json::json!(2);
        assert!(CrateList::from_json(&value.to_string()).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn extension_matching_is_case_insensitive() {
        assert!(is_supported_audio(Path::new("TRACK.WAV")));
        assert!(is_supported_audio(Path::new("track.Aiff")));
        assert!(!is_supported_audio(Path::new("track.txt")));
    }
}
