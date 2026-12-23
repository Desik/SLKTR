//! `library scan`.

use super::catalog::absolute;
use super::report::ScanReport;
use super::{OpError, OpResult};
use crate::crate_list::{CrateEntry, is_supported_audio, scan_folder};
use crate::db::{LibraryDb, LibrarySnapshot};
use crate::track_meta::path_cache_key;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Default)]
struct Found {
    /// Folders to register as scanned roots.
    roots: Vec<PathBuf>,
    entries: Vec<CrateEntry>,
    skipped: usize,
    truncated: bool,
}

/// Adds folders and audio files to the database at `db_path`, creating it when needed.
pub fn run(db_path: &Path, paths: &[PathBuf], note: &mut dyn FnMut(&str)) -> OpResult<ScanReport> {
    let found = collect(paths, note)?;
    let mut db = LibraryDb::open(db_path)?;
    let before = db.load()?;
    let changed = changes(&before, &found);
    let added = db.import_scan(&found.roots, &found.entries)?;
    Ok(ScanReport {
        found: found.entries.len(),
        added,
        skipped: found.skipped,
        truncated: found.truncated,
        changed: changed || added > 0,
    })
}

/// Reads every argument before anything is written.
fn collect(paths: &[PathBuf], note: &mut dyn FnMut(&str)) -> OpResult<Found> {
    let mut targets = Vec::with_capacity(paths.len());
    for path in paths {
        let fail = |error: std::io::Error| {
            OpError::Failed(format!("cannot read {}: {error}", path.display()))
        };
        let full = absolute(path).map_err(fail)?;
        let is_dir = std::fs::metadata(&full).map_err(fail)?.is_dir();
        if !is_dir && !is_supported_audio(&full) {
            return Err(OpError::Failed(format!(
                "not a supported audio file: {}",
                path.display()
            )));
        }
        targets.push((full, is_dir));
    }

    let mut found = Found::default();
    let mut seen = HashSet::new();
    for (path, is_dir) in targets {
        let entries = if is_dir {
            let scan = scan_folder(&path);
            if let Some(error) = scan.root_error {
                return Err(OpError::Failed(format!(
                    "cannot read {}: {error}",
                    path.display()
                )));
            }
            found.skipped += scan.skipped;
            found.truncated |= scan.truncated;
            if scan.entries.is_empty() {
                note(&format!("no supported audio in {}", path.display()));
            } else {
                found.roots.push(path);
            }
            scan.entries
        } else {
            CrateEntry::from_path(path).into_iter().collect()
        };
        found.entries.extend(
            entries
                .into_iter()
                .filter(|entry| seen.insert(path_cache_key(&entry.path))),
        );
    }
    Ok(found)
}

/// Whether importing changes anything besides adding tracks.
fn changes(before: &LibrarySnapshot, found: &Found) -> bool {
    let folders: HashSet<String> = before
        .library
        .folders
        .iter()
        .map(|folder| path_cache_key(folder))
        .collect();
    let stored: HashMap<String, &CrateEntry> = before
        .library
        .entries
        .iter()
        .map(|entry| (path_cache_key(&entry.path), entry))
        .collect();
    found
        .roots
        .iter()
        .any(|root| !folders.contains(&path_cache_key(root)))
        || found.entries.iter().any(|entry| {
            stored
                .get(&path_cache_key(&entry.path))
                .is_none_or(|old| old.title != entry.title || old.format != entry.format)
        })
}
