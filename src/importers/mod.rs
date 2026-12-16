//! External crate and playlist importers.
//!
//! Phase 1 reads Rekordbox XML (`rekordbox`), Serato `.crate` files (`serato`) and M3U/M3U8
//! playlists (`m3u`) into the shared [`crate::track_meta::ImportedCrate`] tree.
//!
//! Every parser and [`relink_missing_tracks`] touches the filesystem (`is_file`, fingerprints and
//! a bounded directory walk). Call them from the import worker, never while rendering the UI.
//! Malformed input must produce a warning or an error, never a panic; the readers avoid `unsafe`
//! and do not assume the host platform's path flavour.

pub mod m3u;
pub mod rekordbox;
pub mod serato;

use crate::track_meta::{FileFingerprint, ImportedCrate, ImportedPlaylist, path_cache_key};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub use m3u::parse_m3u;
pub use rekordbox::parse_rekordbox_xml;
pub use serato::parse_serato_crate;

/// Directory levels [`relink_missing_tracks`] descends below its search root.
const MAX_SEARCH_DEPTH: usize = 8;
/// Files and directories [`relink_missing_tracks`] visits before giving up.
const MAX_SEARCH_ENTRIES: usize = 10_000;
/// Two imported durations within this many seconds count as the same file.
const DURATION_MATCH_TOLERANCE_SECONDS: f64 = 1.0;

/// Imports one external library file, choosing the reader from its extension.
///
/// `.xml` goes to Rekordbox, `.crate` to Serato and `.m3u`/`.m3u8` to the playlist reader.
/// The extension check is ASCII-case-insensitive. The file itself is read by the selected
/// parser; this function only dispatches.
pub fn import_file(path: &Path) -> Result<ImportedCrate, String> {
    let extension = path
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("xml") => parse_rekordbox_xml(path),
        Some("crate") => parse_serato_crate(path),
        Some("m3u") | Some("m3u8") => parse_m3u(path),
        Some(other) => Err(format!(
            "Unsupported crate file type .{other}; use Rekordbox XML, a Serato .crate or an M3U playlist"
        )),
        None => {
            Err("Unsupported crate file; expected a .xml, .crate, .m3u or .m3u8 file".to_owned())
        }
    }
}

/// Finds moved/missing files by filename, preferring a duration match when both durations
/// are known. Returns the number of tracks relinked. Call from import worker code, not UI rendering.
///
/// The search root is `search_root` when given, otherwise the parent directory of
/// [`ImportedCrate::origin`]. The recursive walk is bounded to roughly `8` levels and `10_000`
/// entries, never follows directory symlinks and silently skips unreadable entries. A file only
/// relinks when its filename matches exactly (case-insensitively on Windows); if several files
/// share that name, a known duration must pick one, otherwise the track stays missing.
pub fn relink_missing_tracks(imported: &mut ImportedCrate, search_root: Option<&Path>) -> usize {
    if imported.all_tracks().iter().all(|track| !track.missing) {
        return 0;
    }

    let root = search_root.map(Path::to_path_buf).or_else(|| {
        imported
            .origin
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
    });
    let Some(root) = root else {
        return 0;
    };

    let candidates = index_files_by_name(&root);
    if candidates.is_empty() {
        return 0;
    }
    let known_durations = known_durations(imported);

    let mut relinked = 0;
    for playlist in &mut imported.playlists {
        relink_playlist(playlist, &candidates, &known_durations, &mut relinked);
    }
    relinked
}

/// Index regular files below `root` by file name. Symlinks are skipped, both for directories
/// (no loops) and for files (no surprise content outside the search tree).
fn index_files_by_name(root: &Path) -> HashMap<String, Vec<PathBuf>> {
    let mut index: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut visited = 0usize;

    while let Some((directory, depth)) = stack.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries {
            visited += 1;
            if visited > MAX_SEARCH_ENTRIES {
                return index;
            }
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                if depth < MAX_SEARCH_DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if file_type.is_file()
                && let Some(name) = path.file_name().and_then(OsStr::to_str)
            {
                index.entry(filename_key(name)).or_default().push(path);
            }
        }
    }

    for paths in index.values_mut() {
        paths.sort();
    }
    index
}

fn filename_key(name: &str) -> String {
    #[cfg(windows)]
    {
        name.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        name.to_owned()
    }
}

/// Durations that the crate already knows for files it can currently see. They disambiguate
/// several relink candidates that share one filename without decoding audio.
fn known_durations(imported: &ImportedCrate) -> HashMap<String, f64> {
    let mut durations = HashMap::new();
    for track in imported.all_tracks() {
        if track.missing {
            continue;
        }
        if let Some(duration) = track
            .duration
            .filter(|duration| duration.is_finite() && *duration > 0.0)
        {
            durations
                .entry(path_cache_key(&track.path))
                .or_insert(duration);
        }
    }
    durations
}

fn relink_playlist(
    playlist: &mut ImportedPlaylist,
    index: &HashMap<String, Vec<PathBuf>>,
    known_durations: &HashMap<String, f64>,
    relinked: &mut usize,
) {
    for track in &mut playlist.tracks {
        if !track.missing {
            continue;
        }
        let Some(name) = track.path.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        let Some(candidates) = index.get(&filename_key(name)) else {
            continue;
        };
        let Some(candidate) =
            choose_candidate(candidates, track.duration, known_durations).cloned()
        else {
            continue;
        };
        if !candidate.is_file() {
            continue;
        }

        track.path = candidate.clone();
        track.missing = false;
        track.analysis.fingerprint = FileFingerprint::from_path(&candidate).unwrap_or_default();
        *relinked += 1;
    }

    for child in &mut playlist.children {
        relink_playlist(child, index, known_durations, relinked);
    }
}

fn choose_candidate<'a>(
    candidates: &'a [PathBuf],
    duration: Option<f64>,
    known_durations: &HashMap<String, f64>,
) -> Option<&'a PathBuf> {
    if candidates.len() == 1 {
        return candidates.first();
    }

    let duration = duration.filter(|duration| duration.is_finite() && *duration > 0.0)?;
    for candidate in candidates {
        let known = known_durations.get(&path_cache_key(candidate));
        if known.is_some_and(|known| (known - duration).abs() <= DURATION_MATCH_TOLERANCE_SECONDS) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
pub(crate) fn temp_test_dir(label: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let directory = std::env::temp_dir().join(format!(
        "slktr-import-{label}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).expect("create test directory");
    directory
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::{ImportSource, ImportedPlaylist, ImportedTrack};

    #[test]
    fn import_file_dispatches_by_extension_and_rejects_unknown_files() {
        let directory = temp_test_dir("dispatch");
        let playlist = directory.join("set.M3U8");
        std::fs::write(&playlist, "#EXTM3U\n").unwrap();
        let imported = import_file(&playlist).unwrap();
        assert_eq!(imported.source, ImportSource::M3u);

        let unknown = directory.join("library.txt");
        std::fs::write(&unknown, "").unwrap();
        let error = import_file(&unknown).unwrap_err();
        assert!(error.contains("Unsupported"), "{error}");

        assert!(import_file(&directory.join("no-extension")).is_err());
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn relink_resolves_from_origin_or_root_and_is_noop_without_either() {
        let directory = temp_test_dir("relink-move");
        let moved = directory.join("new").join("track.wav");
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::write(&moved, b"RIFFdata").unwrap();

        let mut playlist = ImportedPlaylist::new("Set");
        let mut track = ImportedTrack::new(directory.join("old").join("track.wav"));
        track.missing = true;
        playlist.tracks.push(track);

        let mut imported = ImportedCrate::new("set", ImportSource::M3u);
        imported.origin = Some(directory.join("set.m3u"));
        imported.playlists.push(playlist);

        assert_eq!(
            relink_missing_tracks(&mut imported, None),
            1,
            "origin parent should be used to relink a moved track"
        );
        let track = &imported.playlists[0].tracks[0];
        assert_eq!(track.path, moved, "relinked path should update");
        assert!(!track.missing, "relinked track should no longer be missing");
        assert_eq!(
            track.analysis.fingerprint.size, 8,
            "relink should refresh the fingerprint"
        );
        assert_eq!(
            relink_missing_tracks(&mut imported, None),
            0,
            "second relink should be a no-op"
        );
        let _ = std::fs::remove_dir_all(directory);

        let mut playlist = ImportedPlaylist::new("Set");
        let mut track = ImportedTrack::new(PathBuf::from("gone/track.wav"));
        track.missing = true;
        playlist.tracks.push(track);
        let mut imported = ImportedCrate::new("set", ImportSource::M3u);
        imported.playlists.push(playlist);

        assert_eq!(
            relink_missing_tracks(&mut imported, None),
            0,
            "relink without root or origin should do nothing"
        );
        assert!(
            imported.playlists[0].tracks[0].missing,
            "track should remain missing without a lookup root"
        );
    }

    #[test]
    fn relink_handles_duplicate_filenames_by_duration_or_skips_ambiguous() {
        let directory = temp_test_dir("relink-duration");
        let short = directory.join("a").join("same.wav");
        let long = directory.join("b").join("same.wav");
        std::fs::create_dir_all(short.parent().unwrap()).unwrap();
        std::fs::create_dir_all(long.parent().unwrap()).unwrap();
        std::fs::write(&short, b"short").unwrap();
        std::fs::write(&long, b"longer").unwrap();

        let mut playlist = ImportedPlaylist::new("Set");
        let mut first = ImportedTrack::new(short.clone());
        first.duration = Some(10.0);
        let mut second = ImportedTrack::new(long.clone());
        second.duration = Some(20.0);
        let mut missing = ImportedTrack::new(directory.join("elsewhere").join("same.wav"));
        missing.missing = true;
        missing.duration = Some(20.0);
        playlist.tracks.extend([first, second, missing]);

        let mut imported = ImportedCrate::new("set", ImportSource::M3u);
        imported.playlists.push(playlist);

        assert_eq!(
            relink_missing_tracks(&mut imported, Some(&directory)),
            1,
            "matching duration should disambiguate duplicate filenames"
        );
        assert_eq!(
            imported.playlists[0].tracks[2].path, long,
            "relink should choose the duration-matching duplicate"
        );
        assert!(
            !imported.playlists[0].tracks[2].missing,
            "duration-matched track should no longer be missing"
        );
        let _ = std::fs::remove_dir_all(directory);

        let directory = temp_test_dir("relink-ambiguous");
        let first = directory.join("a").join("duplicate.wav");
        let second = directory.join("b").join("duplicate.wav");
        std::fs::create_dir_all(first.parent().unwrap()).unwrap();
        std::fs::create_dir_all(second.parent().unwrap()).unwrap();
        std::fs::write(&first, b"a").unwrap();
        std::fs::write(&second, b"b").unwrap();

        let mut playlist = ImportedPlaylist::new("Set");
        let mut track = ImportedTrack::new(directory.join("elsewhere").join("duplicate.wav"));
        track.missing = true;
        playlist.tracks.push(track);
        let mut imported = ImportedCrate::new("set", ImportSource::M3u);
        imported.playlists.push(playlist);

        assert_eq!(
            relink_missing_tracks(&mut imported, Some(&directory)),
            0,
            "ambiguous duplicate filenames without duration should be skipped"
        );
        assert!(
            imported.playlists[0].tracks[0].missing,
            "ambiguous track should remain missing"
        );
        let _ = std::fs::remove_dir_all(directory);
    }
}
