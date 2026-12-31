//! Making, listing and restoring backups.
use super::*;
use crate::library_io::LibraryJob;
use slktr_core::backup::{self, BackupPreview};
use slktr_core::track_meta::path_cache_key;
use std::path::Path;

/// Adds a folder once. Text that settings cannot store is left out.
pub(crate) fn add_backup_folder(folders: &mut Vec<PathBuf>, folder: PathBuf) {
    let key = path_cache_key(&folder);
    if folder.to_str().is_some() && !folders.iter().any(|known| path_cache_key(known) == key) {
        folders.push(folder);
    }
}

impl State {
    /// Asks the worker for the newest backups when the Backup page opens, and again after a job.
    /// Its answer comes back through the poll loop.
    pub(crate) fn refresh_recent_backups(&mut self) {
        let showing = self.settings_showing(SettingsTab::Backup);
        let opened = showing && !self.care.backup_page_open;
        self.care.backup_page_open = showing;
        if !showing || !(opened || self.care.backups_stale) {
            return;
        }
        self.care.backups_stale = false;
        let folders = self.settings.backup_folders.clone();
        let sent = self.library_file().and_then(|file| {
            let config = file.parent().unwrap_or(Path::new("")).to_owned();
            self.persistence
                .send(LibraryJob::ListBackups(config, folders))
        });
        if sent.is_err() {
            self.care.backups = Some(Vec::new());
            self.view_dirty = true;
        }
    }

    fn remember_backup_folder(&mut self, backup: &Path) {
        let known = self.settings.backup_folders.len();
        if let Some(folder) = backup.parent() {
            add_backup_folder(&mut self.settings.backup_folders, folder.to_owned());
        }
        if self.settings.backup_folders.len() > known {
            self.save_settings();
        }
    }

    pub(crate) fn care_backup(&mut self, tx: &mut rune::Tx) {
        if self.library_job_busy() {
            self.care_status("Wait for the current library job to finish.");
            return;
        }

        let zipped = self.care.zipped;
        let options = rune::FileDialogOptions {
            title: "Choose where to save the backup".into(),
            ..Default::default()
        };
        tx.open_folder(options, move |state: &mut State, result, _| match result {
            Ok(Some(destination)) => {
                let result =
                    state.start_library_backup(destination, zipped, |state, result| match result {
                        Ok(path) => {
                            state.care_status(format!("Backup saved to {}.", path.display()));
                            state.remember_backup_folder(&path);
                        }
                        Err(error) => state.care_fault("Backup failed", &error),
                    });
                state.care_job_status(result, "Creating backup…", "Backup failed");
            }
            Ok(None) => state.care_status("Backup cancelled."),
            Err(error) => state.care_fault("Could not choose a backup destination", &error),
        });
    }

    pub(crate) fn care_restore(&mut self, zipped: bool, tx: &mut rune::Tx) {
        if self.library_job_busy() {
            self.care_status("Wait for the current library job to finish.");
            return;
        }

        let dialog = rune::FileDialogOptions {
            title: "Choose a backup to restore".into(),
            ..Default::default()
        };
        let chosen =
            |state: &mut State, result: rune::FileDialogResult, _: &mut rune::Tx| match result {
                Ok(Some(source)) => state.preview_care_restore(source),
                Ok(None) => state.care_status("Backup selection cancelled."),
                Err(error) => state.care_fault("Could not choose a backup", &error),
            };
        if zipped {
            tx.open_file(dialog.filter("ZIP archives", &["zip"]), chosen);
        } else {
            tx.open_folder(dialog, chosen);
        }
    }

    /// Checks the whole backup, then opens its review. Nothing changes yet.
    pub(crate) fn preview_care_restore(&mut self, source: PathBuf) {
        let preview_source = source.clone();
        let result = self.start_library_read(
            "Checking backup",
            move |_| backup::preview(&preview_source),
            move |state, result| match result {
                Ok(preview) => {
                    let review = restore_review(&source, preview);
                    state.care_status("Backup ready to review.");
                    state.show_review(review, Action::Restore(source));
                }
                Err(error) => state.care_fault("Could not read backup", &error),
            },
        );
        self.care_job_status(result, "Checking backup…", "Could not read backup");
    }

    pub(super) fn apply_restore(&mut self, source: PathBuf) {
        let result = self.start_library_restore(source, |state, result| match result {
            Ok(()) => state.care_status("Backup restored."),
            Err(error) => state.care_fault("Restore failed", &error),
        });
        self.care_job_status(result, "Restoring backup…", "Restore failed");
    }
}

fn restore_review(source: &std::path::Path, preview: BackupPreview) -> Review {
    let tracks = preview.track_count;
    let folders = preview.folder_count;
    let (settings, warning) = if preview.has_settings {
        (
            "Included",
            "Replaces your current library, app settings and custom keybinds.",
        )
    } else {
        ("Absent", "Replaces your current library.")
    };
    Review {
        kind: Kind::Restore,
        title: "REVIEW BACKUP RESTORE".into(),
        subtitle: "Check the backup and what it will replace.".into(),
        path: source.display().to_string(),
        detail: preview.saved_at.unwrap_or_default(),
        rows: vec![
            ReviewRow {
                name: "Library database".into(),
                target: format!(
                    "{tracks} {} · {folders} {}",
                    if tracks == 1 { "track" } else { "tracks" },
                    if folders == 1 { "folder" } else { "folders" },
                ),
                ..Default::default()
            },
            ReviewRow {
                name: "App settings and custom keybinds".into(),
                target: settings.into(),
                ..Default::default()
            },
        ],
        summary: String::new(),
        warning: warning.into(),
        footer: "Audio files stay on disk.".into(),
        apply: "RESTORE BACKUP".into(),
        enabled: true,
    }
}
