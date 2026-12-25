//! FILE / LIVE regressions. Capture is simulated: no test opens a microphone.

use super::*;
use crate::audio::capture::{CaptureHost, TestCallback};
use crate::audio::cpal_input::process_capture_block;
use crate::audio::track::ENGINE_RATE;
use slktr_core::audio::dvs::{DvsDeckSettings, DvsMachineState, LfsrTable, LockState};
use slktr_core::audio::routing::{ChannelPair, DeviceCapabilities, InputAssignment, InputMode};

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

/// A timecode record at normal speed, fed to the deck's own capture stream block by block.
struct Turntable {
    callback: TestCallback,
    word: u32,
    phase: f64,
}

impl Turntable {
    const FRAMES: usize = 256;

    /// Plays `blocks` blocks into the capture callback and through the mixer, and returns the
    /// loudest master sample. A lifted needle captures silence.
    fn play(&mut self, state: &State, blocks: usize, needle_down: bool) -> f32 {
        let format = DvsDeckSettings::default().format.format();
        let step = f64::from(format.carrier_hz) / f64::from(ENGINE_RATE);
        let mut peak = 0.0_f32;
        for _ in 0..blocks {
            let mut input = [0.0; Self::FRAMES * 2];
            for frame in input
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .filter(|_| needle_down)
            {
                let level = if self.word & 1 != 0 { 0.5 } else { 0.25 };
                let (sin, cos) = (self.phase * std::f64::consts::TAU).sin_cos();
                *frame = [(level * cos) as f32, (level * sin) as f32];
                self.phase += step;
                if self.phase >= 1.0 {
                    self.phase -= 1.0;
                    self.word = LfsrTable::step_forward(self.word, format.bits, format.taps);
                }
            }
            if let Some(processor) = self.callback.lock().unwrap().as_mut() {
                process_capture_block(processor, &input);
            }
            let mut output = [0.0; Self::FRAMES * 2];
            state.engine.render_stopped(&mut output);
            peak = output
                .iter()
                .fold(peak, |peak, sample| peak.max(sample.abs()));
        }
        peak
    }
}

/// DVS modes used to leave a FILE deck without any capture stream, and THRU without audio.
#[test]
fn a_file_deck_opens_its_turntable_for_timecode_and_thru() {
    let mut state = dual_deck_state();
    state.engine.load_demo_deck(0).unwrap();
    let (host, callback) = CaptureHost::driven_by_test();
    state.engine.use_capture_host(host);
    let input = InputAssignment::default();
    state.engine.set_input_assignment(0, input).unwrap();
    state.apply_dvs_settings(0, DvsDeckSettings::default());
    let mut turntable = Turntable {
        callback,
        word: DvsDeckSettings::default().format.format().seed,
        phase: 0.0,
    };
    state.engine.play_deck(0);
    let status = state.engine.dvs_read_handles().status[0].clone();

    for mode in [DvsMode::Abs, DvsMode::Rel] {
        state.apply_dvs_settings(
            0,
            DvsDeckSettings {
                mode,
                ..DvsDeckSettings::default()
            },
        );
        // The UI tick follows the source parameters. It must not take the deck to LIVE.
        state.engine.poll_live_inputs();
        assert!(state.engine.deck_input_state(0).device().is_some());
        assert!(!state.deck_source_live(0));
        assert!(state.engine.is_playing_deck(0), "{mode:?} paused the deck");

        let before = state.engine.position_deck_seconds(0);
        turntable.play(&state, 200, true);
        assert_eq!(status.machine_state(), DvsMachineState::Locked, "{mode:?}");
        let telemetry = state.engine.dvs_telemetry_snapshot(0);
        assert_eq!(telemetry.lock, LockState::Locked, "{mode:?}");
        assert!(state.engine.position_deck_seconds(0) > before);
    }

    let thru = DvsDeckSettings {
        mode: DvsMode::Thru,
        ..DvsDeckSettings::default()
    };
    state.apply_dvs_settings(0, thru);
    state.engine.poll_live_inputs();
    assert!(!state.deck_source_live(0));
    turntable.play(&state, 100, true);
    let parked = state.engine.position_deck_seconds(0);
    let heard = turntable.play(&state, 100, true);
    assert!(heard > 0.05, "THRU is silent: {heard}");
    assert_eq!(state.engine.position_deck_seconds(0), parked);
    turntable.play(&state, 400, false);
    let lifted = turntable.play(&state, 50, false);
    assert!(lifted < heard * 0.1, "that was not the record: {lifted}");

    state.apply_dvs_settings(0, DvsDeckSettings::default());
    assert_eq!(state.engine.deck_input_state(0), CaptureState::Off);
}

/// Launching ignored the saved mode, so a deck saved in THRU stayed silent.
#[test]
fn saved_dvs_modes_open_their_inputs_at_launch() {
    let (engine, _) =
        Engine::new_with_output(Arc::new(ParamStore::new()), None, PhonesOutput::Off, true);
    let mut settings = AppSettings::default();
    settings.dvs[1].mode = DvsMode::Thru;
    settings.audio_routing.decks[1].pair = ChannelPair::CH_1_2;
    // A mode left behind by an older session must not open Deck A.
    settings.audio_routing.decks[0].mode = InputMode::Dvs;
    dvs::restore_inputs(&engine, &mut settings);

    assert_eq!(engine.deck_input_state(0), CaptureState::Off);
    assert!(
        engine.deck_input_state(1).device().is_some(),
        "{:?}",
        engine.deck_input_state(1)
    );
    assert!(!engine.deck_source_live(1));
    let modes = [0, 1].map(|deck| settings.audio_routing.decks[deck].mode);
    assert_eq!(modes, [InputMode::Live, InputMode::Thru]);
}

/// Nothing called the restore step, so a reconnected interface stayed unused.
#[test]
fn the_tick_returns_to_a_reconnected_output() {
    static SCANS: AtomicU64 = AtomicU64::new(0);
    let mut state = dual_deck_state();
    state
        .engine
        .switch_output_device(Some("SLKTR test interface".into()));
    assert_ne!(state.engine.audio_hotplug_state(), HotplugState::Ready);
    state.output_status.clear();
    state.engine.list_outputs_with(|| {
        SCANS.fetch_add(1, Ordering::Relaxed);
        Vec::new()
    });

    let tick = |state: &mut State| {
        state.last_poll = -1.0;
        state.poll(1.0, &mut Tx::default());
        std::thread::sleep(Duration::from_millis(2));
    };
    let started = Instant::now();
    while SCANS.load(Ordering::Relaxed) == 0 {
        tick(&mut state);
        assert!(started.elapsed() < Duration::from_secs(5), "never scanned");
    }
    for _ in 0..20 {
        tick(&mut state);
    }
    assert!(state.output_status.is_empty(), "there is nothing to reopen");
    assert_eq!(SCANS.load(Ordering::Relaxed), 1, "scans are spaced out");

    state.engine.list_outputs_with(|| {
        vec![DeviceCapabilities {
            id: "slktr-test-interface".into(),
            name: "SLKTR test interface".into(),
            host: "test".into(),
            input_channels: 0,
            output_channels: 2,
            default_input: false,
            default_output: false,
            sample_rates: vec![ENGINE_RATE],
            buffer_frames_min: None,
            buffer_frames_max: None,
        }]
    });
    // No such hardware exists, so the attempt falls back again. The new note proves it was made.
    while state.output_status.is_empty() {
        tick(&mut state);
        assert!(started.elapsed() < Duration::from_secs(10), "never tried");
    }
    assert!(state.output_status.contains("SLKTR test interface"));
    assert!(state.status.contains("SLKTR test interface"));
}
