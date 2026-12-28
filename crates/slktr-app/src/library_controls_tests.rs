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

/// Gap 1. A track could start by surprise during a set.
#[test]
fn every_way_to_pick_a_track_loads_it_paused() {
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
