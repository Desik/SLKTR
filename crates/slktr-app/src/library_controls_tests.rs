//! What the DJ does with library tracks: loading, the Enter target, the auto loop key, PLAYED,
//! BPM halving and RELINK.

use super::*;
use crate::deck_load_tests::TempDir;

fn state_with(paths: &[&PathBuf]) -> State {
    let mut state = State::new();
    use_library(&mut state, paths);
    state
}

fn use_library(state: &mut State, paths: &[&PathBuf]) {
    // Fields rather than `set_layout`, which writes the settings file.
    state.settings.layout = LayoutMode::DualDeck;
    state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
    state.library_visible = true;
    state.add_crate_files_for(0, paths.iter().map(|path| (*path).clone()).collect());
}

fn poll_until(state: &mut State, what: &str, done: impl Fn(&State) -> bool) {
    let started = Instant::now();
    while !done(state) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{what}: {}",
            state.status
        );
        state.poll(started.elapsed().as_secs_f64(), &mut Tx::default());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn row_of(state: &State, path: &Path) -> usize {
    (0..state.library_view_cache.rows.len())
        .find(|&row| state.library_path(row).as_deref() == Some(path))
        .expect("the track is listed")
}

fn press(state: &mut State, key: Key, shift: bool) -> bool {
    let mods = rune::Mods {
        shift,
        ..rune::Mods::default()
    };
    let event = KeyEvent { key, mods };
    let mut tx = Tx::default();
    on_key_capture(state, &event, &mut tx) || on_key(state, &event, &mut tx)
}

#[test]
fn picking_a_track_loads_it_paused_on_the_right_deck() {
    // Gap 1. A track could start by surprise during a set.
    {
        let dir = TempDir::new("load-paused");
        let (first, second) = (dir.wav("first.wav", 2), dir.wav("second.wav", 2));
        type Pick = fn(&mut State, &Path);
        let picks: [(&str, Pick); 7] = [
            ("button or menu", |state, path| {
                state.load_track(0, path.to_path_buf());
            }),
            ("Enter", |state, path| {
                state.library_selected_row = Some(row_of(state, path));
                assert!(press(state, Key::Enter, false));
            }),
            ("MIDI", |state, path| {
                state.library_selected_row = Some(row_of(state, path));
                state.perform_midi_action(MidiAction::CrateLoadSelected, &mut Tx::default());
            }),
            ("queue", |state, path| {
                state.library.prepare = vec![path.to_path_buf()];
                state.queue_load_to_deck(0, 0);
            }),
            ("library drag", |state, path| {
                let payload = TrackDragPayload::LibraryTrack {
                    path: path.to_path_buf(),
                    title: "Dragged".into(),
                };
                state.handle_track_drop(payload, TrackDropTarget::DeckA);
            }),
            ("desktop drop", |state, path| {
                state.handle_file_drop(DropTarget::Deck(0), &[path.to_path_buf()]);
            }),
            ("double-click", |state, path| {
                state.load_library_double_click(path.to_path_buf());
            }),
        ];
        for (name, pick) in picks {
            let mut state = state_with(&[&first, &second]);
            pick(&mut state, &first);
            state.wait_for_deck_loads();
            // The demo track is on Deck A, so a double-click chooses the empty deck.
            let deck = usize::from(name == "double-click");
            let loaded = state.deck_track_paths[deck].as_ref();
            assert_eq!(loaded, Some(&first), "{name}");
            assert!(!state.engine.is_playing_deck(deck), "{name} started it");
            assert!(!state.library.is_played(&first), "{name} marked it PLAYED");

            // Onto a playing deck: ask first, then stop the deck and wait.
            if name != "double-click" {
                state.engine.play_deck(0);
                pick(&mut state, &second);
                assert!(state.pending_deck_drop().is_some(), "{name} did not ask");
                state.confirm_pending_deck_drop();
                state.wait_for_deck_loads();
                assert_eq!(state.deck_track_paths[0].as_ref(), Some(&second), "{name}");
                assert!(!state.engine.is_playing_deck(0), "{name} started the deck");
            }
        }

        // PREV and NEXT are the exception.
        let mut state = state_with(&[&first, &second]);
        state.request_next_track(0).expect("a track follows");
        state.wait_for_deck_loads();
        assert!(state.engine.is_playing_deck(0));
    }

    // Gap 4. The target shown is the deck that `Enter` uses, whatever changed it.
    {
        let dir = TempDir::new("enter-target");
        let tracks = [1, 2, 3, 4].map(|n| dir.wav(&format!("{n}.wav"), 2));
        let playlist = dir.0.join("set.m3u");
        std::fs::write(&playlist, "1.wav\n2.wav\n").unwrap();
        for wanted in 0..2 {
            let mut state = state_with(&tracks.each_ref());
            state.select_crate_deck(wanted);
            let enter = |state: &mut State, after: &str, path: &PathBuf| {
                let shown = state.active_crate_deck();
                assert_eq!(shown, wanted, "after {after}");
                let other = state.deck_track_paths[1 - shown].clone();
                state.library_selected_row = Some(row_of(state, path));
                press(state, Key::Enter, false);
                state.wait_for_deck_loads();
                assert_eq!(
                    state.deck_track_paths[shown].as_ref(),
                    Some(path),
                    "{after}"
                );
                assert_eq!(state.deck_track_paths[1 - shown], other, "{after}");
            };
            enter(&mut state, "a click on the target", &tracks[0]);
            state.load_track(1 - wanted, tracks[1].clone());
            state.wait_for_deck_loads();
            enter(&mut state, "a load on the other deck", &tracks[2]);
            state.import_crate_file(playlist.clone());
            poll_until(&mut state, "import", |state| !state.crate_import_busy());
            state.library_select_sidebar(track_meta::LibrarySidebarSelection::AllTracks);
            enter(&mut state, "an import", &tracks[3]);
            state.add_crate_folder(dir.0.clone());
            poll_until(&mut state, "scan", |state| {
                !state.crate_scanning.contains(&true)
            });
            enter(&mut state, "a scan", &tracks[0]);

            // With one deck on screen, the visible one counts.
            state.settings.layout = LayoutMode::SingleDeck;
            state.visible_single_deck = 1 - wanted;
            assert_eq!(state.active_crate_deck(), 1 - wanted);
        }
    }

    // Gap 3. `N` is the auto loop; it was the only letter without a job.
    {
        let dir = TempDir::new("auto-loop-key");
        let path = dir.wav("loop.wav", 8);
        let mut state = state_with(&[&path]);
        let mut analysis = TrackAnalysis::new(FileFingerprint::from_path(&path).unwrap());
        analysis.set_bpm(120.0, 1.0);
        analysis.beat_grid = BeatGrid::constant(120.0, 0.0);
        state
            .analysis_cache
            .insert(path.clone(), analysis.fingerprint, analysis);
        for deck in 0..2 {
            state.load_track(deck, path.clone());
        }
        state.wait_for_deck_loads();
        let loops = |state: &State| ParamId::DECK_LOOP_ABS.map(|id| state.params.get_bool(id));
        let n = || Key::Text("n".into());

        assert!(press(&mut state, n(), false));
        assert_eq!(loops(&state), [true, false], "{}", state.status);
        assert!(press(&mut state, Key::Text("N".into()), true));
        assert_eq!(loops(&state), [true, true], "{}", state.status);
        assert!(press(&mut state, n(), false));
        assert_eq!(loops(&state), [false, true]);
        // The whole-track loop has its own keys.
        assert!(
            !ParamId::DECK_LOOPS
                .iter()
                .any(|&id| state.params.get_bool(id))
        );

        state.ask(PendingModal::Stop);
        press(&mut state, n(), false);
        assert_eq!(loops(&state), [false, true], "a dialog owns the keyboard");
        state.resolve_stop(false);

        state.settings.layout = LayoutMode::SingleDeck;
        state.visible_single_deck = 1;
        press(&mut state, n(), false);
        assert_eq!(loops(&state), [false, false], "the deck on screen");
    }
}

#[test]
fn library_edits_keep_track_data() {
    // Gap 30. AutoDJ skips played tracks, so only tracks that really played may count.
    {
        let dir = TempDir::new("played");
        let (one, two) = (dir.wav("one.wav", 30), dir.wav("two.wav", 30));
        let mut state = state_with(&[&one, &two]);
        state.load_track(0, one.clone());
        state.wait_for_deck_loads();
        state.mark_playing_tracks();
        assert_eq!(state.played_count(), 0, "loading is not playing");

        state.engine.play_deck(0);
        state.mark_playing_tracks();
        assert!(state.library.is_played(&one));
        state.engine.pause_deck(0);
        state.load_track(0, two.clone());
        state.wait_for_deck_loads();
        state.engine.play_deck(0);
        state.mark_playing_tracks();
        assert_eq!(state.played_count(), 2);

        state.clear_played();
        assert!(!state.library.is_played(&one));
        assert!(state.library.is_played(&two), "still playing");
    }

    // Gap 7. The menu acts on the library rows, not on the hidden crate selection.
    {
        let dir = TempDir::new("bpm-choice");
        let file = dir.0.join("library.db");
        let tracks = ["a.wav", "b.wav", "c.wav"].map(|name| dir.wav(name, 1));
        let mut state = State::with_library(Some(file.clone()));
        use_library(&mut state, &tracks.each_ref());
        for path in &tracks[..2] {
            let mut analysis = TrackAnalysis::new(FileFingerprint::from_path(path).unwrap());
            analysis.set_bpm(140.0, 1.0);
            state
                .analysis_cache
                .insert(path.clone(), analysis.fingerprint, analysis);
        }
        assert_eq!(state.library_bpm_multiplier(&tracks[2]), None);
        state.library_set_bpm_multiplier(&tracks[1..], BpmMultiplier::Half);
        let row = state.library_row_view(row_of(&state, &tracks[1])).unwrap();
        assert_eq!(row.bpm_text, "70", "{}", state.status);
        assert!(state.flush_library_save_now(), "{}", state.status);
        let saved = LibraryDb::open(&file).unwrap().load().unwrap().analysis;
        let stored = |path| saved.get(path).map(|analysis| analysis.bpm_multiplier);
        assert_eq!(stored(&tracks[0]), Some(BpmMultiplier::Normal));
        assert_eq!(stored(&tracks[1]), Some(BpmMultiplier::Half));
        assert_eq!(stored(&tracks[2]), None);
    }

    // Gap 2. A folder moved on disk: nothing the DJ made may be lost, before or after RELINK.
    {
        let dir = TempDir::new("relink-folder");
        let (before, after) = (dir.0.join("before"), dir.0.join("after"));
        std::fs::create_dir_all(&before).unwrap();
        std::fs::create_dir_all(&after).unwrap();
        let place = |name: &str| {
            let path = before.join(name);
            std::fs::rename(dir.wav(name, 1), &path).unwrap();
            path
        };
        let (kept, lost) = (place("kept.wav"), place("lost.wav"));
        let file = dir.0.join("library.db");
        let mut state = State::with_library(Some(file.clone()));
        use_library(&mut state, &[&kept, &lost]);
        let mut analysis = TrackAnalysis::new(FileFingerprint::from_path(&kept).unwrap());
        analysis.set_bpm(140.0, 1.0);
        analysis.tags = vec!["steppers".into()];
        analysis.hot_cues = vec![HotCue {
            position_seconds: 0.5,
            ..HotCue::default()
        }];
        state
            .analysis_cache
            .insert(kept.clone(), analysis.fingerprint, analysis);
        state.library.prepare = vec![lost.clone(), kept.clone()];
        state.library_action(LibraryAction::CreateCrate("Dubs".into()));
        state
            .library
            .add_tracks_to_crate("Dubs", vec![kept.clone()]);
        state.save_crate();

        state.library_select_sidebar(track_meta::LibrarySidebarSelection::AllTracks);

        let moved = after.join("kept.wav");
        std::fs::rename(&kept, &moved).unwrap();
        std::fs::remove_file(&lost).unwrap();
        // A rescan used to throw the cues away here.
        state.validate_analysis_cache_under(&before);
        state.start_file_check();
        poll_until(&mut state, "file check", |state| {
            state.file_check.is_none() && state.library.is_file_missing(&kept)
        });
        assert!(state.analysis_cache.get(&kept).is_some());
        assert!(
            state
                .library_row_view(row_of(&state, &kept))
                .unwrap()
                .missing
        );

        state.relink_missing(after.clone());
        poll_until(&mut state, "relink", |state| state.relink_job.is_none());
        assert_eq!(
            state.status,
            "Relinked 1 track(s). 1 not found in that folder."
        );
        assert!(
            !state
                .library_row_view(row_of(&state, &moved))
                .unwrap()
                .missing
        );
        assert!(
            state
                .library_row_view(row_of(&state, &lost))
                .unwrap()
                .missing
        );

        assert!(state.flush_library_save_now(), "{}", state.status);
        let saved = LibraryDb::open(&file).unwrap().load().unwrap();
        let cues = |analysis: &TrackAnalysis| (analysis.hot_cues.len(), analysis.tags.len());
        assert_eq!(saved.analysis.get(&moved).map(cues), Some((1, 1)));
        assert!(saved.analysis.get(&kept).is_none());
        assert_eq!(saved.library.prepare, [lost.clone(), moved.clone()]);
        assert_eq!(
            saved.library.custom_crates[0].tracks,
            std::slice::from_ref(&moved)
        );
        let paths: Vec<_> = saved.library.entries.iter().map(|e| &e.path).collect();
        assert_eq!(paths, [&moved, &lost]);
    }
}
