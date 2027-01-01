//! Library saving: the save states, a crashed worker, and the final save.

use super::library_io::{LibraryWorker, SaveState, check_files};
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
            state.status.en()
        );
        state.poll_library_io();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn reset_requires_a_snapshot_and_restore_never_resaves_the_old_library() {
    let dir = TempDir::new("library-maintenance");
    let file = dir.0.join("library.db");
    let backups = dir.0.join("backups");
    let mut state = State::with_library(Some(file.clone()));

    add_crate(&mut state, "Before reset");
    // A pending save is flushed on the worker, but an unusable backup destination stops reset.
    std::fs::write(&backups, b"not a directory").unwrap();
    state.reset_library();
    poll_until(&mut state, |state| !state.library_job_busy());
    assert!(
        state.status.en().starts_with("Library reset failed."),
        "{}",
        state.status.en()
    );
    assert_eq!(saved_crates(&file), ["Before reset"]);
    assert_eq!(state.library.custom_crates[0].name, "Before reset");
    std::fs::remove_file(&backups).unwrap();

    // The reset snapshot includes unsaved edits.
    add_crate(&mut state, "Still dirty");
    state.reset_library();
    poll_until(&mut state, |state| !state.library_job_busy());
    assert_eq!(state.status.en(), "Library reset.");
    assert!(state.library.custom_crates.is_empty());
    assert!(saved_crates(&file).is_empty());
    let snapshot = std::fs::read_dir(&backups)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    // Opening a database switches it to WAL, so read a copy and leave the backup as saved.
    let copy = dir.0.join("backup-copy.db");
    std::fs::copy(snapshot.join("library.db"), &copy).unwrap();
    assert_eq!(saved_crates(&copy), ["Before reset", "Still dirty"]);

    // Restore runs after both an already queued save and any newer edits.
    add_crate(&mut state, "Queued");
    state.persistence.save = SaveState::Dirty {
        due: Instant::now(),
    };
    state.poll_library_io();
    assert!(state.persistence.save.is_saving());
    add_crate(&mut state, "Dirty");
    state
        .start_library_restore(snapshot, |_, result| result.unwrap())
        .unwrap();
    // A file dialog that was open before the restore must not change the settings now.
    state.read_portable_settings(&dir.0.join("settings.json"));
    assert_eq!(
        state.status.en(),
        "Wait for the current library job to finish."
    );
    poll_until(&mut state, |state| !state.library_job_busy());
    assert_eq!(
        state
            .library
            .custom_crates
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["Before reset", "Still dirty"]
    );
    add_crate(&mut state, "Next save");
    drop(state);
    assert_eq!(
        saved_crates(&file),
        ["Before reset", "Next save", "Still dirty"]
    );
}

#[test]
fn audit_and_merge_run_as_library_jobs_and_closing_stops_an_audit() {
    let dir = TempDir::new("library-care");
    let tracks = [dir.wav("a.wav", 1), dir.wav("b.wav", 1)];
    let mut state = State::with_library(Some(dir.0.join("library.db")));
    state.handle_file_drop(DropTarget::LibraryTable, &tracks);
    poll_until(&mut state, |state| !state.library_job_busy());
    assert_eq!(state.library.entries.len(), 2, "{}", state.status.en());

    state.care_audit();
    poll_until(&mut state, |state| !state.care.auditing);
    assert!(
        state.care.status.en().contains("complete. Checked 2 of 2"),
        "{}",
        state.care.status.en()
    );

    // Each result opens the tracks behind it.
    use crate::library_care::ListKind;
    state.open_settings(crate::ui::settings::SettingsTab::Library);
    let lost = dir.wav("lost.wav", 2);
    state.handle_file_drop(DropTarget::LibraryTable, std::slice::from_ref(&lost));
    poll_until(&mut state, |state| !state.library_job_busy());
    std::fs::remove_file(&lost).unwrap();
    state.care_scan();
    poll_until(&mut state, |state| !state.library_job_busy());
    assert_eq!(state.care_count(ListKind::Missing), Some(1));
    assert_eq!(state.care_count(ListKind::Duplicates), Some(1));
    state.care_open_list(ListKind::Missing);
    let list = state.care_review().unwrap();
    assert_eq!(list.rows.len(), 1);
    assert_eq!(list.rows[0].name.en(), "lost");
    assert_eq!(list.rows[0].note.en(), "File not found");
    state.care_open_list(ListKind::Duplicates);
    assert_eq!(state.care_review().unwrap().rows.len(), 2);

    // A track that left the library after the scan is not listed.
    state.close_editor();
    state.library.entries.retain(|entry| entry.path != lost);
    state.schedule_library_save();
    state.care_open_list(ListKind::Missing);
    let list = state.care_review().unwrap();
    assert!(list.rows.is_empty() && !list.enabled);
    state.close_editor();

    // Untagged copies that were both audited still merge, and both files stay.
    state.care_merge();
    poll_until(&mut state, |state| !state.library_job_busy());
    assert!(
        state.care_review().is_some_and(|review| review.enabled),
        "{}",
        state.care.status.en()
    );
    state.care_select(1);
    poll_until(&mut state, |state| !state.library_job_busy());
    assert!(state.care_review().unwrap().rows[1].selected);
    state.care_apply();
    poll_until(&mut state, |state| !state.library_job_busy());
    assert_eq!(state.library.entries.len(), 1, "{}", state.care.status.en());
    assert_eq!(state.library.entries[0].path, tracks[1]);
    assert!(tracks.iter().all(|path| path.is_file()));

    state.care_audit();
    state.finish_library_save();
    assert!(!state.care.auditing);
    assert!(
        state.care.status.en().contains("stopped"),
        "{}",
        state.care.status.en()
    );
}

#[test]
fn backup_page_lists_backups_and_refuses_a_damaged_one() {
    let dir = TempDir::new("backup-page");
    let mut state = State::with_library(Some(dir.0.join("library.db")));
    let page = crate::ui::settings::SettingsTab::Backup;
    let listed = |state: &State| state.care.backups.as_ref().map(Vec::len);
    state.open_settings(page);
    poll_until(&mut state, |state| listed(state) == Some(0));

    // A finished backup shows up while the page stays open.
    let place = dir.0.join("place");
    std::fs::create_dir(&place).unwrap();
    state.settings.backup_folders = vec![place.clone()];
    state
        .start_library_backup(place.clone(), false, |_, result| drop(result.unwrap()))
        .unwrap();
    poll_until(&mut state, |state| listed(state) == Some(1));
    let backup = state.care.backups.as_ref().unwrap()[0].path.clone();

    state.preview_care_restore(backup.clone());
    poll_until(&mut state, |state| !state.library_job_busy());
    assert!(state.care_review().is_some_and(|review| review.enabled));
    state.close_editor();

    std::fs::write(backup.join("library.db"), b"damaged").unwrap();
    state.preview_care_restore(backup);
    poll_until(&mut state, |state| !state.library_job_busy());
    assert!(state.care.failed && state.care_review().is_none());

    // Its drive goes away. The page forgets the backup, but SLKTR does not forget the folder.
    state.close_settings();
    std::fs::rename(&place, dir.0.join("away")).unwrap();
    state.poll_library_io();
    state.open_settings(page);
    poll_until(&mut state, |state| listed(state) == Some(0));
    assert_eq!(state.settings.backup_folders, std::slice::from_ref(&place));

    // Restored settings can be older than that folder.
    let older = AppSettings {
        backup_folders: vec![dir.0.join("older")],
        ..AppSettings::default()
    };
    state.adopt_restored_settings(older);
    assert_eq!(state.settings.backup_folders, [dir.0.join("older"), place]);
}

#[test]
fn bulk_drop_does_not_apply_when_the_pre_import_flush_fails() {
    let dir = TempDir::new("bulk-drop-backup-failure");
    let file = dir.0.join("library.db");
    let tracks = [dir.wav("a.wav", 1), dir.wav("b.wav", 1)];
    let mut state = State::with_library(Some(file));
    add_crate(&mut state, "Pending edit");
    state.persistence.crash_next_saves(1);
    state.handle_file_drop(DropTarget::LibraryTable, &tracks);
    poll_until(&mut state, |state| !state.library_job_busy());
    assert!(
        state.status.en().starts_with("Track import cancelled:"),
        "{}",
        state.status.en()
    );
    assert!(state.library.entries.is_empty());
    assert!(state.persistence.save.is_unsaved());
    assert!(!dir.0.join("backups").exists());
}

#[test]
fn library_saves_survive_crashes_and_shutdown() {
    // Save states follow edits and the worker.
    {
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

    // A crashed save is reported and retried by a new worker.
    {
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
                    .en()
                    .contains("worker stopped (simulated crash). Trying again"),
                "{}",
                state.status.en()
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
        assert_eq!(state.status.en(), "Library saved.");
        assert_eq!(saved_crates(&file), ["Dubplates", "Remote"]);
    }

    // Closing saves after a crash and reports a save that cannot succeed.
    {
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
        assert!(
            state.status.en().contains("were not saved"),
            "{}",
            state.status.en()
        );
        drop(state);
        let state = State::with_library(Some(file));
        assert!(
            !state.status.en().contains("were not saved"),
            "reported once"
        );
    }

    // Closing library queue flushes latest version.
    {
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

    // Validation finishes before shutdown barrier.
    {
        let worker = LibraryWorker::start(None).unwrap();
        let path = PathBuf::from("Cargo.toml");
        let expected = FileFingerprint::from_path(&path).unwrap();
        let missing = PathBuf::from("target/nonexistent-validation-test-track.flac");
        worker
            .jobs
            .send(LibraryJob::Validate(vec![
                (path, expected),
                (missing, expected),
            ]))
            .unwrap();
        worker.jobs.send(LibraryJob::Barrier).unwrap();
        let LibraryResult::Invalid(invalid) = worker.results.recv().unwrap() else {
            panic!()
        };
        assert!(invalid.is_empty());
        assert!(matches!(worker.results.recv(), Ok(LibraryResult::Barrier)));
        drop(worker.jobs);
        worker.handle.join().unwrap();
    }
}

#[test]
fn missing_files_are_reported_and_keep_their_data() {
    // Validation ignores missing files and keeps their analysis.
    {
        let dir = TempDir::new("library-validate");
        let gone = dir.0.join("gone.flac");
        let changed = dir.0.join("changed.flac");
        std::fs::write(&changed, b"old").unwrap();
        let changed_fingerprint = FileFingerprint::from_path(&changed).unwrap();
        std::fs::write(&changed, b"newer bytes").unwrap();
        let gone_fingerprint = FileFingerprint {
            size: 1234,
            modified_unix_ms: Some(55),
        };
        let mut analysis = TrackAnalysisCache::new();
        let mut track = TrackAnalysis::new(gone_fingerprint);
        track.hot_cues.push(HotCue {
            index: 0,
            position_seconds: 1.5,
            label: Some("Drop".into()),
            color: None,
        });
        analysis.insert(gone.clone(), gone_fingerprint, track);

        let worker = LibraryWorker::start(None).unwrap();
        worker
            .jobs
            .send(LibraryJob::Validate(vec![
                (gone.clone(), gone_fingerprint),
                (changed.clone(), changed_fingerprint),
            ]))
            .unwrap();
        let LibraryResult::Invalid(invalid) = worker.results.recv().unwrap() else {
            panic!()
        };
        assert_eq!(invalid, vec![(changed, changed_fingerprint)]);
        // The app invalidates only what Validate reports; a missing file is not reported.
        for (path, expected) in invalid {
            if analysis.is_current(&path, expected) {
                analysis.invalidate(&path);
            }
        }
        let kept = analysis
            .get(&gone)
            .expect("missing file keeps its analysis");
        assert_eq!(kept.hot_cues.len(), 1);
        assert_eq!(kept.hot_cues[0].label.as_deref(), Some("Drop"));
        drop(worker.jobs);
        worker.handle.join().unwrap();
    }

    // Check files reports only missing paths.
    {
        let dir = TempDir::new("library-check-files");
        let present = dir.0.join("present.wav");
        let gone = dir.0.join("gone.wav");
        std::fs::write(&present, b"data").unwrap();
        let missing = check_files(vec![present.clone(), gone.clone()])
            .unwrap()
            .recv()
            .unwrap();
        assert_eq!(missing, vec![gone]);
    }
}

/// Renders what the audience hears, without a sound device, and looks at it like the app does.
fn listen(state: &mut State, seconds: f64) {
    let mut output = vec![0.0; 2_048];
    let end = state.engine.rendered_seconds() + seconds;
    while state.engine.rendered_seconds() < end {
        state.engine.render_stopped(&mut output);
        state.count_plays();
    }
}

#[test]
fn a_heard_track_is_saved_once_and_clearing_the_marks_keeps_it() {
    let dir = TempDir::new("library-plays");
    let file = dir.0.join("library.db");
    let songs = [dir.tone("one.wav", 20), dir.tone("two.wav", 20)];
    let history = |song: &Path| {
        use slktr_core::exchange::{ExportSelection, export_library};
        let db = LibraryDb::open(&file).unwrap();
        let library = export_library(&db, "Test", &ExportSelection::Everything, &|| false);
        let tracks = library.unwrap().tracks;
        let track = tracks.iter().find(|track| track.path == song).unwrap();
        track.plays.map(|plays| (plays.count, plays.last))
    };
    let mut state = State::with_library(Some(file.clone()));
    state.settings.layout = LayoutMode::DualDeck;
    state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
    state.settings.record_track_seconds = 2;
    state.add_crate_files_for(0, songs.to_vec());
    poll_until(&mut state, |state| {
        state.persistence.save == SaveState::Clean
    });
    let load = |state: &mut State, song: &Path| {
        // A playing deck refuses a load.
        state.engine.pause_deck(0);
        state.load_track(0, song.to_owned());
        state.wait_for_deck_loads();
        assert_eq!(state.deck_track_paths[0].as_deref(), Some(song));
        state.engine.play_deck(0);
    };

    load(&mut state, &songs[0]);
    listen(&mut state, 1.0);
    state.engine.pause_deck(0);
    listen(&mut state, 3.0);
    poll_until(&mut state, |state| !state.library_job_busy());
    assert_eq!(history(&songs[0]), None, "one second is no play");

    state.engine.play_deck(0);
    listen(&mut state, 4.0);
    state.mark_playing_tracks();
    assert!(state.library.is_played(&songs[0]));
    // The same song again, with no other song between, is still the same play.
    load(&mut state, &songs[0]);
    listen(&mut state, 4.0);
    load(&mut state, &songs[1]);
    state.clear_played();
    assert!(!state.library.is_played(&songs[0]), "AutoDJ can pick it");
    drop(state);

    let (count, last) = history(&songs[0]).unwrap();
    assert_eq!(count, 1);
    assert!(last > Some(1_700_000_000));
    assert_eq!(history(&songs[1]), None, "loaded, not heard");

    // The marks end with the session, so old plays never hold AutoDJ back.
    let state = State::with_library(Some(file.clone()));
    assert_eq!(state.played_count(), 0);
    drop(state);
    assert_eq!(history(&songs[0]), Some((1, last)));
}
