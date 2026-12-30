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

use crate::analysis::tags;
use crate::crate_list::is_supported_audio;
use crate::track_meta::{FileFingerprint, ImportedCrate, ImportedPlaylist, path_cache_key};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub use m3u::parse_m3u;
pub use rekordbox::parse_rekordbox_xml;
pub use serato::parse_serato_crate;

/// Directory levels the relink searches descend below their search root.
const MAX_SEARCH_DEPTH: usize = 8;
/// Files and directories a search visits before stopping and reporting `incomplete`.
const MAX_SEARCH_ENTRIES: usize = 250_000;
/// The same limit when an import looks beside its own file without being asked.
const MAX_IMPORT_SEARCH_ENTRIES: usize = 10_000;
/// Two file durations within this many seconds count as the same file.
const DURATION_MATCH_TOLERANCE_SECONDS: f64 = 1.0;

/// A folder track whose file is gone, with the size and length saved for it.
#[derive(Clone, Debug, PartialEq)]
pub struct MissingTrack {
    pub path: PathBuf,
    pub size: Option<u64>,
    pub duration: Option<f64>,
}

/// One missing track found again at a new path.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackMove {
    pub old: PathBuf,
    pub new: PathBuf,
    pub fingerprint: FileFingerprint,
}

/// What a RELINK search found below a folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RelinkSearch {
    pub moves: Vec<TrackMove>,
    pub not_found: usize,
    pub ambiguous: usize,
    pub incomplete: bool,
}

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
/// [`ImportedCrate::origin`]. The recursive walk is bounded to roughly `8` levels and `250_000`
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

    let limit = if search_root.is_some() {
        MAX_SEARCH_ENTRIES
    } else {
        MAX_IMPORT_SEARCH_ENTRIES
    };
    relink_from_index(imported, &FileIndex::with_limit(&root, limit))
}

/// As [`relink_missing_tracks`], for a folder that was searched already.
pub fn relink_from_index(imported: &mut ImportedCrate, files: &FileIndex) -> usize {
    let candidates = &files.by_name;
    if candidates.is_empty() || imported.all_tracks().iter().all(|track| !track.missing) {
        return 0;
    }
    let known_durations = known_durations(imported);

    let mut relinked = 0;
    for playlist in &mut imported.playlists {
        relink_playlist(playlist, candidates, &known_durations, &mut relinked);
    }
    relinked
}

/// Finds moved folder tracks by file name, then saved size, then saved length. Never guesses.
/// Call from a worker thread, not UI rendering.
pub fn find_moved_tracks(missing: &[MissingTrack], files: &FileIndex) -> RelinkSearch {
    let mut result = RelinkSearch::default();
    if missing.is_empty() {
        return result;
    }
    result.incomplete = files.incomplete;
    let plans: Vec<MatchPlan> = missing
        .iter()
        .map(|track| plan_missing_track(track, &files.by_name))
        .collect();
    let mut claims: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, plan) in plans.iter().enumerate() {
        if let MatchPlan::Found(found) = plan {
            claims
                .entry(path_cache_key(&found.new))
                .or_default()
                .push(index);
        }
    }
    let mut winners: Vec<Option<usize>> = vec![None; missing.len()];
    for claim in claims.values() {
        if claim.len() == 1 {
            winners[claim[0]] = Some(claim[0]);
            continue;
        }
        // One file cannot replace two tracks. A saved size match wins; otherwise both stay missing.
        let size_matches: Vec<usize> = claim
            .iter()
            .copied()
            .filter(|&index| matches!(&plans[index], MatchPlan::Found(found) if found.size_match))
            .collect();
        if let [winner] = size_matches.as_slice() {
            winners[*winner] = Some(*winner);
        }
    }

    for (index, plan) in plans.iter().enumerate() {
        if let Some(winner) = winners[index] {
            let MatchPlan::Found(found) = &plans[winner] else {
                continue;
            };
            result.moves.push(TrackMove {
                old: missing[index].path.clone(),
                new: found.new.clone(),
                fingerprint: found.fingerprint,
            });
            continue;
        }
        match plan {
            MatchPlan::NotFound => result.not_found += 1,
            MatchPlan::Ambiguous => result.ambiguous += 1,
            MatchPlan::Found(_) => result.ambiguous += 1,
        }
    }
    result
}

/// The files below a folder, by name.
pub struct FileIndex {
    by_name: HashMap<String, Vec<PathBuf>>,
    incomplete: bool,
}

struct FoundFile {
    new: PathBuf,
    fingerprint: FileFingerprint,
    size_match: bool,
}

enum MatchPlan {
    Found(FoundFile),
    NotFound,
    Ambiguous,
}

fn plan_missing_track(track: &MissingTrack, index: &HashMap<String, Vec<PathBuf>>) -> MatchPlan {
    let Some(name) = track.path.file_name().and_then(OsStr::to_str) else {
        return MatchPlan::NotFound;
    };
    let Some(candidates) = index.get(&filename_key(name)) else {
        return MatchPlan::NotFound;
    };
    let mut choices: Vec<(PathBuf, FileFingerprint)> = candidates
        .iter()
        .filter(|path| is_supported_audio(path))
        .filter_map(|path| Some((path.clone(), FileFingerprint::from_path(path)?)))
        .collect();
    if choices.is_empty() {
        return MatchPlan::NotFound;
    }
    if let Some(size) = track.size
        && choices
            .iter()
            .any(|(_, fingerprint)| fingerprint.size == size)
    {
        choices.retain(|(_, fingerprint)| fingerprint.size == size);
        if choices.len() == 1 {
            let (new, fingerprint) = choices.remove(0);
            return found(new, fingerprint, track);
        }
    }
    let Some(duration) = track
        .duration
        .filter(|value| value.is_finite() && *value > 0.0)
    else {
        // With no size and no length on record, the only file of that name is the best answer.
        if choices.len() == 1 && track.size.is_none() {
            let (new, fingerprint) = choices.remove(0);
            return found(new, fingerprint, track);
        }
        return MatchPlan::Ambiguous;
    };
    // Several files of that name, or one whose size changed: the length has to agree.
    let matching: Vec<&(PathBuf, FileFingerprint)> = choices
        .iter()
        .filter(|(path, _)| {
            tags::read_tags(path)
                .ok()
                .and_then(|metadata| metadata.duration)
                .is_some_and(|known| (known - duration).abs() <= DURATION_MATCH_TOLERANCE_SECONDS)
        })
        .collect();
    if let [only] = matching.as_slice() {
        return found(only.0.clone(), only.1, track);
    }
    MatchPlan::Ambiguous
}

fn found(new: PathBuf, fingerprint: FileFingerprint, track: &MissingTrack) -> MatchPlan {
    MatchPlan::Found(FoundFile {
        new,
        fingerprint,
        size_match: track.size == Some(fingerprint.size),
    })
}

impl FileIndex {
    /// Reads the folder tree below `root`. Symlinks are skipped, both for directories (no loops)
    /// and for files (no surprise content outside the search tree).
    pub fn below(root: &Path) -> Self {
        Self::with_limit(root, MAX_SEARCH_ENTRIES)
    }

    fn with_limit(root: &Path, limit: usize) -> Self {
        let mut index: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let mut stack = vec![(root.to_path_buf(), 0usize)];
        let mut visited = 0usize;
        let mut incomplete = false;

        'walk: while let Some((directory, depth)) = stack.pop() {
            let entries = match std::fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            for entry in entries {
                visited += 1;
                if visited > limit {
                    incomplete = true;
                    break 'walk;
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
        FileIndex {
            by_name: index,
            incomplete,
        }
    }
}

/// Moves by the key of the old path, for one pass over a list of any length.
pub(crate) struct MovePlan<'a>(HashMap<String, (String, &'a TrackMove)>);

impl<'a> MovePlan<'a> {
    pub(crate) fn new(moves: &'a [TrackMove]) -> Self {
        let keyed = |step: &'a TrackMove| {
            let new_key = path_cache_key(&step.new);
            (path_cache_key(&step.old), (new_key, step))
        };
        Self(moves.iter().map(keyed).collect())
    }

    pub(crate) fn get(&self, old_key: &str) -> Option<&(String, &'a TrackMove)> {
        self.0.get(old_key)
    }

    /// What becomes of each path in a list: its new path, or `None` for a duplicate that gives way
    /// to a moved track. Paths that do not move stay as they are.
    pub(crate) fn apply<'p>(
        &self,
        paths: impl Iterator<Item = &'p PathBuf> + Clone,
    ) -> Vec<Option<PathBuf>> {
        let keys: Vec<_> = paths.clone().map(|path| path_cache_key(path)).collect();
        let taken: std::collections::HashSet<&str> = keys
            .iter()
            .filter_map(|key| self.get(key))
            .map(|(new_key, _)| new_key.as_str())
            .collect();
        paths
            .zip(&keys)
            .map(|(path, key)| match self.get(key) {
                Some((_, step)) => Some(step.new.clone()),
                None if taken.contains(key.as_str()) => None,
                None => Some(path.clone()),
            })
            .collect()
    }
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
    fn relink_and_find_moved_tracks_never_guess() {
        {
            // Relink resolves from origin or root and is noop without either.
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
        {
            // Relink handles duplicate filenames by duration or skips ambiguous.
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
        {
            // Find moved tracks matches name and size or reports ambiguity.
            let directory = temp_test_dir("find-moved");
            let short = directory.join("a").join("song.flac");
            let long = directory.join("b").join("song.flac");
            std::fs::create_dir_all(short.parent().unwrap()).unwrap();
            std::fs::create_dir_all(long.parent().unwrap()).unwrap();
            std::fs::write(&short, b"short").unwrap();
            std::fs::write(&long, b"longer-audio").unwrap();

            let gone = directory.join("gone").join("absent.mp3");
            let search = find_moved_tracks(
                &[MissingTrack {
                    path: gone.clone(),
                    size: None,
                    duration: None,
                }],
                &FileIndex::below(&directory),
            );
            assert!(search.moves.is_empty());
            assert_eq!((search.not_found, search.ambiguous), (1, 0));
            assert!(!search.incomplete);

            let unique = directory.join("c").join("unique.mp3");
            std::fs::create_dir_all(unique.parent().unwrap()).unwrap();
            std::fs::write(&unique, b"audio").unwrap();
            std::fs::write(unique.with_extension("txt"), b"not audio").unwrap();
            let search = find_moved_tracks(
                &[MissingTrack {
                    path: directory.join("old").join("unique.mp3"),
                    size: None,
                    duration: None,
                }],
                &FileIndex::below(&directory),
            );
            assert_eq!(
                search.moves,
                vec![TrackMove {
                    old: directory.join("old").join("unique.mp3"),
                    new: unique.clone(),
                    fingerprint: FileFingerprint {
                        size: 5,
                        modified_unix_ms: FileFingerprint::from_path(&unique)
                            .unwrap()
                            .modified_unix_ms,
                    },
                }]
            );
            assert_eq!((search.not_found, search.ambiguous), (0, 0));

            let search = find_moved_tracks(
                &[MissingTrack {
                    path: directory.join("old").join("song.flac"),
                    size: Some(12),
                    duration: None,
                }],
                &FileIndex::below(&directory),
            );
            assert_eq!(search.moves[0].new, long, "saved size picks the file");
            assert_eq!((search.not_found, search.ambiguous), (0, 0));

            let search = find_moved_tracks(
                &[MissingTrack {
                    path: directory.join("old").join("song.flac"),
                    size: None,
                    duration: None,
                }],
                &FileIndex::below(&directory),
            );
            assert!(search.moves.is_empty());
            assert_eq!((search.not_found, search.ambiguous), (0, 1));

            let search = find_moved_tracks(
                &[MissingTrack {
                    path: directory.join("old").join("song.flac"),
                    size: Some(99),
                    duration: None,
                }],
                &FileIndex::below(&directory),
            );
            assert!(
                search.moves.is_empty(),
                "a saved size that matches none is ambiguous"
            );
            assert_eq!((search.not_found, search.ambiguous), (0, 1));

            // One file of that name, but not the one that was saved.
            let search = find_moved_tracks(
                &[MissingTrack {
                    path: directory.join("old").join("unique.mp3"),
                    size: Some(99),
                    duration: None,
                }],
                &FileIndex::below(&directory),
            );
            assert!(search.moves.is_empty(), "another track with the same name");
            assert_eq!((search.not_found, search.ambiguous), (0, 1));
            let _ = std::fs::remove_dir_all(directory);
        }
        {
            // Find moved tracks never gives one file to two missing tracks.
            let directory = temp_test_dir("find-moved-shared");
            let moved = directory.join("moved").join("same.wav");
            std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
            std::fs::write(&moved, b"123456").unwrap();
            let first = directory.join("old").join("a").join("same.wav");
            let second = directory.join("old").join("b").join("same.wav");

            let search = find_moved_tracks(
                &[
                    MissingTrack {
                        path: second.clone(),
                        size: None,
                        duration: None,
                    },
                    MissingTrack {
                        path: first.clone(),
                        size: Some(6),
                        duration: None,
                    },
                ],
                &FileIndex::below(&directory),
            );
            assert_eq!(
                search.moves,
                vec![TrackMove {
                    old: first.clone(),
                    new: moved.clone(),
                    fingerprint: FileFingerprint::from_path(&moved).unwrap(),
                }],
                "the size match takes the file even when listed second"
            );
            assert_eq!((search.not_found, search.ambiguous), (0, 1));

            let search = find_moved_tracks(
                &[
                    MissingTrack {
                        path: second.clone(),
                        size: None,
                        duration: None,
                    },
                    MissingTrack {
                        path: first.clone(),
                        size: None,
                        duration: None,
                    },
                ],
                &FileIndex::below(&directory),
            );
            assert!(search.moves.is_empty(), "neither track may guess");
            assert_eq!((search.not_found, search.ambiguous), (0, 2));

            let search = find_moved_tracks(
                &[
                    MissingTrack {
                        path: second,
                        size: Some(6),
                        duration: None,
                    },
                    MissingTrack {
                        path: first,
                        size: Some(6),
                        duration: None,
                    },
                ],
                &FileIndex::below(&directory),
            );
            assert!(
                search.moves.is_empty(),
                "two equal size matches are still a tie"
            );
            assert_eq!((search.not_found, search.ambiguous), (0, 2));
            let _ = std::fs::remove_dir_all(directory);
        }
    }
}
