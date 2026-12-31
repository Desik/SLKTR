//! `library health`, `backup`, `backups` and `restore`.

use super::{OpError, OpResult, config_dir, needs_app_closed, open_existing};
use crate::backup;
use crate::health::{HealthIssue, scan_library};
use crate::relink::detect_duplicates;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Paths listed for each problem. The counts are always complete.
const LISTED: usize = 50;

#[derive(Debug, Default, Serialize)]
pub struct HealthReport {
    pub tracks_checked: usize,
    pub missing: Problem,
    pub empty: Problem,
    pub unreadable: Problem,
    /// Entries in crates and lists whose track is gone.
    pub broken_references: usize,
    /// Damaged pictures in the artwork cache.
    pub damaged_artwork: usize,
    /// Groups of files with the same sound.
    pub duplicate_groups: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct Problem {
    pub count: usize,
    /// The first ones.
    pub paths: Vec<String>,
}

impl Problem {
    fn add(&mut self, path: &Path) {
        self.count += 1;
        if self.paths.len() < LISTED {
            self.paths.push(path.display().to_string());
        }
    }
}

/// Looks for problems. Changes nothing.
pub fn health(db: &Path, art: &Path, cancelled: &dyn Fn() -> bool) -> OpResult<HealthReport> {
    let (db, _) = open_existing(db)?;
    let found = scan_library(&db, art, cancelled)?;
    let mut report = HealthReport {
        tracks_checked: found.tracks_checked,
        ..HealthReport::default()
    };
    for issue in &found.issues {
        match issue {
            HealthIssue::MissingFile(path) => report.missing.add(path),
            HealthIssue::EmptyFile(path) => report.empty.add(path),
            HealthIssue::UnreadableHeader(path) => report.unreadable.add(path),
            HealthIssue::OrphanedReference { .. } => report.broken_references += 1,
            HealthIssue::DeadArtEntry(_) => report.damaged_artwork += 1,
        }
    }
    report.duplicate_groups = detect_duplicates(&db, cancelled)?.groups.len();
    Ok(report)
}

#[derive(Debug, Serialize)]
pub struct BackupReport {
    /// False for a dry run.
    pub applied: bool,
    /// The new backup, or the folder it would go into.
    pub path: String,
    pub tracks: usize,
}

/// Saves the library and the settings into `folder`.
pub fn backup(db: &Path, folder: &Path, zipped: bool, apply: bool) -> OpResult<BackupReport> {
    let config = config_dir(db)?;
    let folder = absolute(folder)?;
    let (_, snapshot) = open_existing(db)?;
    let path = if apply {
        backup::snapshot(config, &folder, zipped)?
    } else {
        folder
    };
    Ok(BackupReport {
        applied: apply,
        path: path.display().to_string(),
        tracks: snapshot.library.entries.len(),
    })
}

#[derive(Debug, Serialize)]
pub struct BackupList {
    /// Newest first.
    pub backups: Vec<BackupEntry>,
}

#[derive(Debug, Serialize)]
pub struct BackupEntry {
    pub path: String,
    /// Local time, such as `2026-12-31 14:32`.
    pub made_at: String,
    /// SLKTR made it by itself before a change.
    pub automatic: bool,
    pub bytes: u64,
}

/// The newest backups beside the library and in `folders`.
pub fn backups(db: &Path, folders: &[PathBuf], limit: usize) -> OpResult<BackupList> {
    let folders = folders
        .iter()
        .map(|folder| absolute(folder))
        .collect::<OpResult<Vec<_>>>()?;
    // A lost library is a good reason to look for its backups, so it need not be there.
    let config = db.parent().unwrap_or(Path::new(""));
    if !config.is_dir() {
        return Err(OpError::Failed(format!(
            "there is no folder {}",
            config.display()
        )));
    }
    Ok(BackupList {
        backups: backup::recent(config, &folders, limit)
            .into_iter()
            .map(|found| BackupEntry {
                path: found.path.display().to_string(),
                made_at: found.made_at,
                automatic: found.automatic,
                bytes: found.size,
            })
            .collect(),
    })
}

#[derive(Debug, Serialize)]
pub struct RestoreReport {
    /// False for a dry run.
    pub applied: bool,
    pub source: String,
    pub made_at: Option<String>,
    pub tracks: u64,
    pub folders: u64,
    /// The settings are replaced too.
    pub settings: bool,
    /// Tracks in the library that is replaced.
    pub replaces_tracks: usize,
    /// The library as it was before, when there was one.
    pub backup: Option<String>,
}

/// Replaces the library with a backup. `replace_library` is the user's explicit yes.
pub fn restore(
    db: &Path,
    source: &Path,
    apply: bool,
    replace_library: bool,
    app_open: bool,
) -> OpResult<RestoreReport> {
    let source = absolute(source)?;
    let found = backup::preview(&source)?;
    let exists = db.is_file();
    let config = if exists {
        config_dir(db)?
    } else {
        db.parent().unwrap_or(Path::new(""))
    };
    // A damaged library is a reason to restore, so it does not have to load.
    let replaces_tracks = if exists {
        open_existing(db).map_or(0, |(_, snapshot)| snapshot.library.entries.len())
    } else {
        0
    };
    let mut report = RestoreReport {
        applied: false,
        source: source.display().to_string(),
        made_at: found.saved_at,
        tracks: found.track_count,
        folders: found.folder_count,
        settings: found.has_settings,
        replaces_tracks,
        backup: None,
    };
    if !apply {
        return Ok(report);
    }
    if !replace_library {
        return Err(OpError::Failed(
            "a restore replaces the whole library, and needs an explicit confirmation of that"
                .into(),
        ));
    }
    if exists {
        needs_app_closed(db, app_open, "a restore")?;
        // Nothing is cleaned up here, because `source` can be the oldest automatic backup.
        let saved = backup::automatic_snapshot(config, 0).map_err(|error| {
            format!("nothing was restored, because the backup before it failed: {error}")
        })?;
        report.backup = Some(saved.display().to_string());
    } else if app_open {
        needs_app_closed(db, true, "a restore")?;
    }
    backup::restore(config, &source)?;
    report.applied = true;
    Ok(report)
}

pub(super) fn absolute(path: &Path) -> OpResult<PathBuf> {
    std::path::absolute(path)
        .map_err(|error| OpError::Failed(format!("cannot use {}: {error}", path.display())))
}
