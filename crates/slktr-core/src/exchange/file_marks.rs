//! Hot cues and loops for the music files of an export to Serato. This changes the user's music
//! files, so it only runs after a question that states how many.

use super::model::{ExchangeCue, ExchangeTrack, LibraryExchange, SavedLoop};
use crate::serato_tags::{WriteMode, WriteOptions, write_marks};
use crate::track_meta::{FileFingerprint, path_cache_key};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// One music file that can get the cues and loops of its track.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkJob {
    pub path: PathBuf,
    pub title: String,
    cues: Vec<ExchangeCue>,
    loops: Vec<SavedLoop>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarkPlan {
    pub ready: Vec<MarkJob>,
    /// Files with cues of a kind that SLKTR does not change, by extension in upper case.
    pub unsupported: BTreeMap<String, usize>,
    pub on_deck: usize,
    pub missing: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MarkResult {
    Written {
        before: FileFingerprint,
        after: FileFingerprint,
    },
    /// The file had these cues and loops already.
    UpToDate,
    /// The file is as it was, with the reason.
    NotChanged(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarkOutcome {
    pub path: PathBuf,
    pub title: String,
    pub result: MarkResult,
}

/// Memory cues have no place in Serato.
fn hot_cues(track: &ExchangeTrack) -> impl Iterator<Item = &ExchangeCue> {
    track.cues.iter().filter(|cue| cue.hot_cue().is_some())
}

pub(super) fn has_marks(track: &ExchangeTrack) -> bool {
    hot_cues(track).next().is_some() || !track.loops.is_empty()
}

/// Which files of `tracks` can get cues. Opens none of them.
pub fn plan_marks(exchange: &LibraryExchange, tracks: &[usize], in_use: &[PathBuf]) -> MarkPlan {
    let in_use: HashSet<String> = in_use.iter().map(|path| path_cache_key(path)).collect();
    let mut plan = MarkPlan::default();
    let mut seen = HashSet::new();
    for track in tracks.iter().filter_map(|&at| exchange.tracks.get(at)) {
        let cues: Vec<_> = hot_cues(track).cloned().collect();
        let key = path_cache_key(&track.path);
        if (cues.is_empty() && track.loops.is_empty()) || !seen.insert(key.clone()) {
            continue;
        }
        let extension = track.path.extension().unwrap_or_default();
        let extension = extension.to_string_lossy().to_uppercase();
        if !matches!(extension.as_str(), "MP3" | "AIF" | "AIFF" | "FLAC" | "OGG") {
            *plan.unsupported.entry(extension).or_default() += 1;
        } else if in_use.contains(&key) {
            plan.on_deck += 1;
        } else if !track.path.is_file() {
            plan.missing += 1;
        } else {
            plan.ready.push(MarkJob {
                path: track.path.clone(),
                title: track
                    .title
                    .clone()
                    .unwrap_or_else(|| super::model::file_title(&track.path, "Track")),
                cues,
                loops: track.loops.clone(),
            });
        }
    }
    plan
}

/// Changes the files one after the other. Every file is either finished and checked, or as it was.
///
/// `in_use` is asked again before each file, because a deck can load one meanwhile. `each` hears
/// about every file, and has to store the new fingerprint. A cancelled run leaves out the rest and
/// returns false.
pub fn write_file_marks(
    jobs: &[MarkJob],
    in_use: &dyn Fn() -> Vec<PathBuf>,
    cancelled: &dyn Fn() -> bool,
    each: &mut dyn FnMut(MarkOutcome),
) -> bool {
    for job in jobs {
        if cancelled() {
            return false;
        }
        let before = fingerprint(&job.path);
        let used = in_use();
        let options = WriteOptions {
            mode: WriteMode::Merge,
            in_use: &used,
            cancelled,
        };
        let result = match write_marks(&job.path, &job.cues, &job.loops, &options) {
            Ok(report) if report.changed => MarkResult::Written {
                before,
                after: report.fingerprint,
            },
            Ok(_) => MarkResult::UpToDate,
            Err(_) if cancelled() => return false,
            Err(error) => MarkResult::NotChanged(error),
        };
        each(MarkOutcome {
            path: job.path.clone(),
            title: job.title.clone(),
            result,
        });
    }
    true
}

fn fingerprint(path: &Path) -> FileFingerprint {
    std::fs::metadata(path)
        .map(|found| FileFingerprint::from_metadata(&found))
        .unwrap_or_default()
}
