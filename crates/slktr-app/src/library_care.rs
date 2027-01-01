//! Presentation state for one library maintenance job and its optional review.
mod backups;
mod health;
mod list;
mod plain;
mod repair;
#[cfg(debug_assertions)]
mod staging;

pub(crate) use backups::add_backup_folder;
pub(crate) use list::ListKind;
use plain::plain_reason;
pub(crate) use plain::{day_and_time, file_size};
use slktr_core::i18n::Text;

use crate::ui::settings::SettingsTab;
use crate::{State, overlays::Editor};
use slktr_core::backup::BackupFile;
use slktr_ui::scrollbar::ScrollBarState;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Default)]
pub(crate) struct Care {
    pub zipped: bool,
    /// The newest backups. `None` until they have been looked up.
    pub backups: Option<Vec<BackupFile>>,
    /// Look the backups up again when the Backup page shows.
    pub backups_stale: bool,
    /// The search that runs now. Only one runs at a time, because a drive may never answer.
    backup_search: Option<Receiver<Vec<BackupFile>>>,
    backup_page_open: bool,
    pub last_scan: String,
    scan: Option<list::ScanResults>,
    audit: Option<list::AuditResults>,
    pub list_scroll: ScrollBarState,
    pub status: Text,
    /// The status reports a failure.
    pub failed: bool,
    /// An audio audit is working through the library.
    pub auditing: bool,
    /// Stops the running scan or audit.
    cancel: Arc<AtomicBool>,
    action: Option<Action>,
    review: Review,
}

impl Care {
    pub fn new() -> Self {
        Self {
            zipped: true,
            ..Self::default()
        }
    }
    /// After a restore or reset, no earlier result describes the library.
    pub fn forget_results(&mut self) {
        self.scan = None;
        self.audit = None;
        self.last_scan.clear();
    }
    pub fn review(&self) -> &Review {
        &self.review
    }
    pub fn clear_review(&mut self) {
        self.action = None;
        self.review = Review::default();
    }
}

enum Action {
    Restore(PathBuf),
    Repair(repair::Repair),
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    #[default]
    Relink,
    Merge,
    Restore,
    /// Tracks behind a result. Nothing in it can be chosen.
    List(ListKind),
}

#[derive(Default, Clone)]
pub(crate) struct ReviewRow {
    pub name: Text,
    pub detail: Text,
    pub target: Text,
    pub note: Text,
    /// Found with less certainty. The note then shows as a warning.
    pub unsure: bool,
    pub selected: bool,
    pub enabled: bool,
}

#[derive(Default, Clone)]
pub(crate) struct Review {
    pub kind: Kind,
    pub title: Text,
    pub subtitle: Text,
    pub path: String,
    /// Track length for a merge, or the date of a backup.
    pub detail: String,
    pub rows: Vec<ReviewRow>,
    pub summary: Text,
    pub warning: Text,
    pub footer: Text,
    pub apply: Text,
    pub enabled: bool,
}

impl State {
    /// A stop flag for a new scan. Cancelling an earlier one does not affect it.
    fn care_cancel_flag(&mut self) -> Arc<AtomicBool> {
        self.care.cancel = Arc::default();
        self.care.cancel.clone()
    }

    pub(crate) fn cancel_library_care(&mut self) {
        self.care.cancel.store(true, Ordering::Relaxed);
    }

    /// Shows what failed and why in plain words. The technical detail goes to the log.
    fn care_fault(&mut self, failure: impl Into<Text>, error: &dyn std::fmt::Display) {
        let message = self.log_library_fault(failure, error);
        self.care_status(message);
        self.care.failed = true;
    }

    pub(crate) fn log_library_fault(
        &self,
        failure: impl Into<Text>,
        error: &dyn std::fmt::Display,
    ) -> Text {
        let mut message = failure.into();
        let error = error.to_string();
        self.diagnostics_log.error(
            crate::diagnostics::LogCategory::Library,
            format!("{}: {error}", message.en()),
        );
        message.push(". ");
        message.push(plain_reason(&error));
        message
    }

    fn care_status(&mut self, message: impl Into<Text>) {
        self.care.failed = false;
        self.care.status = message.into();
        self.status.clone_from(&self.care.status);
    }
    fn show_review(&mut self, review: Review, action: Action) {
        let page = if review.kind == Kind::Restore {
            SettingsTab::Backup
        } else {
            SettingsTab::Library
        };
        if !self.settings_showing(page) || self.confirmation().is_some() {
            return;
        }
        self.care.review = review;
        self.care.action = Some(action);
        self.open_editor(Editor::LibraryCare);
    }
    pub(crate) fn care_review(&self) -> Option<&Review> {
        matches!(self.editor(), Some(Editor::LibraryCare)).then_some(&self.care.review)
    }
    pub(crate) fn care_select(&mut self, index: usize) {
        if !self.library_job_busy()
            && self
                .care_review()
                .is_some_and(|r| r.rows.get(index).is_some_and(|row| row.enabled))
        {
            self.select_repair(index);
        }
    }
    pub(crate) fn care_apply(&mut self) {
        if self.library_job_busy() || !self.care_review().is_some_and(|r| r.enabled) {
            return;
        }
        let Some(action) = self.care.action.take() else {
            return;
        };
        let review = std::mem::take(&mut self.care.review);
        self.close_editor();
        self.care.scan = None;
        self.care.last_scan.clear();
        match action {
            Action::Restore(path) => {
                self.care.forget_results();
                self.apply_restore(path);
            }
            Action::Repair(repair) => self.apply_repair(repair, review),
        }
    }
}
