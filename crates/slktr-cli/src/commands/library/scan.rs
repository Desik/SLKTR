//! `library scan`.

use super::catalog::absolute;
use super::{Context, db_path, reload_if};
use crate::error::{CliError, CliResult};
use crate::report::ScanReport;
use slktr_core::crate_list::{CrateEntry, is_supported_audio, scan_folder};
use slktr_core::db::{LibraryDb, LibrarySnapshot};
use slktr_core::track_meta::path_cache_key;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Default)]
struct Found {
    /// Folders to register as scanned roots.
    roots: Vec<PathBuf>,
    entries: Vec<CrateEntry>,
    skipped: usize,
    truncated: bool,
}

pub(super) fn run(ctx: &Context, paths: &[PathBuf]) -> CliResult<ScanReport> {
    let found = collect(ctx, paths)?;
    let mut db = LibraryDb::open(&db_path(ctx))?;
    let before = db.load()?;
    let changed = changes(&before, &found);
    let added = db.import_scan(&found.roots, &found.entries)?;
    Ok(ScanReport {
        found: found.entries.len(),
        added,
        skipped: found.skipped,
        truncated: found.truncated,
        reload: reload_if(ctx, changed || added > 0),
    })
}

/// Reads every argument before anything is written.
fn collect(ctx: &Context, paths: &[PathBuf]) -> CliResult<Found> {
    let mut targets = Vec::with_capacity(paths.len());
    for path in paths {
        let fail = |error: std::io::Error| {
            CliError::Failed(format!("cannot read {}: {error}", path.display()))
        };
        let full = absolute(path).map_err(fail)?;
        let is_dir = std::fs::metadata(&full).map_err(fail)?.is_dir();
        if !is_dir && !is_supported_audio(&full) {
            return Err(CliError::Failed(format!(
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
                return Err(CliError::Failed(format!(
                    "cannot read {}: {error}",
                    path.display()
                )));
            }
            found.skipped += scan.skipped;
            found.truncated |= scan.truncated;
            if scan.entries.is_empty() {
                ctx.out
                    .note(&format!("no supported audio in {}", path.display()));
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
