//! One view of every track a snapshot knows, keyed by path key.

use crate::error::{CliError, CliResult};
use crate::report::TrackInfo;
use slktr_core::crate_list::{CrateEntry, VirtualCrate};
use slktr_core::db::{LibrarySnapshot, TrackTags};
use slktr_core::track_meta::{ImportedPlaylist, ImportedTrack, TrackAnalysis, path_cache_key};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

struct Known<'a> {
    path: &'a Path,
    entry: Option<&'a CrateEntry>,
    imported: Option<&'a ImportedTrack>,
}

pub(super) struct Catalog<'a> {
    snapshot: &'a LibrarySnapshot,
    known: HashMap<String, Known<'a>>,
    /// Library entries, then tracks of imported crates: the set Smart Crates evaluate.
    members: Vec<String>,
}

impl<'a> Catalog<'a> {
    pub fn new(snapshot: &'a LibrarySnapshot) -> Self {
        let mut catalog = Self {
            snapshot,
            known: HashMap::new(),
            members: Vec::new(),
        };
        let mut seen = HashSet::new();
        for entry in &snapshot.library.entries {
            let key = catalog.add(&entry.path, Some(entry), None);
            if seen.insert(key.clone()) {
                catalog.members.push(key);
            }
        }
        for track in imported_tracks(&snapshot.library.virtual_crates) {
            let key = catalog.add(&track.path, None, Some(track));
            if seen.insert(key.clone()) {
                catalog.members.push(key);
            }
        }
        // Everything else the database references can still be named.
        for deck in &snapshot.decks {
            for entry in &deck.entries {
                catalog.add(&entry.path, Some(entry), None);
            }
            for track in imported_tracks(&deck.virtual_crates) {
                catalog.add(&track.path, None, Some(track));
            }
        }
        let library = &snapshot.library;
        for path in library
            .custom_crates
            .iter()
            .flat_map(|custom| &custom.tracks)
            .chain(&library.prepare)
        {
            catalog.add(path, None, None);
        }
        for cached in snapshot.analysis.entries() {
            catalog.add(&cached.path, None, None);
        }
        catalog
    }

    fn add(
        &mut self,
        path: &'a Path,
        entry: Option<&'a CrateEntry>,
        imported: Option<&'a ImportedTrack>,
    ) -> String {
        let key = path_cache_key(path);
        let known = self.known.entry(key.clone()).or_insert(Known {
            path,
            entry: None,
            imported: None,
        });
        known.entry = known.entry.or(entry);
        known.imported = known.imported.or(imported);
        key
    }

    pub fn members(&self) -> &[String] {
        &self.members
    }

    /// Finds the track named by a path key or a file path.
    pub fn resolve(&self, text: &str) -> CliResult<String> {
        if !text.trim().is_empty() {
            let as_given = path_cache_key(Path::new(text));
            if self.known.contains_key(&as_given) {
                return Ok(as_given);
            }
            if let Ok(path) = absolute(Path::new(text)) {
                let key = path_cache_key(&path);
                if self.known.contains_key(&key) {
                    return Ok(key);
                }
            }
        }
        Err(CliError::Failed(format!(
            "unknown track \"{text}\"; give a file in the library or its path key \
             (`library search --json` lists them), or add it with `library scan`"
        )))
    }

    pub fn path(&self, key: &str) -> PathBuf {
        self.known
            .get(key)
            .map_or_else(|| PathBuf::from(key), |known| known.path.to_path_buf())
    }

    /// The shared cache wins; an imported track's own analysis fills in, as in Smart Crates.
    pub fn analysis(&self, key: &str) -> Option<&'a TrackAnalysis> {
        let known = self.known.get(key)?;
        self.snapshot
            .analysis
            .get(known.path)
            .or_else(|| known.imported.map(|track| &track.analysis))
    }

    /// Imported metadata the cache does not hold yet. It has to be stored before anything else is
    /// written for the track, or the new cache entry would hide it.
    pub fn seed(&self, key: &str) -> Option<&'a TrackAnalysis> {
        let known = self.known.get(key)?;
        if self.snapshot.analysis.get(known.path).is_some() {
            return None;
        }
        known
            .imported
            .map(|track| &track.analysis)
            .filter(|analysis| **analysis != TrackAnalysis::default())
    }

    pub fn tags(&self, key: &str) -> TrackTags {
        self.analysis(key)
            .map_or_else(TrackTags::default, |analysis| TrackTags {
                genre: analysis.genre.clone(),
                riddim: analysis.riddim.clone(),
                tags: analysis.tags.clone(),
            })
    }

    pub fn info(&self, key: &str) -> TrackInfo {
        let path = self.path(key);
        let known = self.known.get(key);
        let entry = known.and_then(|known| known.entry);
        let imported = known.and_then(|known| known.imported);
        let analysis = self.analysis(key);
        let title = entry
            .map(|entry| entry.title.as_str())
            .or_else(|| imported.map(|track| track.title.as_str()))
            .and_then(text)
            .unwrap_or_else(|| {
                path.file_stem()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            });
        let artist = entry
            .and_then(|entry| entry.artist.as_deref())
            .and_then(text)
            .or_else(|| imported.and_then(|track| text(&track.artist)))
            .or_else(|| analysis.and_then(|a| a.artist.as_deref()).and_then(text));
        let musical_key = analysis.and_then(|analysis| analysis.key);
        TrackInfo {
            path_key: key.to_owned(),
            path: path.to_string_lossy().into_owned(),
            title,
            artist,
            duration_seconds: match entry {
                Some(entry) => entry.duration,
                None => imported.and_then(|track| track.duration),
            },
            bpm: analysis.and_then(TrackAnalysis::effective_bpm),
            key: musical_key.map(|key| key.standard()),
            camelot: musical_key.map(|key| key.camelot()),
            genre: analysis.and_then(|a| a.genre.as_deref()).and_then(text),
            riddim: analysis.and_then(|a| a.riddim.as_deref()).and_then(text),
            tags: analysis.map(|a| a.tags.clone()).unwrap_or_default(),
        }
    }
}

/// Trimmed, or `None` when blank.
fn text(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn imported_tracks(crates: &[VirtualCrate]) -> Vec<&ImportedTrack> {
    fn walk<'a>(playlist: &'a ImportedPlaylist, out: &mut Vec<&'a ImportedTrack>) {
        out.extend(&playlist.tracks);
        for child in &playlist.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    for playlist in crates.iter().flat_map(|c| &c.playlists) {
        walk(playlist, &mut out);
    }
    out
}

/// Absolute form of a user's path, without `.`, `..`, trailing separators or a `\\?\` prefix.
pub(super) fn absolute(path: &Path) -> std::io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    // Windows resolves `..` lexically itself. Elsewhere it has to follow symlinks to be right.
    #[cfg(not(windows))]
    let path = resolve_parents(&path)?;
    #[cfg(windows)]
    let path = without_verbatim_prefix(path);
    Ok(path.components().collect())
}

#[cfg(windows)]
fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    let plain = path
        .to_str()
        .and_then(|text| text.strip_prefix(r"\\?\"))
        .and_then(|rest| match rest.strip_prefix(r"UNC\") {
            Some(share) => Some(PathBuf::from(format!(r"\\{share}"))),
            None => (rest.get(1..2) == Some(":")).then(|| PathBuf::from(rest)),
        });
    plain.unwrap_or(path)
}

#[cfg(not(windows))]
fn resolve_parents(path: &Path) -> std::io::Result<PathBuf> {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        if component == Component::ParentDir {
            out = std::fs::canonicalize(&out)?;
            out.pop();
        } else {
            out.push(component);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_core::track_meta::ImportSource;

    #[test]
    fn imported_analysis_fills_in_until_the_cache_has_the_track() {
        let mut track = ImportedTrack::new(PathBuf::from("set/dub.wav"));
        track.analysis.bpm = Some(140.0);
        track.artist = " ".into();
        let mut playlist = ImportedPlaylist::new("Set");
        playlist.tracks.push(track);
        let mut snapshot = LibrarySnapshot::default();
        snapshot.library.virtual_crates.push(VirtualCrate {
            id: "m3u:set".into(),
            name: "Set".into(),
            source: ImportSource::M3u,
            origin: None,
            playlists: vec![playlist],
        });
        let catalog = Catalog::new(&snapshot);
        let key = path_cache_key(Path::new("set/dub.wav"));
        assert_eq!(catalog.members(), std::slice::from_ref(&key));
        assert_eq!(catalog.info(&key).bpm, Some(140.0));
        assert_eq!(catalog.info(&key).artist, None);
        assert!(catalog.seed(&key).is_some());

        snapshot.analysis.set_track_tags(
            Path::new("set/dub.wav"),
            Some("Dub".into()),
            None,
            Vec::new(),
        );
        let catalog = Catalog::new(&snapshot);
        assert_eq!(catalog.info(&key).bpm, None);
        assert!(catalog.seed(&key).is_none());
    }
}
