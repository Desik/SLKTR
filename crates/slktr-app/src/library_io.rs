//! Saving the library: when a save is due, the worker thread that writes it, and what happens
//! when that thread dies.

use super::*;
use crate::importers::TrackMove;
use slktr_core::backup::{BackupFile, recent};
use slktr_core::i18n::Text;
use slktr_core::i18n::{TextKey, say};
use slktr_core::recording::plays::HeardDeck;
use std::sync::{Mutex, MutexGuard};
use std::thread::JoinHandle;

mod maintenance;

pub(crate) use maintenance::Checked;
use maintenance::{Maintenance, MaintenanceJob, MaintenanceResult};

/// Seconds of audio between two looks at what the decks play.
const PLAYS_STEP: f64 = 0.25;
/// Edits made close together share one save.
const EDIT_DELAY: Duration = Duration::from_millis(200);
/// Analysis results arrive in long runs, so they wait longer while more are coming.
const ANALYSIS_DELAY: Duration = Duration::from_secs(2);
/// Seconds to wait before trying a failed save again. The last one repeats.
const RETRY_DELAYS: [u64; 4] = [2, 10, 30, 60];

pub(crate) type ValidationBatch = Vec<(PathBuf, FileFingerprint)>;

/// The open database plus the last snapshot known to be on disk.
pub(crate) struct LibraryStore {
    db: Option<LibraryDb>,
    baseline: LibrarySnapshot,
    /// How many of the next saves panic.
    #[cfg(test)]
    crashes: u32,
}

impl LibraryStore {
    pub(crate) fn new(db: LibraryDb, baseline: LibrarySnapshot) -> Self {
        Self {
            db: Some(db),
            baseline,
            #[cfg(test)]
            crashes: 0,
        }
    }

    /// Writes the difference from the baseline. The baseline only advances on success, so a failed
    /// save is retried in full by the next one.
    fn save(&mut self, next: LibrarySnapshot) -> Result<(), String> {
        #[cfg(test)]
        if self.crashes > 0 {
            self.crashes -= 1;
            panic!("simulated crash");
        }
        self.db
            .as_mut()
            .ok_or_else(unavailable)?
            .sync(&self.baseline, &next)?;
        self.baseline = next;
        Ok(())
    }

    /// Persists one track's duration directly on the worker thread and updates the baseline so
    /// future full saves stay in sync without cloning the whole library on the UI thread.
    fn set_duration(&mut self, path: &Path, seconds: f64) -> Result<(), String> {
        let _ = self.db()?.set_duration(path, seconds)?;
        self.baseline.library.set_duration(path, seconds);
        self.baseline.decks[0].set_duration(path, seconds);
        self.baseline.decks[1].set_duration(path, seconds);
        Ok(())
    }

    fn db(&mut self) -> Result<&mut LibraryDb, String> {
        self.db.as_mut().ok_or_else(unavailable)
    }
}

fn unavailable() -> String {
    "library database is unavailable".to_owned()
}

/// Lent to the worker, but owned by the UI side so that it outlives a crashed one. The baseline
/// in particular cannot be rebuilt from disk: whatever another program added since would look
/// like something to delete.
pub(crate) type SharedStore = Arc<Mutex<LibraryStore>>;

/// A panic mid-save leaves the store usable: the unwinding transaction rolls back and the
/// baseline has not moved.
fn lock(store: &SharedStore) -> MutexGuard<'_, LibraryStore> {
    store
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `None` is a private in-memory database: tests and headless captures never open the user's
/// real `library.db`.
pub(crate) fn library_target() -> Option<PathBuf> {
    (!(rune::is_headless() || cfg!(test))).then(LibraryDb::default_path)
}

pub(crate) fn open_library(
    target: Option<PathBuf>,
) -> Result<(LibraryDb, LibrarySnapshot), String> {
    let db = match target {
        Some(path) => LibraryDb::open(&path)?,
        None => LibraryDb::open_in_memory()?,
    };
    let snapshot = db.load()?;
    snapshot.decks[0].warm_path_index();
    snapshot.decks[1].warm_path_index();
    Ok((db, snapshot))
}

/// Checks which paths are gone on a named thread, so a dead or slow drive never blocks the UI
/// or the save thread. Sends back the paths that do not exist.
pub(crate) fn check_files(paths: Vec<PathBuf>) -> std::io::Result<Receiver<Vec<PathBuf>>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("slktr-file-check".to_owned())
        .spawn(move || {
            let missing = paths.into_iter().filter(|path| !path.exists()).collect();
            let _ = sender.send(missing);
        })?;
    Ok(receiver)
}

/// Finds the newest backups on a thread of its own. A network folder that does not answer can take
/// a long time, and a save must not wait for it.
pub(crate) fn list_backups(
    config: PathBuf,
    folders: Vec<PathBuf>,
) -> std::io::Result<Receiver<Vec<BackupFile>>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("slktr-backup-list".into())
        .spawn(move || {
            let _ = sender.send(recent(&config, &folders, 5));
        })?;
    Ok(receiver)
}

/// The `path_cache_key` of a track that was heard, and when in Unix seconds.
pub(crate) type Play = (String, i64);

pub(crate) enum LibraryJob {
    Loaded(usize, u64, PathBuf),
    SetDuration(PathBuf, f64),
    /// Adds one play to each of these tracks.
    Played(Vec<Play>),
    Validate(ValidationBatch),
    MoveTracks(Vec<TrackMove>),
    Save(u64, Box<LibrarySnapshot>),
    /// Save this state, then re-read the database. The result stays a candidate baseline.
    Reload {
        version: u64,
        token: u64,
        snapshot: Box<LibrarySnapshot>,
    },
    /// The UI applied that candidate.
    AdoptReload(u64),
    MaintenanceReady,
    Maintenance(MaintenanceJob),
    Barrier,
}

pub(crate) enum LibraryResult {
    Loaded(usize, u64, PathBuf, Option<FileFingerprint>),
    Invalid(ValidationBatch),
    Moved(Result<Vec<TrackMove>, String>),
    DurationFailed(String),
    PlaysFailed(Vec<Play>, String),
    Saved(u64, Result<(), String>),
    Reloaded {
        version: u64,
        token: u64,
        result: Result<Box<LibrarySnapshot>, String>,
    },
    MaintenanceReady,
    Maintenance(MaintenanceResult),
    Barrier,
}

pub(crate) struct LibraryWorker {
    pub(crate) jobs: mpsc::Sender<LibraryJob>,
    pub(crate) results: Receiver<LibraryResult>,
    pub(crate) handle: JoinHandle<()>,
}

impl LibraryWorker {
    pub(crate) fn start(store: Option<SharedStore>) -> std::io::Result<Self> {
        let (jobs, incoming) = mpsc::channel();
        let (outgoing, results) = mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("slktr-library".into())
            .spawn(move || {
                let mut candidate: Option<(u64, LibrarySnapshot)> = None;
                while let Ok(job) = incoming.recv() {
                    let result = match job {
                        LibraryJob::Loaded(deck, id, path) => {
                            let fingerprint = FileFingerprint::from_path(&path);
                            LibraryResult::Loaded(deck, id, path, fingerprint)
                        }
                        LibraryJob::SetDuration(path, seconds) => {
                            match store
                                .as_ref()
                                .map(|store| lock(store).set_duration(&path, seconds))
                            {
                                Some(Err(error)) => LibraryResult::DurationFailed(format!(
                                    "{}: {error}",
                                    path.display()
                                )),
                                _ => continue,
                            }
                        }
                        LibraryJob::Played(plays) => {
                            let saved = store
                                .as_ref()
                                .map(|store| lock(store).db()?.record_plays(&plays));
                            match saved {
                                Some(Err(error)) => LibraryResult::PlaysFailed(plays, error),
                                _ => continue,
                            }
                        }
                        LibraryJob::Validate(mut paths) => {
                            // A missing file is not a changed one: keep its analysis and hot cues
                            // until RELINK finds it again.
                            paths.retain(|(path, expected)| {
                                FileFingerprint::from_path(path)
                                    .is_some_and(|current| current != *expected)
                            });
                            LibraryResult::Invalid(paths)
                        }
                        LibraryJob::MoveTracks(moves) => {
                            candidate = None;
                            let result = match store.as_ref() {
                                None => Err(unavailable()),
                                Some(store) => {
                                    let mut store = lock(store);
                                    match store.db().and_then(|db| db.move_tracks(&moves)) {
                                        Ok(_) => {
                                            store.baseline.library.move_tracks(&moves);
                                            store.baseline.decks[0].move_tracks(&moves);
                                            store.baseline.decks[1].move_tracks(&moves);
                                            store.baseline.analysis.move_tracks(&moves);
                                            Ok(moves)
                                        }
                                        Err(error) => Err(error),
                                    }
                                }
                            };
                            LibraryResult::Moved(result)
                        }
                        LibraryJob::Save(version, snapshot) => {
                            candidate = None;
                            let saved = store
                                .as_ref()
                                .ok_or_else(unavailable)
                                .and_then(|store| lock(store).save(*snapshot));
                            LibraryResult::Saved(version, saved)
                        }
                        LibraryJob::Reload {
                            version,
                            token,
                            snapshot,
                        } => {
                            candidate = None;
                            let loaded = store.as_ref().ok_or_else(unavailable).and_then(|store| {
                                let mut store = lock(store);
                                store.save(*snapshot)?;
                                store.db()?.load()
                            });
                            let result = loaded.map(|loaded| {
                                candidate = Some((token, loaded.clone()));
                                Box::new(loaded)
                            });
                            LibraryResult::Reloaded {
                                version,
                                token,
                                result,
                            }
                        }
                        LibraryJob::AdoptReload(token) => {
                            if let Some((_, loaded)) = candidate.take_if(|(id, _)| *id == token)
                                && let Some(store) = &store
                            {
                                lock(store).baseline = loaded;
                            }
                            continue;
                        }
                        LibraryJob::MaintenanceReady => LibraryResult::MaintenanceReady,
                        LibraryJob::Maintenance(job) => {
                            candidate = None;
                            LibraryResult::Maintenance(job.run(store.as_ref()))
                        }
                        LibraryJob::Barrier => LibraryResult::Barrier,
                    };
                    if outgoing.send(result).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            jobs,
            results,
            handle,
        })
    }
}

/// Where the library stands between memory and disk. At most one save is awaited, because each
/// carries a full copy of the library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SaveState {
    /// Everything is on disk.
    Clean,
    /// Edits wait for `due`: a short delay, or a longer one after a failed save.
    Dirty { due: Instant },
    /// The worker is writing this version.
    Saving { version: u64 },
    /// As `Saving`, with newer edits to save afterwards.
    SavingDirty { version: u64, due: Instant },
    /// The final save has been made.
    Closed,
    /// The library never opened. What is in memory is not the user's library, so it must never
    /// be written.
    Unavailable,
}

impl SaveState {
    /// Something changed. Edits never push an earlier save back.
    pub(crate) fn edit(&mut self, due: Instant) {
        *self = match *self {
            Self::Clean => Self::Dirty { due },
            Self::Dirty { due: first } => Self::Dirty {
                due: first.min(due),
            },
            Self::Saving { version } => Self::SavingDirty { version, due },
            Self::SavingDirty {
                version,
                due: first,
            } => Self::SavingDirty {
                version,
                due: first.min(due),
            },
            ended @ (Self::Closed | Self::Unavailable) => ended,
        };
    }

    /// The worker was given the current state.
    pub(crate) fn begin(&mut self, version: u64) {
        if self.can_save() {
            *self = Self::Saving { version };
        }
    }

    /// The worker answered for `version`. False when that is not the save awaited.
    pub(crate) fn finish(&mut self, version: u64, saved: bool, retry: Instant) -> bool {
        let edited = match *self {
            Self::Saving { version: current } if current == version => None,
            Self::SavingDirty {
                version: current,
                due,
            } if current == version => Some(due),
            _ => return false,
        };
        *self = match (saved, edited) {
            (true, None) => Self::Clean,
            (true, Some(due)) => Self::Dirty { due },
            (false, _) => Self::Dirty { due: retry },
        };
        true
    }

    /// No answer will come, or the save could not start: all of it is still to be saved.
    pub(crate) fn abandon(&mut self, retry: Instant) {
        if self.is_unsaved() {
            *self = Self::Dirty { due: retry };
        }
    }

    pub(crate) fn is_due(&self, now: Instant) -> bool {
        matches!(self, Self::Dirty { due } if *due <= now)
    }

    pub(crate) fn is_saving(&self) -> bool {
        matches!(self, Self::Saving { .. } | Self::SavingDirty { .. })
    }

    /// True while there are edits not known to be on disk.
    pub(crate) fn is_unsaved(&self) -> bool {
        matches!(self, Self::Dirty { .. }) || self.is_saving()
    }

    pub(crate) fn can_save(&self) -> bool {
        !matches!(self, Self::Closed | Self::Unavailable)
    }
}

pub(crate) struct LibraryIo {
    store: Option<SharedStore>,
    /// Started by the first job, and again after it died.
    worker: Option<LibraryWorker>,
    pub(crate) save: SaveState,
    /// Counts edits. Only the UI owns it.
    pub(crate) revision: u64,
    /// Saves that failed in a row.
    failures: usize,
    /// Tells the next session that the final save failed. `None` for an in-memory library.
    failure_note: Option<PathBuf>,
    file: Option<PathBuf>,
    maintenance: Option<Maintenance>,
    settings_reload_failed: bool,
    /// Plays that are not with the worker yet.
    plays: Vec<Play>,
    plays_due: Instant,
}

impl LibraryIo {
    pub(crate) fn new(store: Option<LibraryStore>, file: Option<&Path>) -> Self {
        Self {
            save: if store.is_some() {
                SaveState::Clean
            } else {
                SaveState::Unavailable
            },
            store: store.map(|store| Arc::new(Mutex::new(store))),
            worker: None,
            revision: 0,
            failures: 0,
            failure_note: file.map(|file| file.with_file_name("library-save-failed.txt")),
            file: file.map(Path::to_owned),
            maintenance: None,
            settings_reload_failed: false,
            plays: Vec::new(),
            plays_due: Instant::now(),
        }
    }

    #[cfg(test)]
    pub(crate) fn crash_next_saves(&self, count: u32) {
        lock(self.store.as_ref().unwrap()).crashes = count;
    }

    /// What the previous session's final save failed with. Reported once.
    pub(crate) fn take_failure_note(&self) -> Option<String> {
        let file = self.failure_note.as_ref()?;
        let note = std::fs::read_to_string(file).ok()?;
        let _ = std::fs::remove_file(file);
        Some(note)
    }

    pub(crate) fn send(&mut self, job: LibraryJob) -> Result<(), String> {
        if self.save == SaveState::Closed {
            return Err("the library is closed".into());
        }
        if self.save == SaveState::Unavailable
            && matches!(
                job,
                LibraryJob::Save(..)
                    | LibraryJob::Reload { .. }
                    | LibraryJob::MoveTracks(_)
                    | LibraryJob::SetDuration(..)
                    | LibraryJob::Played(_)
            )
        {
            return Err(unavailable());
        }
        if self
            .maintenance
            .as_ref()
            .is_some_and(Maintenance::dispatched)
            && matches!(
                job,
                LibraryJob::Save(..)
                    | LibraryJob::Reload { .. }
                    | LibraryJob::MoveTracks(_)
                    | LibraryJob::SetDuration(..)
                    | LibraryJob::Played(_)
            )
        {
            return Err("a library job is running".into());
        }
        let worker = match &mut self.worker {
            Some(worker) => worker,
            empty => empty.insert(
                LibraryWorker::start(self.store.clone()).map_err(|error| error.to_string())?,
            ),
        };
        // A dead worker is replaced once its last results and its fault have been read.
        worker
            .jobs
            .send(job)
            .map_err(|_| "the library worker stopped".into())
    }

    /// Hands the waiting plays to the worker, or keeps them when it cannot take them now.
    fn send_plays(&mut self) {
        if !self.plays.is_empty() && self.send(LibraryJob::Played(self.plays.clone())).is_ok() {
            self.plays.clear();
        }
    }

    /// A play that could not be saved waits for the next try.
    pub(crate) fn retry_plays(&mut self, plays: Vec<Play>, error: &str) {
        eprintln!("slktr library: could not save plays: {error}");
        self.plays.extend(plays);
        self.plays_due = Instant::now() + Duration::from_secs(RETRY_DELAYS[1]);
    }

    fn edited(&mut self, delay: Duration) {
        self.revision = self.revision.wrapping_add(1);
        self.save.edit(Instant::now() + delay);
    }

    /// The next answer, or `Err` once with the reason the worker died; its earlier answers come
    /// first. With `wait`, `None` means there is no worker.
    fn next_result(&mut self, wait: bool) -> Option<Result<LibraryResult, String>> {
        let worker = self.worker.as_ref()?;
        let received = if wait {
            worker
                .results
                .recv()
                .map_err(|_| TryRecvError::Disconnected)
        } else {
            worker.results.try_recv()
        };
        match received {
            Ok(result) => Some(Ok(result)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                let worker = self.worker.take()?;
                Some(Err(match worker.handle.join() {
                    Ok(()) => "it ended early".into(),
                    Err(panic) => panic_text(&*panic),
                }))
            }
        }
    }

    /// Counts a failed attempt. Returns when to try again, and how many seconds that is.
    fn back_off(&mut self) -> (Instant, u64) {
        let seconds = RETRY_DELAYS[self.failures.min(RETRY_DELAYS.len() - 1)];
        self.failures += 1;
        (Instant::now() + Duration::from_secs(seconds), seconds)
    }

    /// Ends the worker and writes the final state on this thread, so it does not matter whether
    /// the worker was still alive.
    fn close(&mut self, snapshot: LibrarySnapshot) -> Result<(), String> {
        self.save = SaveState::Closed;
        if let Some(LibraryWorker { jobs, handle, .. }) = self.worker.take() {
            drop(jobs);
            let _ = handle.join();
        }
        // Dropping the store on return checkpoints the WAL.
        let Some(store) = self.store.take() else {
            return Ok(());
        };
        let save = std::panic::AssertUnwindSafe(|| lock(&store).save(snapshot));
        std::panic::catch_unwind(save).unwrap_or_else(|panic| Err(panic_text(&*panic)))
    }
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown fault".into())
}

fn save_failed_text(error: Text, seconds: u64) -> Text {
    say::StatusLibrarySaveRetry { error, seconds }.say()
}

impl State {
    pub(crate) fn schedule_library_save(&mut self) {
        self.persistence.edited(EDIT_DELAY);
    }

    /// For analysis results: waits longer while more are on their way.
    pub(crate) fn schedule_analysis_save(&mut self) {
        let idle = self.analysis_seen.is_empty() && self.bulk_analysis.is_none();
        self.persistence
            .edited(if idle { EDIT_DELAY } else { ANALYSIS_DELAY });
    }

    pub(crate) fn library_snapshot(&self) -> Box<LibrarySnapshot> {
        Box::new(LibrarySnapshot {
            library: self.library.clone(),
            decks: [self.crate_a.clone(), self.crate_b.clone()],
            analysis: self.analysis_cache.clone(),
        })
    }

    /// Saves a play for each track that the audience has now heard for long enough.
    pub(crate) fn count_plays(&mut self) {
        let clock = self.engine.rendered_seconds();
        if (clock - self.plays_clock).abs() < PLAYS_STEP {
            return;
        }
        self.plays_clock = clock;
        let decks = std::array::from_fn(|deck| {
            let [now, _] = self.engine.deck_audible(deck);
            HeardDeck {
                load: now.generation,
                frames: now.frames,
                key: self.deck_track_paths[deck]
                    .as_deref()
                    .filter(|_| now.is_generation(self.deck_generations[deck]))
                    .map(slktr_core::track_meta::path_cache_key),
            }
        });
        let plays = self.play_counter.observe(
            self.settings.record_track_seconds.clamp(1, 60),
            clock,
            self.engine.sample_rate(),
            decks,
        );
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_secs() as i64);
        self.persistence
            .plays
            .extend(plays.into_iter().map(|key| (key, now)));
        if Instant::now() >= self.persistence.plays_due {
            self.persistence.send_plays();
        }
    }

    /// Takes the worker's answers, notices when it died, and starts a save that is due.
    pub(crate) fn poll_library_io(&mut self) -> bool {
        let mut changed = false;
        while let Some(result) = self.persistence.next_result(false) {
            changed |= match result {
                Ok(result) => self.apply_library_result(result),
                Err(fault) => {
                    self.library_worker_died(&fault);
                    true
                }
            };
        }
        // Memory still has the old paths until the answer to a RELINK arrives.
        if self.persistence.save.is_due(Instant::now())
            && !self.relink_saving()
            && !self.library_worker_busy()
        {
            changed |= !self.start_library_save();
        }
        self.refresh_recent_backups();
        changed
    }

    /// Hands the current state to the worker. False when that failed.
    fn start_library_save(&mut self) -> bool {
        let version = self.persistence.revision;
        let job = LibraryJob::Save(version, self.library_snapshot());
        match self.persistence.send(job) {
            Ok(()) => {
                self.persistence.save.begin(version);
                true
            }
            Err(error) => {
                let (retry, seconds) = self.persistence.back_off();
                self.persistence.save.abandon(retry);
                self.status = save_failed_text(reason(&error), seconds);
                false
            }
        }
    }

    /// The worker finished writing `version`. Returns true when there is something to tell.
    pub(crate) fn library_save_finished(&mut self, version: u64, result: Result<(), &str>) -> bool {
        match result {
            Ok(()) => {
                let awaited = self.persistence.save.finish(version, true, Instant::now());
                let recovered = awaited && std::mem::take(&mut self.persistence.failures) > 0;
                if recovered {
                    self.status = TextKey::MessageLibrarySaved.into();
                }
                recovered
            }
            Err(error) => {
                let (retry, seconds) = self.persistence.back_off();
                self.persistence.save.finish(version, false, retry);
                self.status = save_failed_text(reason(&error), seconds);
                true
            }
        }
    }

    /// The next job starts a new worker. An unsaved library waits a growing delay before that, so
    /// a save that always crashes cannot spin.
    fn library_worker_died(&mut self, fault: &str) {
        eprintln!("slktr library: worker stopped: {fault}");
        self.status = if self.persistence.save.is_unsaved() {
            let (retry, seconds) = self.persistence.back_off();
            self.persistence.save.abandon(retry);
            save_failed_text(
                say::MessageTheLibraryWorkerStopped { error: fault }.say(),
                seconds,
            )
        } else {
            say::MessageTheLibraryWorkerStoppedItRestarts { error: &fault }.say()
        };
        self.fail_ipc_reload("Library worker stopped");
        self.finish_relink(Err("the library worker stopped".into()));
        self.fail_library_maintenance(fault);
        // It may have died before answering for a freshly loaded deck.
        for deck in 0..2 {
            if let Some(path) = self.deck_track_paths[deck].as_deref() {
                self.publish_deck_analysis(deck, path);
            }
        }
    }

    /// Saves and waits for it. False when the library is not saved yet, with the reason in the
    /// status line.
    #[cfg(test)]
    pub(crate) fn flush_library_save_now(&mut self) -> bool {
        if self.library_job_busy() {
            self.status = TextKey::MessageWaitForTheLibraryJobTo.into();
            return false;
        }
        if !self.persistence.save.can_save() {
            return true;
        }
        // A worker that died unnoticed must not take this save with it.
        self.poll_library_io();
        if self.relink_saving() {
            let _ = self.persistence.send(LibraryJob::Barrier);
            self.drain_library_worker();
        }
        self.persistence.edited(Duration::ZERO);
        if self.start_library_save() {
            let _ = self.persistence.send(LibraryJob::Barrier);
            self.drain_library_worker();
        }
        !self.persistence.save.is_unsaved()
    }

    /// Waits for the worker to reach a barrier or die, applying everything before that.
    fn drain_library_worker(&mut self) {
        while let Some(result) = self.persistence.next_result(true) {
            match result {
                Ok(LibraryResult::Barrier) => break,
                Ok(result) => {
                    self.apply_library_result(result);
                }
                Err(fault) => self.library_worker_died(&fault),
            }
        }
    }

    // Native shutdown can end the process before Drop. Run this from Rune's close hook and keep
    // Drop as a fallback without saving twice.
    pub(crate) fn finish_library_save(&mut self) {
        // Release IPC callers before the state they read is moved into the final save.
        self.stop_ipc();
        // Long scans stop here, so closing never waits for a whole library.
        self.cancel_library_care();
        self.stop_transfer();
        // A replacement result must be adopted before taking the final save snapshot.
        while self.library_worker_busy() {
            match self.persistence.next_result(true) {
                Some(Ok(result)) => {
                    self.apply_library_result(result);
                }
                Some(Err(fault)) => self.library_worker_died(&fault),
                None => self.fail_library_maintenance("the library worker stopped"),
            }
        }
        if !self.persistence.save.can_save() {
            return;
        }
        self.persistence.send_plays();
        // Finish outstanding validation before taking the final state.
        if self.persistence.worker.is_some() {
            let _ = self.persistence.send(LibraryJob::Barrier);
            self.drain_library_worker();
        }
        // Move the latest state rather than cloning a large analysis cache on exit.
        let snapshot = LibrarySnapshot {
            library: std::mem::take(&mut self.library),
            decks: [
                std::mem::take(&mut self.crate_a),
                std::mem::take(&mut self.crate_b),
            ],
            analysis: std::mem::take(&mut self.analysis_cache),
        };
        if let Err(error) = self.persistence.close(snapshot) {
            eprintln!("slktr library: could not save on exit: {error}");
            // The window is gone and release builds have no console: tell the next session.
            if let Some(file) = &self.persistence.failure_note {
                let _ = std::fs::write(file, error);
            }
        }
    }
}
