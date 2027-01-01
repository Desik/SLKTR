//! FILE / LIVE regressions. Capture is simulated: no test opens a microphone.

use super::*;
use crate::audio::capture::{CaptureHost, TestCallback, TestCaptureDevices};
use crate::audio::cpal_input::process_capture_block;
use crate::audio::dvs_bus::DvsSlotStatusBus;
use crate::audio::input::InputDeviceInfo;
use crate::audio::track::ENGINE_RATE;
use slktr_core::audio::dvs::{
    DvsDeckSettings, DvsMachineState, LfsrTable, LockState, SignalLossPolicy,
};
use slktr_core::audio::routing::{
    ChannelPair, DeviceCapabilities, DeviceRef, InputAssignment, InputMode,
};

fn dual_deck_state() -> State {
    let mut state = State::new();
    // Fields rather than `set_layout`, which writes the settings file.
    state.settings.layout = LayoutMode::DualDeck;
    state
}

#[test]
fn source_and_dvs_modes_open_inputs_without_starting_playback() {
    // P05 live standby survives preset resync.
    {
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

    // A playing deck stays paused after live.
    {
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
                assert_eq!(state.deck_source_live(0), live, "{}", state.status.en());
                assert_eq!(state.deck_input_status[0].device().is_some(), live);
                if live {
                    // The play key must not start the hidden file either.
                    state.toggle_play(0);
                }
                assert!(!state.engine.is_playing_deck(0), "live: {live}");
            }
        }
    }

    // DVS modes used to leave a FILE deck without any capture stream, and THRU without audio.
    {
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
            rate: ENGINE_RATE,
            capture_frames: 0.0,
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

    // Launching ignored the saved mode, so a deck saved in THRU stayed silent.
    {
        let (engine, _) =
            Engine::new_with_output(Arc::new(ParamStore::new()), Default::default(), true);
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
}

/// A timecode record at normal speed, fed to the deck's own capture stream block by block.
struct Turntable {
    callback: TestCallback,
    word: u32,
    phase: f64,
    /// Capture device rate the callback expects.
    rate: u32,
    /// Fractional capture frames to feed so the ring stays level after a rate change.
    capture_frames: f64,
}

impl Turntable {
    const FRAMES: usize = 256;

    /// Plays `blocks` blocks into the capture callback and through the mixer, and returns the
    /// loudest master sample. A lifted needle captures silence.
    fn play(&mut self, state: &State, blocks: usize, needle_down: bool) -> f32 {
        let format = DvsDeckSettings::default().format.format();
        let step = f64::from(format.carrier_hz) / f64::from(self.rate);
        let mut peak = 0.0_f32;
        for _ in 0..blocks {
            self.capture_frames +=
                Self::FRAMES as f64 * f64::from(self.rate) / f64::from(ENGINE_RATE);
            let frames = self.capture_frames.floor() as usize;
            self.capture_frames -= frames as f64;
            let mut input = vec![0.0_f32; frames * 2];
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

fn host_device(
    name: &str,
    id: &str,
    is_default: bool,
    channels: u16,
    sample_rate: u32,
) -> InputDeviceInfo {
    InputDeviceInfo {
        name: name.into(),
        is_default,
        id: Some(id.into()),
        channels,
        sample_rate,
    }
}

fn turntable_devices(rate: u32) -> Vec<InputDeviceInfo> {
    vec![
        host_device("Built-in Mic", "builtin", true, 2, ENGINE_RATE),
        host_device("Turntable", "turntable", false, 2, rate),
    ]
}

fn turntable_assignment() -> InputAssignment {
    InputAssignment {
        device: Some(DeviceRef::with_id("turntable", "Turntable")),
        pair: ChannelPair::CH_1_2,
        mode: InputMode::Dvs,
    }
}

fn tick(state: &mut State) {
    state.last_poll = -1.0;
    state.poll(1.0, &mut Tx::default());
    std::thread::sleep(Duration::from_millis(2));
}

fn locked_turntable(
    host: &TestCaptureDevices,
    settings: DvsDeckSettings,
) -> (State, Turntable, Arc<DvsSlotStatusBus>) {
    let mut state = dual_deck_state();
    state.engine.load_demo_deck(0).unwrap();
    state.engine.use_capture_host(host.host());
    state.engine.set_device_scan_for_test(Arc::new(Vec::new));
    state
        .engine
        .set_input_assignment(0, turntable_assignment())
        .unwrap();
    state.apply_dvs_settings(0, settings);
    state.engine.play_deck(0);
    let mut turntable = Turntable {
        callback: host.callback(),
        word: settings.format.format().seed,
        phase: 0.0,
        rate: ENGINE_RATE,
        capture_frames: 0.0,
    };
    turntable.play(&state, 200, true);
    let status = state.engine.dvs_read_handles().status[0].clone();
    assert_eq!(status.machine_state(), DvsMachineState::Locked);
    (state, turntable, status)
}

/// Waits through UI ticks until the controller sees the device list and reconnects the deck.
fn wait_for_reconnect(state: &mut State, host: &TestCaptureDevices, rate: u32) {
    host.set_devices(turntable_devices(rate));
    state.engine.request_device_scan();
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.engine.deck_input_state(0).device().is_none() {
        tick(state);
        assert!(Instant::now() < deadline, "turntable did not reconnect");
    }
    // The next tick runs poll_dvs_bus, which attaches the new ring at its own rate.
    tick(state);
    assert!(matches!(
        state.engine.deck_input_state(0),
        CaptureState::Open {
            sample_rate,
            ..
        } if sample_rate == rate
    ));
}

/// Waits until a background scan has told the controller the turntable is gone.
fn wait_for_loss(state: &mut State, host: &TestCaptureDevices) {
    host.set_devices(vec![]);
    host.lose_stream();
    tick(state);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !state.engine.cached_live_input_devices().is_empty() {
        tick(state);
        assert!(
            Instant::now() < deadline,
            "device list never lost the interface"
        );
    }
    tick(state);
    assert!(state.engine.deck_input_waiting(0));
}

#[test]
fn reconnected_devices_return_and_relock_only_as_allowed() {
    // Nothing called the restore step, so a reconnected interface stayed unused.
    {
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
        assert!(state.status.en().contains("SLKTR test interface"));
    }

    // Unplugging and replugging the turntable left an ABS deck in fallback forever.
    {
        let host = TestCaptureDevices::new(turntable_devices(ENGINE_RATE));
        let settings = DvsDeckSettings {
            mode: DvsMode::Abs,
            ..DvsDeckSettings::default()
        };
        let (mut state, mut turntable, status) = locked_turntable(&host, settings);
        let locked_pos = state.engine.position_deck_seconds(0);
        assert!(locked_pos > 0.0);

        wait_for_loss(&mut state, &host);
        turntable.play(&state, 250, true);
        let fallback_pos = state.engine.position_deck_seconds(0);
        assert_eq!(status.machine_state(), DvsMachineState::FallbackInt);
        assert!(fallback_pos > locked_pos);

        wait_for_reconnect(&mut state, &host, 44_100);
        assert_eq!(host.opens(), 2, "the returned interface opened once");
        assert!(
            state.status.en().contains("is back: Turntable"),
            "{}",
            state.status.en()
        );
        turntable.rate = 44_100;
        turntable.capture_frames = 0.0;
        turntable.play(&state, 300, true);

        assert_eq!(status.machine_state(), DvsMachineState::Locked);
        assert_eq!(
            state.engine.dvs_telemetry_snapshot(0).lock,
            LockState::Locked
        );
        let relocked_pos = state.engine.position_deck_seconds(0);
        assert!(
            relocked_pos > fallback_pos,
            "deck jumped back to {relocked_pos} from {fallback_pos}"
        );
        assert!(
            state.engine.is_playing_deck(0),
            "the deck stopped by itself"
        );
    }

    // AUTO RE-LOCK off: the input comes back, but the deck stays in fallback.
    {
        let host = TestCaptureDevices::new(turntable_devices(ENGINE_RATE));
        let settings = DvsDeckSettings {
            mode: DvsMode::Abs,
            auto_relock: false,
            ..DvsDeckSettings::default()
        };
        let (mut state, mut turntable, status) = locked_turntable(&host, settings);
        let locked_pos = state.engine.position_deck_seconds(0);

        wait_for_loss(&mut state, &host);
        turntable.play(&state, 250, true);
        let fallback_pos = state.engine.position_deck_seconds(0);
        assert_eq!(status.machine_state(), DvsMachineState::FallbackInt);
        assert!(fallback_pos > locked_pos);

        wait_for_reconnect(&mut state, &host, 44_100);
        turntable.rate = 44_100;
        turntable.capture_frames = 0.0;
        turntable.play(&state, 300, true);

        // The decoder reads the record again, but the deck waits for RE-LOCK.
        assert_eq!(status.machine_state(), DvsMachineState::FallbackInt);
        assert_eq!(
            state.engine.dvs_telemetry_snapshot(0).lock,
            LockState::Locked
        );
        assert!(
            state.engine.position_deck_seconds(0) > fallback_pos,
            "fallback transport stopped when the input returned"
        );
    }

    // Stop policy: the deck pauses on loss and does not start by itself when the input returns.
    {
        let host = TestCaptureDevices::new(turntable_devices(ENGINE_RATE));
        let settings = DvsDeckSettings {
            mode: DvsMode::Abs,
            on_signal_loss: SignalLossPolicy::Stop,
            auto_relock: false,
            ..DvsDeckSettings::default()
        };
        let (mut state, mut turntable, status) = locked_turntable(&host, settings);
        let locked_pos = state.engine.position_deck_seconds(0);

        wait_for_loss(&mut state, &host);
        turntable.play(&state, 250, true);
        let paused_pos = state.engine.position_deck_seconds(0);
        assert_eq!(status.machine_state(), DvsMachineState::Stopped);
        assert!(!state.engine.is_playing_deck(0));
        assert!(paused_pos > locked_pos);

        wait_for_reconnect(&mut state, &host, 44_100);
        turntable.rate = 44_100;
        turntable.capture_frames = 0.0;
        turntable.play(&state, 300, true);

        assert_eq!(status.machine_state(), DvsMachineState::Stopped);
        assert!(
            !state.engine.is_playing_deck(0),
            "the deck started by itself"
        );
        let stopped_pos = state.engine.position_deck_seconds(0);
        assert!(
            (stopped_pos - paused_pos).abs() < 0.001,
            "the stopped deck moved from {paused_pos} to {stopped_pos}"
        );
    }

    // An automatic input scan must run while a turntable waits and stop once it is back.
    {
        let host = TestCaptureDevices::new(vec![host_device(
            "Built-in Mic",
            "builtin",
            true,
            2,
            ENGINE_RATE,
        )]);
        let mut state = dual_deck_state();
        state.engine.use_capture_host(host.host());
        let _ = state.engine.set_input_assignment(0, turntable_assignment());
        state.apply_dvs_settings(
            0,
            DvsDeckSettings {
                mode: DvsMode::Abs,
                ..DvsDeckSettings::default()
            },
        );
        assert!(state.engine.deck_input_waiting(0));

        let scans = Arc::new(AtomicU64::new(0));
        let scan_count = scans.clone();
        state.engine.set_device_scan_for_test(Arc::new(move || {
            scan_count.fetch_add(1, Ordering::Relaxed);
            Vec::new()
        }));
        let started = Instant::now();
        while scans.load(Ordering::Relaxed) == 0 {
            tick(&mut state);
            assert!(started.elapsed() < Duration::from_secs(5), "never scanned");
        }
        for _ in 0..20 {
            tick(&mut state);
        }
        assert_eq!(scans.load(Ordering::Relaxed), 1, "scans are spaced out");

        host.set_devices(turntable_devices(ENGINE_RATE));
        state.engine.request_device_scan();
        let deadline = Instant::now() + Duration::from_secs(5);
        while state.engine.deck_input_state(0).device().is_none() {
            tick(&mut state);
            assert!(Instant::now() < deadline, "turntable did not reconnect");
        }
        let scans_after_reconnect = scans.load(Ordering::Relaxed);
        assert!(!state.engine.deck_input_waiting(0));
        for _ in 0..20 {
            tick(&mut state);
        }
        assert_eq!(
            scans.load(Ordering::Relaxed),
            scans_after_reconnect,
            "no scans when nothing waits"
        );
    }
}
