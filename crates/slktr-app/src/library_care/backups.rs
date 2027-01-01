//! Making, listing and restoring backups.
use super::*;
use crate::library_io::LibraryJob;
use slktr_core::backup::{self, BackupPreview};
use slktr_core::i18n::TextKey;
use slktr_core::say;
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
            self.care_status(TextKey::SayWaitForTheCurrentLibraryJob);
            return;
        }

        let zipped = self.care.zipped;
        let options = rune::FileDialogOptions {
            title: TextKey::SayChooseWhereToSaveTheBackup
                .text(self.settings.locale)
                .into(),
            ..Default::default()
        };
        tx.open_folder(options, move |state: &mut State, result, _| match result {
            Ok(Some(destination)) => {
                let result =
                    state.start_library_backup(destination, zipped, |state, result| match result {
                        Ok(path) => {
                            state.care_status(say!(
                                TextKey::SayBackupSavedTo,
                                path.display().to_string()
                            ));
                            state.remember_backup_folder(&path);
                        }
                        Err(error) => state.care_fault(TextKey::SayBackupFailed, &error),
                    });
                state.care_job_status(result, TextKey::SayCreatingBackup, TextKey::SayBackupFailed);
            }
            Ok(None) => state.care_status(TextKey::SayBackupCancelled),
            Err(error) => state.care_fault(TextKey::SayCouldNotChooseABackupDestination, &error),
        });
    }

    pub(crate) fn care_restore(&mut self, zipped: bool, tx: &mut rune::Tx) {
        if self.library_job_busy() {
            self.care_status(TextKey::SayWaitForTheCurrentLibraryJob);
            return;
        }

        let dialog = rune::FileDialogOptions {
            title: TextKey::SayChooseABackupToRestore
                .text(self.settings.locale)
                .into(),
            ..Default::default()
        };
        let chosen =
            |state: &mut State, result: rune::FileDialogResult, _: &mut rune::Tx| match result {
                Ok(Some(source)) => state.preview_care_restore(source),
                Ok(None) => state.care_status(TextKey::SayBackupSelectionCancelled),
                Err(error) => state.care_fault(TextKey::SayCouldNotChooseABackup, &error),
            };
        if zipped {
            tx.open_file(
                dialog.filter(
                    TextKey::CareZipArchives.text(self.settings.locale),
                    &["zip"],
                ),
                chosen,
            );
        } else {
            tx.open_folder(dialog, chosen);
        }
    }

    /// Checks the whole backup, then opens its review. Nothing changes yet.
    pub(crate) fn preview_care_restore(&mut self, source: PathBuf) {
        let preview_source = source.clone();
        let result = self.start_library_read(
            TextKey::SayCheckingBackup,
            move |_| backup::preview(&preview_source),
            move |state, result| match result {
                Ok(preview) => {
                    let review = restore_review(&source, preview);
                    state.care_status(TextKey::SayBackupReadyToReview);
                    state.show_review(review, Action::Restore(source));
                }
                Err(error) => state.care_fault(TextKey::SayCouldNotReadBackup, &error),
            },
        );
        self.care_job_status(
            result,
            TextKey::SayCheckingBackupNow,
            TextKey::SayCouldNotReadBackup,
        );
    }

    pub(super) fn apply_restore(&mut self, source: PathBuf) {
        let result = self.start_library_restore(source, |state, result| match result {
            Ok(()) => state.care_status(TextKey::SayBackupRestored),
            Err(error) => state.care_fault(TextKey::SayRestoreFailed, &error),
        });
        self.care_job_status(
            result,
            TextKey::SayRestoringBackup,
            TextKey::SayRestoreFailed,
        );
    }
}

fn restore_review(source: &std::path::Path, preview: BackupPreview) -> Review {
    let tracks = preview.track_count;
    let folders = preview.folder_count;
    let (settings, warning) = if preview.has_settings {
        (
            TextKey::CareIncluded,
            TextKey::SayReplacesYourCurrentLibraryAppSettings,
        )
    } else {
        (TextKey::CareAbsent, TextKey::SayReplacesYourCurrentLibrary)
    };
    Review {
        kind: Kind::Restore,
        title: TextKey::SayReviewBackupRestore.into(),
        subtitle: TextKey::SayCheckTheBackupAndWhatIt.into(),
        path: source.display().to_string(),
        detail: preview.saved_at.unwrap_or_default(),
        rows: vec![
            ReviewRow {
                name: TextKey::SayLibraryDatabase.into(),
                target: {
                    let mut target =
                        repair::counted(tracks, TextKey::CareTrackOne, TextKey::CareTrackMany);
                    target.push(" · ");
                    target.push(repair::counted(
                        folders,
                        TextKey::CareFolderOne,
                        TextKey::CareFolderMany,
                    ));
                    target
                },
                ..Default::default()
            },
            ReviewRow {
                name: TextKey::SayAppSettingsAndCustomKeybinds.into(),
                target: settings.into(),
                ..Default::default()
            },
        ],
        summary: Text::default(),
        warning: warning.into(),
        footer: TextKey::SayAudioFilesStayOnDisk.into(),
        apply: TextKey::SayRestoreBackup.into(),
        enabled: true,
    }
}
