//! FILE / LIVE regressions. Capture is simulated: no test opens a microphone.

use super::*;

fn dual_deck_state() -> State {
    let mut state = State::new();
    // Fields rather than `set_layout`, which writes the settings file.
    state.settings.layout = LayoutMode::DualDeck;
    state
}

#[test]
fn p05_live_standby_survives_preset_resync() {
    let mut state = dual_deck_state();
    state.set_deck_source(0, true);
    assert!(state.deck_live_is_on(0) && !state.engine.deck_input_muted(0));
    state.toggle_live_enabled(0);
    state.sync_live_input_mutes();
    assert!(!state.deck_live_is_on(0));
    assert!(state.engine.deck_input_muted(0));

    state.apply_factory_preset(1);
    assert!(!state.deck_live_is_on(0));
    assert!(state.engine.deck_input_muted(0), "recalling a sound preset");

    // MUTE pressed before OFF is still there after ON, and a fresh LIVE starts audible.
    state.toggle_live_enabled(0);
    state.toggle_live_mute(0);
    state.toggle_live_enabled(0);
    state.toggle_live_enabled(0);
    assert!(state.deck_live_is_on(0) && state.engine.deck_input_muted(0));
    state.set_deck_source(0, false);
    assert!(!state.engine.deck_input_muted(0));
    state.set_deck_source(0, true);
    assert!(state.deck_live_is_on(0) && !state.engine.deck_input_muted(0));
}

#[test]
fn a_playing_deck_stays_paused_after_live() {
    let mut state = dual_deck_state();
    state.engine.load_demo_deck(0).unwrap();

    // From the UI, then as a preset or MIDI does it: by writing the parameter.
    for direct in [false, true] {
        state.engine.play_deck(0);
        assert!(state.engine.is_playing_deck(0));
        for live in [true, false] {
            if direct {
                state.params.set_bool(ParamId::DECK_SOURCES[0], live);
                state.last_poll = -1.0;
                state.poll(1.0, &mut Tx::default());
            } else {
                state.set_deck_source(0, live);
            }
            assert_eq!(state.deck_source_live(0), live, "{}", state.status);
            assert_eq!(state.deck_input_status[0].device().is_some(), live);
            if live {
                // The play key must not start the hidden file either.
                state.toggle_play(0);
            }
            assert!(!state.engine.is_playing_deck(0), "live: {live}");
        }
    }
}
