//! Library saving: the save states, a crashed worker, and the final save.

use super::library_io::{LibraryWorker, SaveState};
use super::*;
use crate::deck_load_tests::TempDir;
use std::sync::Mutex;

fn saved_crates(file: &Path) -> Vec<String> {
    let snapshot = LibraryDb::open(file).unwrap().load().unwrap();
    let mut names: Vec<_> = snapshot
        .library
        .custom_crates
        .into_iter()
        .map(|custom| custom.name)
        .collect();
    names.sort_unstable();
    names
}

fn add_crate(state: &mut State, name: &str) {
    state.library_action(LibraryAction::CreateCrate(name.into()));
}

fn poll_until(state: &mut State, done: impl Fn(&State) -> bool) {
    let started = Instant::now();
    while !done(state) {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{}",
            state.status
        );
        state.poll_library_io();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn save_states_follow_edits_and_the_worker() {
    use SaveState::*;
    let now = Instant::now();
    let later = now + Duration::from_secs(5);
    let mut save = Clean;
    assert!(!save.is_unsaved());

    save.edit(later);
    save.edit(now);
    save.edit(later);
    assert_eq!(save, Dirty { due: now }, "edits share the first deadline");
    assert!(save.is_due(now) && save.is_unsaved());

    save.begin(1);
    assert_eq!(save, Saving { version: 1 });
    save.edit(later);
    assert_eq!(
        save,
        SavingDirty {
            version: 1,
            due: later
        }
    );
    assert!(!save.is_due(later), "one save at a time");
    assert!(!save.finish(7, true, now), "not the awaited save");
    assert!(save.finish(1, true, now));
    assert_eq!(save, Dirty { due: later });

    save.begin(2);
    assert_eq!(save, Saving { version: 2 });
    assert!(save.finish(2, true, now));
    assert_eq!(save, Clean);

    // A failed or lost save leaves everything to be saved, at the retry time.
    save.edit(now);
    save.begin(3);
    save.edit(now);
    assert!(save.finish(3, false, later));
    assert_eq!(save, Dirty { due: later });
    save.begin(4);
    save.abandon(later);
    assert_eq!(save, Dirty { due: later });
    save = Clean;
    save.abandon(now);
    assert_eq!(save, Clean, "nothing to retry");

    for ended in [Closed, Unavailable] {
        save = ended;
        save.edit(now);
        save.begin(5);
        save.abandon(now);
        assert_eq!(save, ended);
        assert!(!save.can_save() && !save.is_unsaved());
    }
}

#[test]
fn a_crashed_save_is_reported_and_retried_by_a_new_worker() {
    let dir = TempDir::new("library-crash");
    let file = dir.0.join("library.db");
    let mut state = State::with_library(Some(file.clone()));
    state.persistence.crash_next_saves(2);
    add_crate(&mut state, "Dubplates");
    // Another program's write must survive the recovery.
    LibraryDb::open(&file)
        .unwrap()
        .set_crate_tracks("Remote", &[])
        .unwrap();

    let mut delays = Vec::new();
    for _ in 0..2 {
        poll_until(&mut state, |state| state.persistence.save.is_saving());
        poll_until(&mut state, |state| !state.persistence.save.is_saving());
        assert!(
            state
                .status
                .contains("worker stopped (simulated crash). Trying again"),
            "{}",
            state.status
        );
        let SaveState::Dirty { due } = state.persistence.save else {
            panic!("the edit is unsaved: {:?}", state.persistence.save);
        };
        delays.push(due - Instant::now());
        state.poll_library_io();
        assert!(!state.persistence.save.is_saving(), "no immediate retry");
        state.persistence.save = SaveState::Dirty {
            due: Instant::now(),
        };
    }
    assert!(delays[0] > Duration::from_secs(1) && delays[1] > delays[0]);

    poll_until(&mut state, |state| {
        state.persistence.save == SaveState::Clean
    });
    assert_eq!(state.status, "Library saved.");
    assert_eq!(saved_crates(&file), ["Dubplates", "Remote"]);
}

#[test]
fn closing_saves_after_a_crash_and_reports_a_save_that_cannot_succeed() {
    let dir = TempDir::new("library-close");
    let file = dir.0.join("library.db");
    let mut state = State::with_library(Some(file.clone()));
    state.persistence.crash_next_saves(1);
    add_crate(&mut state, "Kept");
    poll_until(&mut state, |state| state.persistence.save.is_saving());
    // The worker is dying, or already dead, with this edit in flight.
    state.finish_library_save();
    assert_eq!(state.persistence.save, SaveState::Closed);
    assert_eq!(saved_crates(&file), ["Kept"]);
    drop(state);
    assert_eq!(saved_crates(&file), ["Kept"], "Drop must not save again");

    let mut state = State::with_library(Some(file.clone()));
    state.persistence.crash_next_saves(1);
    add_crate(&mut state, "Lost");
    drop(state);
    let state = State::with_library(Some(file.clone()));
    assert!(state.status.contains("were not saved"), "{}", state.status);
    drop(state);
    let state = State::with_library(Some(file));
    assert!(!state.status.contains("were not saved"), "reported once");
}

#[test]
fn closing_library_queue_flushes_latest_version() {
    let dir = TempDir::new("library-flush");
    let file = dir.0.join("library.db");
    let (db, baseline) = open_library(Some(file.clone())).unwrap();
    let store = Arc::new(Mutex::new(LibraryStore::new(db, baseline)));
    let worker = LibraryWorker::start(Some(store)).unwrap();
    for version in [1, 17] {
        let mut library = library::LibraryState::new();
        library
            .prepare
            .push(PathBuf::from(format!("{version}.wav")));
        let snapshot = LibrarySnapshot {
            library,
            ..Default::default()
        };
        worker
            .jobs
            .send(LibraryJob::Save(version, Box::new(snapshot)))
            .unwrap();
    }
    drop(worker.jobs);
    worker.handle.join().unwrap();
    for expected in [1, 17] {
        assert!(matches!(
            worker.results.recv(),
            Ok(LibraryResult::Saved(version, Ok(()))) if version == expected
        ));
    }
    let library = LibraryDb::open(&file).unwrap().load().unwrap().library;
    assert_eq!(library.prepare, [PathBuf::from("17.wav")]);
}

#[test]
fn validation_finishes_before_shutdown_barrier() {
    let worker = LibraryWorker::start(None).unwrap();
    let path = PathBuf::from("Cargo.toml");
    let expected = FileFingerprint::from_path(&path).unwrap();
    let missing = PathBuf::from("target/nonexistent-validation-test-track.flac");
    worker
        .jobs
        .send(LibraryJob::Validate(vec![
            (path, expected),
            (missing.clone(), expected),
        ]))
        .unwrap();
    worker.jobs.send(LibraryJob::Barrier).unwrap();
    let LibraryResult::Invalid(invalid) = worker.results.recv().unwrap() else {
        panic!()
    };
    assert_eq!(invalid, vec![(missing, expected)]);
    assert!(matches!(worker.results.recv(), Ok(LibraryResult::Barrier)));
    drop(worker.jobs);
    worker.handle.join().unwrap();
}
