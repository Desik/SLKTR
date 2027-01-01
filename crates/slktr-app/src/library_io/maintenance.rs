//! Serializes snapshots and maintenance with autosaves and reloads.

use super::*;
use slktr_core::backup::{automatic_snapshot, restore, snapshot};
use slktr_core::i18n::Text;
use slktr_core::i18n::{TextKey, say};

type Completion = Box<dyn FnOnce(&mut State) + Send>;
type Operation = Box<dyn FnOnce(Result<&mut LibraryStore, String>) -> Completion + Send>;

pub(super) struct Maintenance {
    operation: Option<Operation>,
    replaces_library: bool,
    label: TextKey,
}

impl Maintenance {
    pub(super) fn dispatched(&self) -> bool {
        self.operation.is_none()
    }
}

pub(crate) struct MaintenanceJob {
    flush: Option<(u64, Box<LibrarySnapshot>)>,
    operation: Operation,
}

pub(crate) struct MaintenanceResult {
    saved: Option<(u64, Result<(), String>)>,
    complete: Completion,
}

impl MaintenanceJob {
    pub(super) fn run(self, store: Option<&SharedStore>) -> MaintenanceResult {
        let mut saved = None;
        let complete = match store {
            None => (self.operation)(Err(unavailable())),
            Some(store) => {
                let mut store = lock(store);
                let ready = if let Some((version, snapshot)) = self.flush {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        store.save(*snapshot)
                    }))
                    .unwrap_or_else(|fault| Err(panic_text(&*fault)));
                    let ready = result.clone();
                    saved = Some((version, result));
                    ready
                } else {
                    Ok(())
                };
                (self.operation)(ready.map(|()| &mut *store))
            }
        };
        MaintenanceResult { saved, complete }
    }
}

/// What a mutation with a check in front of it came to.
pub(crate) enum Checked<T, N> {
    /// The check found something to show first. Nothing was written.
    NotNow(N),
    Done(T),
}

impl State {
    /// Whether a job that changes the library, or reads much of it, must wait.
    pub(crate) fn library_job_busy(&self) -> bool {
        self.library_worker_busy() || self.transfer.running()
    }

    /// Whether the worker itself has a job. An import or export also has steps outside it.
    pub(crate) fn library_worker_busy(&self) -> bool {
        self.persistence.maintenance.is_some()
    }

    /// Input that can change the library or settings must wait during a replacement.
    pub(crate) fn library_writes_paused(&self) -> bool {
        self.persistence.settings_reload_failed
            || self
                .persistence
                .maintenance
                .as_ref()
                .is_some_and(|job| job.replaces_library)
    }

    pub(crate) fn library_file(&self) -> Result<PathBuf, String> {
        self.persistence
            .file
            .clone()
            .filter(|file| file.file_name().is_some_and(|name| name == "library.db"))
            .ok_or_else(|| "this operation needs a file-backed library.db".into())
    }

    fn start_maintenance<T: Send + 'static>(
        &mut self,
        label: TextKey,
        replaces_library: bool,
        work: impl FnOnce(&mut LibraryStore) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>) + Send + 'static,
    ) -> Result<(), String> {
        if self.library_worker_busy() || (self.transfer.running() && !self.transfer.calling) {
            return Err("wait for the current library job to finish".into());
        }
        if !self.persistence.save.can_save() {
            return Err(unavailable());
        }
        if self.persistence.settings_reload_failed {
            return Err("restart SLKTR to reload settings".into());
        }
        self.persistence.send(LibraryJob::MaintenanceReady)?;
        self.persistence.maintenance = Some(Maintenance {
            operation: Some(Box::new(move |store| {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| store.and_then(work)));
                Box::new(move |state| match result {
                    Ok(result) => done(state, result),
                    Err(fault) => {
                        if replaces_library {
                            state.persistence.save = SaveState::Unavailable;
                        }
                        done(
                            state,
                            Err(format!("library job stopped: {}", panic_text(&*fault))),
                        );
                    }
                })
            })),
            replaces_library,
            label,
        });
        self.status = {
            let mut working = Text::from(label);
            working.push("…");
            working
        };
        self.view_dirty = true;
        Ok(())
    }

    pub(crate) fn dispatch_library_maintenance(&mut self) {
        let Some(job) = &mut self.persistence.maintenance else {
            return;
        };
        let Some(operation) = job.operation.take() else {
            return;
        };
        // All preceding saves, relinks, and validations have been applied. Only now take
        // the snapshot for any edits that are still dirty.
        let flush = self
            .persistence
            .save
            .is_unsaved()
            .then(|| (self.persistence.revision, self.library_snapshot()));
        let version = flush.as_ref().map(|(version, _)| *version);
        let job = LibraryJob::Maintenance(MaintenanceJob { flush, operation });
        let Some(worker) = &self.persistence.worker else {
            unreachable!("maintenance readiness came from a library worker");
        };
        match worker.jobs.send(job) {
            Ok(()) => {
                if let Some(version) = version {
                    self.persistence.save.begin(version);
                }
            }
            Err(mpsc::SendError(LibraryJob::Maintenance(job))) => {
                self.persistence.maintenance = None;
                (job.operation)(Err("the library worker stopped".into()))(self);
            }
            Err(_) => unreachable!("only a maintenance job was sent"),
        }
    }

    pub(crate) fn finish_library_maintenance(&mut self, result: MaintenanceResult) {
        self.persistence.maintenance = None;
        // An audit runs one job for each track, and none of them touches a backup.
        self.care.backups_stale |= !self.care.auditing;
        if let Some((version, saved)) = result.saved {
            self.library_save_finished(version, saved.as_ref().copied().map_err(String::as_str));
        }
        (result.complete)(self);
    }

    pub(super) fn fail_library_maintenance(&mut self, fault: &str) {
        if let Some(job) = self.persistence.maintenance.take() {
            if let Some(operation) = job.operation {
                operation(Err(format!("the library worker stopped: {fault}")))(self);
                return;
            }
            if job.replaces_library {
                self.persistence.save = SaveState::Unavailable;
            }
            self.status = say::MessageFailed {
                job: job.label,
                error: reason(fault),
            }
            .say();
        }
    }

    /// Takes a manual backup and delivers its path through the UI poll loop.
    pub(crate) fn start_library_backup(
        &mut self,
        destination: PathBuf,
        zipped: bool,
        done: impl FnOnce(&mut Self, Result<PathBuf, String>) + Send + 'static,
    ) -> Result<(), String> {
        let file = self.library_file()?;
        self.start_maintenance(
            TextKey::JobBackingUp,
            false,
            move |_| snapshot(config_dir(&file)?, &destination, zipped),
            done,
        )
    }

    /// Runs a read-only operation against the flushed database, e.g. a health scan.
    pub(crate) fn start_library_read<T: Send + 'static>(
        &mut self,
        label: TextKey,
        work: impl FnOnce(&LibraryDb) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>) + Send + 'static,
    ) -> Result<(), String> {
        self.start_maintenance(label, false, move |store| work(store.db()?), done)
    }

    /// Snapshots before running the mutation. Reloads even on a returned error, since a job
    /// can finish some writes before failing. Use a transaction for all-or-nothing changes.
    pub(crate) fn start_library_mutation<T: Send + 'static>(
        &mut self,
        label: TextKey,
        work: impl FnOnce(&mut LibraryDb) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>) + Send + 'static,
    ) -> Result<(), String> {
        let file = self.library_file()?;
        let keep = self.settings.automatic_backups;
        self.start_maintenance(
            label,
            true,
            move |store| {
                automatic_snapshot(config_dir(&file)?, keep)?;
                let result = work(store.db()?);
                Ok((result, reload_store(store)))
            },
            move |state, result| {
                let result = result.and_then(|(worked, reload)| {
                    state.adopt_maintenance_reload(reload)?;
                    worked
                });
                done(state, result);
            },
        )
    }

    /// Like [`Self::start_library_mutation`], with a check in front. A check that ends the job
    /// leaves the library alone and makes no backup.
    pub(crate) fn start_checked_library_mutation<
        P: 'static,
        T: Send + 'static,
        N: Send + 'static,
    >(
        &mut self,
        label: TextKey,
        check: impl FnOnce(&LibraryDb) -> Result<Checked<P, N>, String> + Send + 'static,
        work: impl FnOnce(&mut LibraryDb, P) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<Checked<T, N>, String>) + Send + 'static,
    ) -> Result<(), String> {
        let file = self.library_file()?;
        let keep = self.settings.automatic_backups;
        self.start_maintenance(
            label,
            true,
            move |store| {
                let plan = match check(store.db()?)? {
                    Checked::NotNow(shown) => return Ok(Checked::NotNow(shown)),
                    Checked::Done(plan) => plan,
                };
                automatic_snapshot(config_dir(&file)?, keep)
                    .map_err(|error| format!("the backup failed: {error}"))?;
                let result = work(store.db()?, plan);
                Ok(Checked::Done((result, reload_store(store))))
            },
            move |state, result| {
                let result = result.and_then(|checked| match checked {
                    Checked::NotNow(shown) => Ok(Checked::NotNow(shown)),
                    Checked::Done((worked, reload)) => {
                        state.adopt_maintenance_reload(reload)?;
                        worked.map(Checked::Done)
                    }
                });
                done(state, result);
            },
        )
    }

    /// Restores with the app's SQLite connection closed and loads a new baseline before
    /// allowing regular writes again.
    pub(crate) fn start_library_restore(
        &mut self,
        source: PathBuf,
        done: impl FnOnce(&mut Self, Result<(), String>) + Send + 'static,
    ) -> Result<(), String> {
        let file = self.library_file()?;
        let reload_settings = file == LibraryDb::default_path();
        self.start_maintenance(
            TextKey::JobRestoring,
            true,
            move |store| {
                let dir = config_dir(&file)?;
                drop(store.db.take());
                let restored = restore(dir, &source);
                let reopened = (|| {
                    if !file.is_file() {
                        return Err("library.db is missing after restore".into());
                    }
                    store.db = Some(LibraryDb::open(&file)?);
                    reload_store(store)
                })();
                let settings = if reload_settings {
                    preset::load_settings()
                } else {
                    Ok(None)
                };
                Ok((restored, reopened, settings))
            },
            move |state, result| {
                let result = result.and_then(|(restored, reopened, settings)| {
                    let library = state.adopt_maintenance_reload(reopened);
                    let settings = match settings {
                        Ok(settings) => {
                            if let Some(settings) = settings {
                                state.adopt_restored_settings(settings);
                            }
                            Ok(())
                        }
                        Err(error) => {
                            state.persistence.settings_reload_failed = true;
                            Err(format!("Could not reload settings. Restart SLKTR: {error}"))
                        }
                    };
                    library.and(settings).and(restored)
                });
                done(state, result);
            },
        )
    }

    pub(crate) fn snapshot_before_library_change(
        &mut self,
        label: TextKey,
        done: impl FnOnce(&mut Self, Result<(), String>) + Send + 'static,
    ) -> Result<(), String> {
        // In-memory tests have no durable library to protect.
        #[cfg(test)]
        if self.persistence.file.is_none() && self.persistence.save.can_save() {
            done(self, Ok(()));
            return Ok(());
        }
        let file = self.library_file()?;
        let keep = self.settings.automatic_backups;
        self.start_maintenance(
            label,
            false,
            move |_| automatic_snapshot(config_dir(&file)?, keep).map(drop),
            // The snapshot holds everything from before the import. An edit made while it ran
            // is saved together with the import.
            done,
        )
    }

    fn adopt_maintenance_reload(
        &mut self,
        reload: Result<LibrarySnapshot, String>,
    ) -> Result<(), String> {
        match reload {
            Ok(snapshot) => {
                self.discard_stale_library_work();
                self.persistence.revision = self.persistence.revision.wrapping_add(1);
                self.persistence.save = SaveState::Clean;
                self.apply_reloaded(snapshot);
                Ok(())
            }
            Err(error) => {
                self.persistence.save = SaveState::Unavailable;
                Err(format!(
                    "Could not reload the library. Restart SLKTR before making changes: {error}"
                ))
            }
        }
    }
}

fn config_dir(file: &Path) -> Result<&Path, String> {
    file.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| "library.db has no config directory".into())
}

fn reload_store(store: &mut LibraryStore) -> Result<LibrarySnapshot, String> {
    let snapshot = store.db()?.load()?;
    snapshot.decks[0].warm_path_index();
    snapshot.decks[1].warm_path_index();
    store.baseline = snapshot.clone();
    Ok(snapshot)
}
