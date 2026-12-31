//! Finds the newest backups by name. It does not check their contents: a restore does.

use super::files::{self, plain_file};
use super::{AUTOMATIC, DATABASE, PORTABLE_SETTINGS, SETTINGS, USER_MADE};
use crate::track_meta::path_cache_key;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// A backup that exists now. Nothing about its contents is known to be valid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupFile {
    pub path: PathBuf,
    /// Local date and time from its name, such as `2026-12-31 14:32`.
    pub made_at: String,
    /// SLKTR made it by itself before a change.
    pub automatic: bool,
    pub zipped: bool,
    /// Bytes on disk.
    pub size: u64,
}

/// The newest `limit` backups in the automatic backup folder and in `folders`, newest first.
/// Skips folders that cannot be read, such as those on an unplugged drive. Blocks.
pub fn recent(config_dir: &Path, folders: &[PathBuf], limit: usize) -> Vec<BackupFile> {
    let automatic = config_dir.join("backups");
    let mut seen = HashSet::new();
    let mut found: Vec<_> = std::iter::once(&automatic)
        .chain(folders)
        .filter(|folder| seen.insert(path_cache_key(folder)))
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flat_map(|entries| entries.flatten())
        .filter_map(|entry| Some((named(entry.file_name().to_str()?)?, entry.path())))
        .collect();
    found.sort_unstable_by(|a, b| b.cmp(a));
    found
        .into_iter()
        .filter_map(|((time, _, automatic, zipped), path)| {
            Some(BackupFile {
                size: size(&path, zipped)?,
                made_at: format!("{} {}:{}", &time[..10], &time[11..13], &time[13..15]),
                path,
                automatic,
                zipped,
            })
        })
        .take(limit)
        .collect()
}

/// Time, number within that second, automatic, zipped.
fn named(name: &str) -> Option<(String, u32, bool, bool)> {
    let (stem, zipped) = match name.strip_suffix(".zip") {
        Some(stem) => (stem, true),
        None => (name, false),
    };
    let (stamp, automatic) = match stem.strip_prefix(AUTOMATIC) {
        Some(stamp) => (stamp, true),
        None => (stem.strip_prefix(USER_MADE)?, false),
    };
    let (time, copy) = super::stamp(stamp.strip_prefix('-')?)?;
    Some((time, copy, automatic, zipped))
}

fn size(path: &Path, zipped: bool) -> Option<u64> {
    if zipped {
        return Some(plain_file(path).ok()??.len());
    }
    files::check_directory(path).ok()?;
    let database = plain_file(&path.join(DATABASE)).ok()??.len();
    let settings = [SETTINGS, PORTABLE_SETTINGS]
        .iter()
        .filter_map(|name| Some(plain_file(&path.join(name)).ok()??.len()))
        .sum::<u64>();
    Some(database + settings)
}
