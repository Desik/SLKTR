//! Making, listing and restoring backups.
use super::*;
use crate::library_io::list_backups;
use slktr_core::backup::{self, BackupPreview};
use slktr_core::i18n::{TextKey, say};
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
    /// Looks for the newest backups when the Backup page opens, and again after a job.
    pub(crate) fn refresh_recent_backups(&mut self) {
        if let Some(search) = &self.care.backup_search {
            let found = search.try_recv();
            if found != Err(TryRecvError::Empty) {
                self.care.backups = Some(found.unwrap_or_default());
                self.care.backup_search = None;
                self.view_dirty = true;
            }
        }
        let showing = self.settings_showing(SettingsTab::Backup);
        let opened = showing && !self.care.backup_page_open;
        self.care.backup_page_open = showing;
        self.care.backups_stale |= opened;
        if !showing || !self.care.backups_stale || self.care.backup_search.is_some() {
            return;
        }
        self.care.backups_stale = false;
        let folders = self.settings.backup_folders.clone();
        let search = self.library_file().and_then(|file| {
            let config = file.parent().unwrap_or(Path::new("")).to_owned();
            list_backups(config, folders).map_err(|error| error.to_string())
        });
        match search {
            Ok(search) => self.care.backup_search = Some(search),
            Err(_) => {
                self.care.backups = Some(Vec::new());
                self.view_dirty = true;
            }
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
            self.care_status(TextKey::MessageWaitForTheCurrentLibraryJob);
            return;
        }

        let zipped = self.care.zipped;
        let options = rune::FileDialogOptions {
            title: TextKey::MessageChooseWhereToSaveTheBackup
                .text(self.settings.locale)
                .into(),
            ..Default::default()
        };
        tx.open_folder(options, move |state: &mut State, result, _| match result {
            Ok(Some(destination)) => {
                let result =
                    state.start_library_backup(destination, zipped, |state, result| match result {
                        Ok(path) => {
                            state.care_status(
                                say::MessageBackupSavedTo {
                                    path: path.display().to_string(),
                                }
                                .say(),
                            );
                            state.remember_backup_folder(&path);
                        }
                        Err(error) => state.care_fault(TextKey::MessageBackupFailed, &error),
                    });
                state.care_job_status(
                    result,
                    TextKey::MessageCreatingBackup,
                    TextKey::MessageBackupFailed,
                );
            }
            Ok(None) => state.care_status(TextKey::MessageBackupCancelled),
            Err(error) => {
                state.care_fault(TextKey::MessageCouldNotChooseABackupDestination, &error)
            }
        });
    }

    pub(crate) fn care_restore(&mut self, zipped: bool, tx: &mut rune::Tx) {
        if self.library_job_busy() {
            self.care_status(TextKey::MessageWaitForTheCurrentLibraryJob);
            return;
        }

        let dialog = rune::FileDialogOptions {
            title: TextKey::MessageChooseABackupToRestore
                .text(self.settings.locale)
                .into(),
            ..Default::default()
        };
        let chosen =
            |state: &mut State, result: rune::FileDialogResult, _: &mut rune::Tx| match result {
                Ok(Some(source)) => state.preview_care_restore(source),
                Ok(None) => state.care_status(TextKey::MessageBackupSelectionCancelled),
                Err(error) => state.care_fault(TextKey::MessageCouldNotChooseABackup, &error),
            };
        if zipped {
            tx.open_file(
                dialog.filter(
                    TextKey::LibraryHealthZipArchives.text(self.settings.locale),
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
            TextKey::MessageCheckingBackup,
            move |_| backup::preview(&preview_source),
            move |state, result| match result {
                Ok(preview) => {
                    let review = restore_review(&source, preview);
                    state.care_status(TextKey::MessageBackupReadyToReview);
                    state.show_review(review, Action::Restore(source));
                }
                Err(error) => state.care_fault(TextKey::MessageCouldNotReadBackup, &error),
            },
        );
        self.care_job_status(
            result,
            TextKey::MessageCheckingBackupNow,
            TextKey::MessageCouldNotReadBackup,
        );
    }

    pub(super) fn apply_restore(&mut self, source: PathBuf) {
        let result = self.start_library_restore(source, |state, result| match result {
            Ok(()) => state.care_status(TextKey::MessageBackupRestored),
            Err(error) => state.care_fault(TextKey::MessageRestoreFailed, &error),
        });
        self.care_job_status(
            result,
            TextKey::MessageRestoringBackup,
            TextKey::MessageRestoreFailed,
        );
    }
}

fn restore_review(source: &std::path::Path, preview: BackupPreview) -> Review {
    let tracks = preview.track_count;
    let folders = preview.folder_count;
    let (settings, warning) = if preview.has_settings {
        (
            TextKey::LibraryHealthIncluded,
            TextKey::MessageReplacesYourCurrentLibraryAppSettings,
        )
    } else {
        (
            TextKey::LibraryHealthAbsent,
            TextKey::MessageReplacesYourCurrentLibrary,
        )
    };
    Review {
        kind: Kind::Restore,
        title: TextKey::MessageReviewBackupRestore.into(),
        subtitle: TextKey::MessageCheckTheBackupAndWhatIt.into(),
        path: source.display().to_string(),
        detail: preview.saved_at.unwrap_or_default(),
        rows: vec![
            ReviewRow {
                name: TextKey::MessageLibraryDatabase.into(),
                target: {
                    let mut target = say::LibraryHealthTracks { count: tracks }.say();
                    target.push(" · ");
                    target.push(say::LibraryHealthFolders { count: folders }.say());
                    target
                },
                ..Default::default()
            },
            ReviewRow {
                name: TextKey::MessageAppSettingsAndCustomKeybinds.into(),
                target: settings.into(),
                ..Default::default()
            },
        ],
        summary: Text::default(),
        warning: warning.into(),
        footer: TextKey::MessageAudioFilesStayOnDisk.into(),
        apply: TextKey::MessageRestoreBackup.into(),
        enabled: true,
    }
}
