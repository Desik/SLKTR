//! Held control regressions: letting go always lets go.

use super::*;

fn key(character: &str) -> KeyEvent {
    KeyEvent {
        key: Key::Text(character.into()),
        mods: rune::Mods::default(),
    }
}

fn press(state: &mut State, keys: &[&str]) {
    for name in keys {
        assert!(on_key(state, &key(name), &mut Tx::default()));
    }
}

fn release(state: &mut State, keys: &[&str]) {
    for name in keys {
        on_key_up(state, &key(name), &mut Tx::default());
    }
}

fn dual_deck_state() -> State {
    let mut state = State::new();
    state.settings.layout = LayoutMode::DualDeck;
    state
}

/// Which of echo punch, reverb punch, siren, Deck A nudge and Deck A's first kill are on.
fn held(state: &State) -> [bool; 5] {
    let on = |id| state.params.get(id) != 0.0;
    [
        on(ParamId::ECHO_PUNCH),
        on(ParamId::REVERB_PUNCH),
        on(ParamId::SIREN_TRIGGER),
        on(ParamId::DECK_NUDGES[0]),
        on(ParamId::BAND_KILL_MOMENTARIES[0][0]),
    ]
}

const KEYS: [&str; 5] = ["d", "f", "s", "[", "z"];

#[test]
fn held_controls_release_under_modals_learn_and_source_loss() {
    // P06 held keys released under modal.
    {
        let mut state = dual_deck_state();
        press(&mut state, &KEYS);
        assert_eq!(held(&state), [true; 5]);
        state.request_stop();
        release(&mut state, &KEYS);
        assert_eq!(held(&state), [false; 5], "released under the modal");
        state.resolve_stop(false);
        assert_eq!(held(&state), [false; 5]);

        press(&mut state, &KEYS);
        state.request_stop();
        state.resolve_stop(true);
        assert_eq!(held(&state), [false; 5], "STOP releases what is still held");
    }

    // P07 learn toggled while held.
    {
        let mut state = dual_deck_state();
        press(&mut state, &KEYS);
        state.toggle_midi_learn();
        release(&mut state, &KEYS);
        assert_eq!(held(&state), [false; 5]);
        assert_eq!(state.learn.armed(), None, "a release must not arm learn");
    }

    // P08 siren latch keyboard vs button.
    {
        let mut state = dual_deck_state();
        state.toggle_siren_latch();
        let keyboard = [(); 2].map(|()| {
            press(&mut state, &["s"]);
            release(&mut state, &["s"]);
            state.params.get_bool(ParamId::SIREN_TRIGGER)
        });
        let button = [(); 2].map(|()| {
            state.hold_with_pointer(HeldControl::Siren, true);
            state.hold_with_pointer(HeldControl::Siren, false);
            state.params.get_bool(ParamId::SIREN_TRIGGER)
        });
        assert_eq!(keyboard, [true, false]);
        assert_eq!(button, keyboard);
    }

    // A modifier held at release does not stick the control.
    {
        let mut state = dual_deck_state();
        let ctrl = rune::Mods {
            ctrl: true,
            ..Default::default()
        };
        let alt = rune::Mods {
            alt: true,
            ..Default::default()
        };
        // Rune reports Ctrl + a character as a command.
        for (key, mods) in [(Key::Command('d'), ctrl), (Key::Text("d".into()), alt)] {
            press(&mut state, &["d"]);
            assert!(state.params.get_bool(ParamId::ECHO_PUNCH));
            assert!(on_key_up(
                &mut state,
                &KeyEvent { key, mods },
                &mut Tx::default()
            ));
            assert!(!state.params.get_bool(ParamId::ECHO_PUNCH));
        }
    }

    // Losing one source releases only its holds.
    {
        let mut state = dual_deck_state();
        let tx = &mut Tx::default();
        // The built-in profile's echo and reverb punch pads.
        let note = |note, velocity| MidiEvent::Note {
            channel: 1,
            note,
            velocity,
        };
        assert!(state.handle_midi(note(29, 127), tx));
        assert!(state.handle_midi(note(30, 127), tx));
        press(&mut state, &["d", "z"]);

        state.release_window_holds();
        assert_eq!(held(&state), [true, true, false, false, false]);

        // Learn must not swallow the pad's release.
        state.toggle_midi_learn();
        state.learn.arm(ParamId::MASTER_GAIN);
        assert!(state.handle_midi(note(30, 0), tx));
        assert_eq!(held(&state), [true, false, false, false, false]);
        assert!(state.learn.armed().is_some());

        state.release_midi_holds();
        assert_eq!(held(&state), [false; 5]);
    }
}

#[test]
fn mic_ptt_always_releases() {
    // Mic ptt releases on focus loss global stop midi unplug and preset recall.
    {
        let mut state = dual_deck_state();
        let tx = &mut Tx::default();

        // Pointer hold activates PTT and releases on focus loss.
        state.hold_with_pointer(HeldControl::MicPtt, true);
        assert!(state.mic_ptt_active());
        assert!(state.engine.mic_ptt_held());
        state.release_window_holds();
        assert!(!state.mic_ptt_active());
        assert!(!state.engine.mic_ptt_held());

        // MIDI Learn binds MidiAction::MicPtt and releases cleanly on Note Off and unplug.
        let ptt_note = |velocity| MidiEvent::Note {
            channel: 1,
            note: 60,
            velocity,
        };
        state
            .mapping
            .learn_action_binding(MidiAction::MicPtt, ptt_note(127));
        assert!(state.handle_midi(ptt_note(127), tx));
        assert!(state.mic_ptt_active());
        assert!(state.engine.mic_ptt_held());
        assert!(state.handle_midi(ptt_note(0), tx));
        assert!(!state.mic_ptt_active());
        assert!(!state.engine.mic_ptt_held());

        // MIDI unplug releases held PTT.
        assert!(state.handle_midi(ptt_note(127), tx));
        assert!(state.mic_ptt_active());
        state.release_midi_holds();
        assert!(!state.mic_ptt_active());
        assert!(!state.engine.mic_ptt_held());

        // Preset recall keeps an OFF mic silent and releases any held PTT.
        state.params.set_bool(ParamId::MIC_ENABLED, false);
        state.hold_with_pointer(HeldControl::MicPtt, true);
        assert!(state.mic_ptt_active());
        let legacy = SoundPreset::from_json(
            r#"{"schema_version":1,"name":"Legacy","parameters":{"echo_feedback":0.55}}"#,
        )
        .unwrap();
        state.apply_preset(&legacy);
        assert!(!state.params.get_bool(ParamId::MIC_ENABLED));
        assert!(!state.mic_ptt_active());
        assert!(!state.engine.mic_ptt_held());

        // Global Stop releases held PTT.
        state.hold_with_pointer(HeldControl::MicPtt, true);
        assert!(state.mic_ptt_active());
        state.global_stop();
        assert!(!state.mic_ptt_active());
        assert!(!state.engine.mic_ptt_held());
    }

    // Mic ptt releases on modals overlays and panel hide.
    {
        let mut state = dual_deck_state();
        state.mic_visible = true;

        type OpenOverlay = fn(&mut State);
        let transitions: [(&str, OpenOverlay); 8] = [
            ("stop confirm modal", |s| s.ask(PendingModal::Stop)),
            ("exit confirm modal", |s| s.ask(PendingModal::Exit)),
            ("smart crate editor", State::open_smart_crate_modal_create),
            ("track tags editor", |s| {
                s.open_track_tag_modal(PathBuf::from("staged://track.wav"));
            }),
            ("settings popup", |s| {
                s.open_settings(crate::ui::settings::SettingsTab::About);
            }),
            ("header popover overlay", |s| {
                s.toggle_header_popover(HeaderPopover::Auto);
            }),
            ("dropdown overlay", |s| {
                s.toggle_dropdown(DropdownId::MicInput);
            }),
            ("library context menu", |s| {
                s.open_library_menu(LibraryMenu::Crate("Dub".into()), 0.0, 0.0);
            }),
        ];

        for (label, open) in transitions {
            state.modal = None;
            state.popover = None;
            state.hold_with_pointer(HeldControl::MicPtt, true);
            assert!(state.mic_ptt_active(), "{label}: setup failed");
            open(&mut state);
            assert!(
                !state.mic_ptt_active(),
                "{label}: MicPtt must release when opening"
            );
            assert!(
                !state.engine.mic_ptt_held(),
                "{label}: engine mic_ptt_held must clear"
            );
        }

        // Hiding the Mic strip while PTT is held releases PTT so an unmounted button cannot stick.
        state.modal = None;
        state.popover = None;
        state.mic_visible = true;
        state.hold_with_pointer(HeldControl::MicPtt, true);
        assert!(state.mic_ptt_active());
        state.toggle_mic_panel();
        assert!(!state.mic_visible);
        assert!(!state.mic_ptt_active());
        assert!(!state.engine.mic_ptt_held());
    }
}
