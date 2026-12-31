//! The bus over real named pipes (Windows) and Unix sockets.

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use slktr_ipc::protocol::*;
use slktr_ipc::{
    Endpoint, IpcClient, IpcError, IpcServer, MAX_CONNECTIONS, MAX_FRAME_BYTES, RequestHandler,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Longest any single wait may take before the test is considered hung.
const HANG: Duration = Duration::from_secs(10);

fn endpoint() -> Endpoint {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    Endpoint::new(&format!("slktr-it-{}-{n}", std::process::id())).unwrap()
}

fn serve(handler: impl RequestHandler) -> (IpcServer, Endpoint) {
    let endpoint = endpoint();
    let server = IpcServer::start(endpoint.clone(), Arc::new(handler)).unwrap();
    (server, endpoint)
}

fn pong(version: &str) -> Reply {
    Reply::Ping(PingResult {
        version: version.into(),
        pid: std::process::id(),
    })
}

fn ack_all(_: Command) -> Result<Reply, RpcError> {
    Ok(Reply::ACK)
}

fn connect(endpoint: &Endpoint) -> IpcClient {
    IpcClient::connect(endpoint).unwrap()
}

fn raw_call(client: &mut IpcClient, method: &str, params: Value) -> Result<Value, IpcError> {
    client.call_raw(method, params, HANG)
}

fn ping(client: &mut IpcClient) -> Result<Value, IpcError> {
    raw_call(client, "app.ping", Value::Null)
}

fn rpc_code<T: std::fmt::Debug>(result: Result<T, IpcError>) -> i32 {
    match result {
        Err(IpcError::Rpc(error)) => error.code,
        other => panic!("expected an RPC error, got {other:?}"),
    }
}

/// Fails instead of hanging when `body` blocks.
fn within<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> T {
    let (done, result) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = done.send(body());
    });
    match result.recv_timeout(HANG) {
        Ok(value) => value,
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            std::panic::resume_unwind(worker.join().unwrap_err())
        }
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("blocked for {HANG:?}"),
    }
}

/// A connection that can send frames `IpcClient` refuses to. Reads and writes must alternate:
/// a synchronous pipe handle serializes them.
#[cfg(windows)]
type RawStream = std::fs::File;
#[cfg(unix)]
type RawStream = std::os::unix::net::UnixStream;

struct Raw(BufReader<RawStream>);

impl Raw {
    fn connect(endpoint: &Endpoint) -> Self {
        let started = Instant::now();
        loop {
            #[cfg(windows)]
            let stream = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(format!(r"\\.\pipe\{}", endpoint.address()));
            #[cfg(unix)]
            let stream = RawStream::connect(endpoint.address());
            match stream {
                Ok(stream) => return Self(BufReader::new(stream)),
                // Windows: every pipe instance is busy until the next accept.
                Err(error) => assert!(started.elapsed() < Duration::from_secs(2), "{error}"),
            }
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        self.0.get_mut().write_all(bytes).unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.0.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("{error}: {line:?}"))
    }
}

fn status(deck: DeckId) -> DeckStatusResult {
    let n = deck.index() as u64 + 1;
    let a = deck == DeckId::A;
    DeckStatusResult {
        deck,
        source: if a {
            DeckSource::File
        } else {
            DeckSource::Live
        },
        loading: a,
        is_playing: !a,
        playhead_samples: 48_000 * n,
        playhead_seconds: n as f64,
        sample_rate: 48_000,
        duration_seconds: 100.5 * n as f64,
        playback_rate: 1.0 + n as f32 / 100.0,
        bpm: a.then_some(140.25),
        key: a.then(|| "Am".into()),
        title: Some(format!("title {n} \u{e9}\n\"quoted\"")),
        artist: a.then(|| "artist".into()),
        path_key: Some(format!(r"c:\music\{n}.wav")),
        loop_active: a,
        loop_beats: a.then_some(4.0),
        sync: a,
        master: !a,
        quantize: a,
        load_error: None,
        dvs: a.then_some(DvsDeckSummary {
            mode: DvsMode::Abs,
            effective_mode: DvsMode::Rel,
            lock: DvsLockState::Locked,
            riaa: true,
        }),
        mixer: Some(DeckMixerStatus {
            gain_db: if a { 3.5 } else { -2.0 },
            volume_db: if a { -8.0 } else { 0.0 },
            bands: if a {
                vec![
                    BandStatus {
                        name: "SUB".into(),
                        stored_db: 10.0,
                        playing_db: 6.0,
                        killed: true,
                    },
                    BandStatus {
                        name: "LOW".into(),
                        stored_db: -3.0,
                        playing_db: -3.0,
                        killed: false,
                    },
                ]
            } else {
                vec![]
            },
            headphone_cue: a,
            live: LiveInputStatus {
                riaa: !a,
                hpf_hz: 35.0,
                width_percent: 100.0,
                buffer_ms: 20.0,
            },
        }),
    }
}

fn mic_status() -> MicStatusResult {
    MicStatusResult {
        enabled: true,
        device: Some("USB Mic".into()),
        active_device: Some("USB Mic".into()),
        capture_state: MicCaptureKind::Open,
        capture_error: None,
        gain_db: -3.5,
        hpf_hz: 90.0,
        eq_low_db: 1.5,
        eq_high_db: -1.0,
        mute: false,
        ptt_active: false,
        talkover_enabled: true,
        talkover_depth_db: -12.0,
        talkover_threshold_db: -28.0,
        talkover_duck_db: 4.5,
        talkover_active: true,
        echo_send: 0.3,
        reverb_send: 0.2,
        pitch_st: -4.0,
        voice_filter: 0.6,
        peak_level: 0.65,
        rms_level: 0.35,
    }
}

fn fx_status() -> FxStatusResult {
    FxStatusResult {
        echo: EchoStatus {
            enabled: true,
            time_ms: 375.0,
            sync: true,
            division: EchoDivision::DottedEighth,
            feedback: 0.6,
            tone: 0.55,
            filter_hz: 4_000.0,
            saturation: 0.35,
            ping_pong: true,
            to_reverb_send: 0.25,
            return_level: 0.75,
            echo_time_mode: EchoTimeMode::Clean,
        },
        reverb: ReverbStatus {
            enabled: true,
            kind: ReverbKind::Spring,
            decay: 0.65,
            damping: 0.4,
            tone: 0.5,
            pre_delay_ms: 18.0,
            return_level: 0.55,
        },
        master_return: FxReturnStatus {
            level: 0.9,
            hpf_hz: 100.0,
            kill: false,
        },
        sends: FxSendsStatus {
            deck_a: FxSendPair {
                echo: 0.25,
                reverb: 0.1,
            },
            deck_b: FxSendPair {
                echo: 0.3,
                reverb: 0.15,
            },
            mic: FxSendPair {
                echo: 0.2,
                reverb: 0.1,
            },
            siren: FxSendPair {
                echo: 0.4,
                reverb: 0.2,
            },
        },
    }
}

fn audio_devices() -> AudioDevicesResult {
    AudioDevicesResult {
        generation: 3,
        devices: vec![AudioDevice {
            id: "wasapi:1".into(),
            name: "Interface".into(),
            host: "WASAPI".into(),
            input_channels: 4,
            output_channels: 6,
            default_input: false,
            default_output: true,
            sample_rates: vec![44_100, 48_000],
            buffer_frames_min: Some(64),
            buffer_frames_max: None,
        }],
    }
}

fn audio_status() -> AudioStatusResult {
    AudioStatusResult {
        running: true,
        output: Some("Interface".into()),
        output_id: Some("wasapi:1".into()),
        system_default: Some(true),
        engine_sample_rate: 48_000,
        device_sample_rate: 44_100,
        buffer_frames: Some(256),
        output_latency_ms: Some(5.5),
        full_duplex: true,
        booth_gain_db: -3.5,
        routes: vec![OutputRoute {
            bus: "cue".into(),
            device: None,
            device_id: None,
            pair: "3/4".into(),
            active: true,
        }],
        inputs: vec![InputRoute {
            slot: "deck_a".into(),
            device: Some("Interface".into()),
            device_id: Some("wasapi:1".into()),
            pair: "1/2".into(),
            mode: "live".into(),
            sample_rate: Some(44_100),
            active: true,
        }],
        hotplug: HotplugState::Fallback,
        device_generation: 3,
        xruns: 2,
        last_error: Some("device lost".into()),
    }
}

fn dvs_deck(deck: DeckId) -> DvsDeckStatus {
    DvsDeckStatus {
        deck,
        mode: DvsMode::Abs,
        effective_mode: DvsMode::Int,
        format: DvsTimecodeFormat::TraktorMk2,
        riaa: true,
        input_gain_db: 12.5,
        threshold_db: -48.0,
        lead_in_seconds: 2.5,
        lead_in_offset_secs: 12.5,
        swap_channels: true,
        on_signal_loss: DvsSignalLossPolicy::FallbackInt,
        hold_ms: 250,
        auto_relock: true,
        lock: DvsLockState::Acquiring,
        signal_quality: 0.75,
        calibration: DvsCalibrationState::Measuring,
    }
}

fn dvs_status() -> DvsStatusResult {
    DvsStatusResult {
        dvs_enabled: true,
        deck_a: dvs_deck(DeckId::A),
        deck_b: dvs_deck(DeckId::B),
    }
}

fn dvs_calibration(deck: DeckId) -> DvsCalibrateResult {
    DvsCalibrateResult {
        deck,
        state: DvsCalibrationState::Complete,
        recommended_gain_db: Some(6.5),
        recommended_threshold_db: Some(-42.0),
        phase_error_deg: None,
        signal_quality: Some(0.9),
    }
}

fn dvs_telemetry(params: DvsTelemetryParams) -> DvsTelemetryResult {
    DvsTelemetryResult {
        deck: params.deck,
        sequence: 42,
        effective_mode: DvsMode::Rel,
        lock: DvsLockState::Locked,
        signal_quality: 0.98,
        level_left_db: -12.25,
        level_right_db: -12.5,
        rpm: -33.5,
        rate: -1.005,
        pitch_percent: 0.5,
        timecode_seconds: Some(61.125),
        raw_timecode_seconds: Some(73.625),
        phase_radians: 1.5,
        phase_error: -0.01,
        dropped_frames: 3,
        relocks: 2,
        scope: vec![[-0.123_456_79, 0.987_654_3]; usize::from(params.scope_points)],
    }
}

fn midi_status() -> MidiStatusResult {
    serde_json::from_value(json!({
        "input_port": "Mixer", "wanted_input_port": null, "input_status": "connected",
        "output_port": null, "wanted_output_port": "Lights", "output_status": "missing",
        "feedback_enabled": true, "soft_takeover": false, "active_preset": "Club",
        "binding_count": 40, "led_rule_count": 1, "dropped_in": 0, "dropped_out": 2,
        "learn_active": false
    }))
    .unwrap()
}

fn midi_learn() -> MidiLearnStatusResult {
    serde_json::from_value(json!({
        "active": true, "armed_target": "param:x", "last_mapped_target": "action:play:a",
        "last_mapped_source": "CC 19", "saved": true, "timeout_remaining_ms": 9500
    }))
    .unwrap()
}

fn midi_presets() -> MidiPresetListResult {
    serde_json::from_value(json!({
        "active": "Club",
        "presets": [
            {"name": "Default", "builtin": true, "description": "Any controller",
             "binding_count": 1, "led_rule_count": 0},
            {"name": "Club", "builtin": false, "binding_count": 40, "led_rule_count": 1}
        ]
    }))
    .unwrap()
}

fn midi_monitor() -> MidiMonitorResult {
    MidiMonitorResult {
        latest: 8,
        missed: 2,
        events: vec![
            MidiMonitorEvent {
                number: 6,
                source: "ch1:cc19".into(),
                value: 127,
                target: Some("param:deck_a_fader".into()),
                before: Some(-60.0),
                after: Some(0.0),
                waiting: false,
            },
            MidiMonitorEvent {
                number: 7,
                source: "ch1:cc16".into(),
                value: 10,
                target: Some("param:deck_a_echo_send".into()),
                before: Some(0.5),
                after: Some(0.5),
                waiting: true,
            },
            MidiMonitorEvent {
                number: 8,
                source: "ch2:pitch_bend".into(),
                value: 8192,
                target: None,
                before: None,
                after: None,
                waiting: false,
            },
        ],
    }
}

fn midi_targets() -> MidiTargetsResult {
    MidiTargetsResult {
        targets: vec![
            MidiTarget {
                source: "any:cc1".into(),
                target: "param:crossfader".into(),
                relative: false,
            },
            MidiTarget {
                source: "ch2:cc10".into(),
                target: "param:deck_a_pitch".into(),
                relative: true,
            },
            MidiTarget {
                source: "any:pitch_bend".into(),
                target: "action:play_pause".into(),
                relative: false,
            },
        ],
    }
}

fn update_status() -> UpdateStatusResult {
    UpdateStatusResult {
        current_version: "0.2.0".into(),
        latest_version: Some("v0.3.0".into()),
        release_url: Some("https://github.com/desik/slktr/releases/tag/v0.3.0".into()),
        update_available: true,
        checking: false,
        last_checked_unix: Some(1),
        check_for_updates: true,
    }
}

fn app_settings() -> AppSettingsResult {
    AppSettingsResult {
        tooltip_mode: TooltipMode::Simple,
        locale: Locale::Es,
        isolator_mode: IsolatorMode::Club,
    }
}

fn app_status() -> AppStatusResult {
    AppStatusResult {
        pid: 4242,
        version: "9.9.9".into(),
        mode: AppMode {
            console: ConsoleKind::Dj,
            layout: LayoutKind::DualDeck,
        },
        tooltip_mode: TooltipMode::Simple,
        locale: Locale::Es,
        audio_running: true,
        master_deck: Some(DeckId::B),
        crossfader: -0.25,
        deck_a: status(DeckId::A),
        deck_b: status(DeckId::B),
        mic: Some(MicSummary {
            enabled: true,
            mute: false,
            ptt_active: false,
            capture_state: MicCaptureKind::Open,
            talkover_enabled: true,
            talkover_active: true,
            talkover_duck_db: 4.5,
            peak_level: 0.65,
            rms_level: 0.35,
        }),
        fx: Some(FxSummary {
            echo_enabled: true,
            echo_sync: true,
            echo_ping_pong: true,
            reverb_enabled: true,
            reverb_kind: ReverbKind::Spring,
            return_level: 0.9,
            return_hpf_hz: 100.0,
            return_kill: false,
        }),
        audio: Some(audio_status()),
        update: Some(update_status()),
        built: Some("2026-12-28 19:12".into()),
        recording: Some(true),
        auto_dj: Some(true),
        enter_deck: Some(DeckId::A),
        cue_split: Some(true),
    }
}

#[test]
fn every_method_round_trips_and_rejections_keep_the_client_usable() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let (_server, endpoint) = serve(move |command: Command| {
        log.lock().unwrap().push(command.clone());
        Ok(match command {
            Command::AppPing(_) => pong("9.9.9"),
            Command::UpdateStatus(_) | Command::UpdateCheck(_) => Reply::Update(update_status()),
            Command::AppStatus(_) => Reply::AppStatus(Box::new(app_status())),
            Command::AppSettings(_) | Command::AppSet(_) => Reply::AppSettings(app_settings()),
            Command::DeckStatus(p) => Reply::DeckStatus(Box::new(status(p.deck))),
            Command::MicStatus(_) | Command::MicSet(_) => Reply::MicStatus(Box::new(mic_status())),
            Command::FxStatus(_) | Command::FxSet(_) => Reply::FxStatus(Box::new(fx_status())),
            Command::AudioDevices(_) => Reply::AudioDevices(audio_devices()),
            Command::AudioStatus(_) | Command::AudioSet(_) => {
                Reply::AudioStatus(Box::new(audio_status()))
            }
            Command::DvsStatus(_) => Reply::DvsStatus(Box::new(dvs_status())),
            Command::MidiPorts(_) => Reply::MidiPorts(MidiPortsResult {
                inputs: vec!["Mixer".into()],
                outputs: vec!["Lights".into()],
            }),
            Command::MidiStatus(_) | Command::MidiSet(_) | Command::MidiPresetLoad(_) => {
                Reply::MidiStatus(Box::new(midi_status()))
            }
            Command::MidiLearnStart(_)
            | Command::MidiLearnCancel(_)
            | Command::MidiLearnBind(_)
            | Command::MidiLearnStatus(_) => Reply::MidiLearnStatus(Box::new(midi_learn())),
            Command::MidiPresetList(_) => Reply::MidiPresetList(midi_presets()),
            Command::MidiPresetSave(p) => Reply::MidiPresetSave(MidiPresetSaveResult {
                name: p.name.clone(),
                binding_count: 40,
                led_rule_count: 1,
            }),
            Command::MidiMonitor(_) => Reply::MidiMonitor(midi_monitor()),
            Command::MidiTargets(_) => Reply::MidiTargets(midi_targets()),
            Command::RecordStart(_) | Command::RecordStop(_) | Command::RecordStatus(_) => {
                Reply::RecordStatus(record_status())
            }
            Command::RecordMarker(_) => Reply::RecordMarker(RecordMarkerResult {
                number: 1,
                seconds: 2.5,
            }),
            Command::DvsSet(p) => Reply::DvsDeck(Box::new(dvs_deck(p.deck))),
            Command::DvsCalibrate(p) => Reply::DvsCalibrate(dvs_calibration(p.deck)),
            Command::DvsTelemetry(p) => Reply::DvsTelemetry(Box::new(dvs_telemetry(p))),
            Command::DeckCue(p) if p.deck == DeckId::B => {
                return Err(RpcError::rejected("Deck B says no"));
            }
            _ => Reply::ACK,
        })
    });
    let mut client = connect(&endpoint);

    let ping = client.call::<AppPing>(&NoParams {}).unwrap();
    assert_eq!(
        (ping.version.as_str(), ping.pid),
        ("9.9.9", std::process::id())
    );
    assert_eq!(
        client.call::<AppStatus>(&NoParams {}).unwrap(),
        app_status()
    );
    assert_eq!(
        client.call::<AppSettings>(&NoParams {}).unwrap(),
        app_settings()
    );
    assert_eq!(
        client
            .call::<AppSet>(&AppSetParams {
                tooltip_mode: Some(TooltipMode::Simple),
                locale: Some(Locale::Es),
                isolator_mode: Some(IsolatorMode::Club),
            })
            .unwrap(),
        app_settings()
    );
    for deck in [DeckId::A, DeckId::B] {
        let params = DeckParams { deck };
        assert_eq!(client.call::<DeckStatus>(&params).unwrap(), status(deck));
    }
    assert_eq!(
        client.call::<MicStatus>(&NoParams {}).unwrap(),
        mic_status()
    );
    assert_eq!(
        client
            .call::<MicSet>(&MicSetParams {
                gain_db: Some(-3.5),
                mute: Some(false),
                ..Default::default()
            })
            .unwrap(),
        mic_status()
    );
    assert_eq!(client.call::<FxStatus>(&NoParams {}).unwrap(), fx_status());
    assert_eq!(
        client
            .call::<FxSet>(&FxSetParams {
                echo_ping_pong: Some(true),
                reverb_kind: Some(ReverbKind::Room),
                ..Default::default()
            })
            .unwrap(),
        fx_status()
    );

    assert_eq!(
        client
            .call::<AudioDevices>(&AudioDevicesParams { refresh: true })
            .unwrap(),
        audio_devices()
    );
    assert_eq!(
        client.call::<AudioStatus>(&AudioStatusParams {}).unwrap(),
        audio_status()
    );
    assert_eq!(
        client
            .call::<AudioSet>(&AudioSetParams {
                booth_gain_db: Some(-3.5),
                ..Default::default()
            })
            .unwrap(),
        audio_status()
    );

    assert_eq!(
        client.call::<DvsStatus>(&NoParams {}).unwrap(),
        dvs_status()
    );
    assert_eq!(
        client
            .call::<DvsSet>(&DvsSetParams {
                riaa: Some(true),
                ..DvsSetParams::new(DeckId::B)
            })
            .unwrap(),
        dvs_deck(DeckId::B)
    );
    assert_eq!(
        client
            .call::<DvsCalibrate>(&DvsCalibrateParams {
                deck: DeckId::A,
                action: DvsCalibrateAction::Start,
            })
            .unwrap(),
        dvs_calibration(DeckId::A)
    );
    // The largest scope has to fit in one frame.
    for scope_points in [0, MAX_DVS_SCOPE_POINTS] {
        let params = DvsTelemetryParams {
            deck: DeckId::A,
            scope_points,
        };
        assert_eq!(
            client.call::<DvsTelemetry>(&params).unwrap(),
            dvs_telemetry(params)
        );
    }

    assert_eq!(
        client
            .call::<MidiPorts>(&MidiPortsParams { refresh: true })
            .unwrap()
            .outputs,
        ["Lights"]
    );
    assert_eq!(
        client.call::<MidiStatus>(&NoParams {}).unwrap(),
        midi_status()
    );
    let params = MidiSetParams {
        soft_takeover: Some(true),
        ..Default::default()
    };
    assert_eq!(client.call::<MidiSet>(&params).unwrap(), midi_status());
    let params = MidiLearnStartParams {
        target: "param:x".into(),
        timeout_ms: Some(5000),
    };
    assert_eq!(
        client.call::<MidiLearnStart>(&params).unwrap(),
        midi_learn()
    );
    assert_eq!(
        client.call::<MidiLearnCancel>(&NoParams {}).unwrap(),
        midi_learn()
    );
    let params = MidiLearnBindParams {
        target: "param:x".into(),
        note: Some(1),
        ..Default::default()
    };
    assert_eq!(client.call::<MidiLearnBind>(&params).unwrap(), midi_learn());
    assert_eq!(
        client.call::<MidiLearnStatus>(&NoParams {}).unwrap(),
        midi_learn()
    );
    assert_eq!(
        client.call::<UpdateStatus>(&NoParams {}).unwrap(),
        update_status()
    );
    assert_eq!(
        client.call::<UpdateCheck>(&NoParams {}).unwrap(),
        update_status()
    );
    assert_eq!(
        client.call::<MidiPresetList>(&NoParams {}).unwrap(),
        midi_presets()
    );
    let params = MidiPresetLoadParams {
        name: "Club".into(),
    };
    assert_eq!(
        client.call::<MidiPresetLoad>(&params).unwrap(),
        midi_status()
    );
    let params = MidiPresetSaveParams {
        name: "Club".into(),
        overwrite: true,
    };
    assert_eq!(client.call::<MidiPresetSave>(&params).unwrap().name, "Club");
    assert_eq!(
        client
            .call::<MidiMonitor>(&MidiMonitorParams { after: Some(5) })
            .unwrap(),
        midi_monitor()
    );
    assert_eq!(
        client.call::<MidiTargets>(&NoParams {}).unwrap(),
        midi_targets()
    );

    let a = DeckParams { deck: DeckId::A };
    let deck = json!({"deck": "a"});
    let double = Command::DeckInstantDouble(InstantDoubleParams::onto(DeckId::B));
    let calls = [
        ("app.ping", json!({}), Command::AppPing(NoParams {})),
        ("app.status", Value::Null, Command::AppStatus(NoParams {})),
        (
            "app.settings",
            Value::Null,
            Command::AppSettings(NoParams {}),
        ),
        (
            "app.set",
            json!({"tooltip_mode": "simple", "locale": "es", "isolator_mode": "club"}),
            Command::AppSet(AppSetParams {
                tooltip_mode: Some(TooltipMode::Simple),
                locale: Some(Locale::Es),
                isolator_mode: Some(IsolatorMode::Club),
            }),
        ),
        (
            "update.status",
            Value::Null,
            Command::UpdateStatus(NoParams {}),
        ),
        (
            "update.check",
            Value::Null,
            Command::UpdateCheck(NoParams {}),
        ),
        ("deck.status", deck.clone(), Command::DeckStatus(a)),
        (
            "deck.load",
            json!({"deck": "b", "path_key_or_path": "x.wav"}),
            Command::DeckLoad(DeckLoadParams {
                deck: DeckId::B,
                path_key_or_path: "x.wav".into(),
            }),
        ),
        ("deck.play", deck.clone(), Command::DeckPlay(a)),
        ("deck.pause", deck.clone(), Command::DeckPause(a)),
        ("deck.toggle_play", deck.clone(), Command::DeckTogglePlay(a)),
        ("deck.cue", deck, Command::DeckCue(a)),
        (
            "deck.beat_jump",
            json!({"deck": "a", "beats": -8}),
            Command::DeckBeatJump(BeatJumpParams {
                deck: DeckId::A,
                beats: -8,
            }),
        ),
        (
            "deck.instant_double",
            json!({"from_deck": "a", "to_deck": "b"}),
            double.clone(),
        ),
        ("deck.instant_double", json!({"target_deck": "b"}), double),
        (
            "library.reload",
            Value::Null,
            Command::LibraryReload(NoParams {}),
        ),
        ("mic.status", Value::Null, Command::MicStatus(NoParams {})),
        (
            "mic.set",
            json!({"enabled": true, "gain_db": -6.0, "hpf_hz": 90.0}),
            Command::MicSet(MicSetParams {
                enabled: Some(true),
                gain_db: Some(-6.0),
                hpf_hz: Some(90.0),
                ..Default::default()
            }),
        ),
        ("fx.status", Value::Null, Command::FxStatus(NoParams {})),
        (
            "fx.set",
            json!({"echo_division": "1/8d", "reverb_kind": "spring", "return_kill": true}),
            Command::FxSet(FxSetParams {
                echo_division: Some(EchoDivision::DottedEighth),
                reverb_kind: Some(ReverbKind::Spring),
                return_kill: Some(true),
                ..Default::default()
            }),
        ),
        (
            "audio.devices",
            Value::Null,
            Command::AudioDevices(AudioDevicesParams { refresh: false }),
        ),
        (
            "audio.status",
            Value::Null,
            Command::AudioStatus(AudioStatusParams {}),
        ),
        (
            "audio.set",
            json!({"output_device": "Interface", "cue_pair": "3/4", "booth_pair": "off", "force": true}),
            Command::AudioSet(AudioSetParams {
                output_device: Some("Interface".into()),
                cue_pair: Some("3/4".into()),
                booth_pair: Some("off".into()),
                force: Some(true),
                ..Default::default()
            }),
        ),
        ("dvs.status", Value::Null, Command::DvsStatus(NoParams {})),
        (
            "dvs.set",
            json!({
                "deck": "b", "dvs_enabled": true, "mode": "thru", "format": "serato_cd",
                "on_signal_loss": "stop", "lead_in_offset_secs": 12.5,
            }),
            Command::DvsSet(DvsSetParams {
                dvs_enabled: Some(true),
                mode: Some(DvsMode::Thru),
                format: Some(DvsTimecodeFormat::SeratoCd),
                on_signal_loss: Some(DvsSignalLossPolicy::Stop),
                lead_in_offset_secs: Some(12.5),
                ..DvsSetParams::new(DeckId::B)
            }),
        ),
        (
            "dvs.calibrate",
            json!({"deck": "a"}),
            Command::DvsCalibrate(DvsCalibrateParams {
                deck: DeckId::A,
                action: DvsCalibrateAction::Start,
            }),
        ),
        (
            "dvs.calibrate",
            json!({"deck": "b", "action": "reset"}),
            Command::DvsCalibrate(DvsCalibrateParams {
                deck: DeckId::B,
                action: DvsCalibrateAction::Reset,
            }),
        ),
        (
            "dvs.telemetry",
            json!({"deck": "a"}),
            Command::DvsTelemetry(DvsTelemetryParams {
                deck: DeckId::A,
                scope_points: 0,
            }),
        ),
        (
            "midi.ports",
            Value::Null,
            Command::MidiPorts(MidiPortsParams { refresh: false }),
        ),
        ("midi.status", Value::Null, Command::MidiStatus(NoParams {})),
        (
            "midi.set",
            json!({"input_port": "", "feedback_enabled": false}),
            Command::MidiSet(MidiSetParams {
                input_port: Some(String::new()),
                feedback_enabled: Some(false),
                ..Default::default()
            }),
        ),
        (
            "midi.learn_start",
            json!({"target": "param:x"}),
            Command::MidiLearnStart(MidiLearnStartParams {
                target: "param:x".into(),
                timeout_ms: None,
            }),
        ),
        (
            "midi.learn_cancel",
            Value::Null,
            Command::MidiLearnCancel(NoParams {}),
        ),
        (
            "midi.learn_bind",
            json!({"target": "param:x", "channel": 1, "cc": 19, "fourteen_bit": true, "relative": "twos_complement", "sensitivity": 0.5}),
            Command::MidiLearnBind(MidiLearnBindParams {
                target: "param:x".into(),
                channel: Some(1),
                cc: Some(19),
                fourteen_bit: Some(true),
                relative: Some(MidiRelativeEncoding::TwosComplement),
                sensitivity: Some(0.5),
                ..Default::default()
            }),
        ),
        (
            "midi.learn_status",
            Value::Null,
            Command::MidiLearnStatus(NoParams {}),
        ),
        (
            "midi.preset_list",
            Value::Null,
            Command::MidiPresetList(NoParams {}),
        ),
        (
            "midi.preset_load",
            json!({"name": "Club"}),
            Command::MidiPresetLoad(MidiPresetLoadParams {
                name: "Club".into(),
            }),
        ),
        (
            "midi.preset_save",
            json!({"name": "Club"}),
            Command::MidiPresetSave(MidiPresetSaveParams {
                name: "Club".into(),
                overwrite: false,
            }),
        ),
        (
            "midi.monitor",
            json!({"after": 5}),
            Command::MidiMonitor(MidiMonitorParams { after: Some(5) }),
        ),
        (
            "midi.targets",
            Value::Null,
            Command::MidiTargets(NoParams {}),
        ),
        (
            "record.start",
            Value::Null,
            Command::RecordStart(NoParams {}),
        ),
        ("record.stop", Value::Null, Command::RecordStop(NoParams {})),
        (
            "record.status",
            Value::Null,
            Command::RecordStatus(NoParams {}),
        ),
        (
            "record.marker",
            json!({"title": "  Side B "}),
            Command::RecordMarker(RecordMarkerParams {
                title: Some("Side B".into()),
            }),
        ),
    ];
    assert_eq!(Command::METHODS.len(), 42);
    for method in Command::METHODS {
        assert!(
            calls.iter().any(|call| call.0 == *method),
            "{method} untested"
        );
    }
    for (method, params, expected) in calls {
        seen.lock().unwrap().clear();
        raw_call(&mut client, method, params).unwrap();
        assert_eq!(*seen.lock().unwrap(), [expected], "{method}");
    }

    match raw_call(&mut client, "deck.cue", json!({"deck": "b"})) {
        Err(IpcError::Rpc(error)) => {
            assert_eq!(
                (error.code, error.message.as_str()),
                (REJECTED, "Deck B says no")
            );
        }
        other => panic!("{other:?}"),
    }
    client.call::<DeckPlay>(&a).unwrap();
}

fn record_status() -> RecordStatusResult {
    RecordStatusResult {
        state: RecordState::Waiting,
        seconds: 61.5,
        bytes: 1_000,
        multitrack: true,
        tracks: 14,
        markers: 2,
        lost_seconds: 0.0,
        free_bytes: Some(5),
        minutes_left: None,
    }
}

#[test]
fn record_types_keep_their_wire_form_and_refuse_bad_input() {
    let status = serde_json::to_value(record_status()).unwrap();
    assert_eq!(status["state"], "waiting");
    assert_eq!(status["minutes_left"], Value::Null);
    let back: RecordStatusResult = serde_json::from_value(status).unwrap();
    assert_eq!(back, record_status());

    let longest = "é".repeat(MAX_MARKER_TITLE_CHARS);
    for (params, title) in [
        (json!({}), None),
        (json!({"title": "  "}), None),
        (json!({"title": longest}), Some(longest.clone())),
    ] {
        let command = Command::parse("record.marker", Some(params)).unwrap();
        assert_eq!(command, Command::RecordMarker(RecordMarkerParams { title }));
    }
    for (params, reason) in [
        (json!({"title": "x".repeat(201)}), "at most 200 characters"),
        (json!({"title": "a\nb"}), "control characters"),
        (json!({"name": "x"}), "unknown field"),
    ] {
        let error = Command::parse("record.marker", Some(params)).unwrap_err();
        assert_eq!(error.code, INVALID_PARAMS);
        assert!(error.message.contains(reason), "{}", error.message);
    }
    assert!(Command::parse("record.start", Some(json!({"force": true}))).is_err());
}

#[test]
fn the_wire_format_stays_compatible() {
    // Each setting on its own counts as a change and crosses the wire without the others.
    // Partial updates carry each setting alone.
    {
        fn check<T: Serialize + DeserializeOwned>(
            is_empty: fn(&T) -> bool,
            nothing: Value,
            settings: Value,
        ) {
            let parse = |params: &Value| serde_json::from_value::<T>(params.clone()).unwrap();
            assert!(is_empty(&parse(&nothing)), "{nothing}");
            for (field, value) in settings.as_object().unwrap() {
                let mut params = nothing.clone();
                params[field] = value.clone();
                let parsed = parse(&params);
                assert!(!is_empty(&parsed), "{field}");
                assert_eq!(serde_json::to_value(parsed).unwrap(), params);
            }
        }
        check(
            MicSetParams::is_empty,
            json!({}),
            json!({
                "enabled": false, "device": "", "gain_db": 0.0, "hpf_hz": 0.0, "eq_low_db": 0.0,
                "eq_high_db": 0.0, "mute": false, "talkover_enabled": false,
                "talkover_depth_db": 0.0, "talkover_threshold_db": -6.0, "echo_send": 0.0,
                "reverb_send": 0.0, "pitch_st": 0.0, "voice_filter": 0.0,
            }),
        );
        check(
            FxSetParams::is_empty,
            json!({}),
            json!({
                "echo_enabled": false, "echo_time_ms": 375.0, "echo_sync": false,
                "echo_division": "1/4", "echo_feedback": 0.0, "echo_tone": 0.0,
                "echo_filter_hz": 2500.0, "echo_saturation": 0.0, "echo_ping_pong": false,
                "echo_to_reverb_send": 0.0, "echo_return_level": 0.0, "echo_time_mode": "tape",
                "reverb_enabled": false,
                "reverb_kind": "spring", "reverb_decay": 0.0, "reverb_damping": 0.0,
                "reverb_tone": 0.0, "reverb_pre_delay_ms": 0.0, "reverb_return_level": 0.0,
                "return_level": 0.0, "return_hpf_hz": 20.0, "return_kill": false,
                "deck_a_echo_send": 0.0, "deck_a_reverb_send": 0.0, "deck_b_echo_send": 0.0,
                "deck_b_reverb_send": 0.0, "mic_echo_send": 0.0, "mic_reverb_send": 0.0,
                "siren_echo_send": 0.0, "siren_reverb_send": 0.0,
            }),
        );
        // `force` and `deck` are not settings.
        check(
            AudioSetParams::is_empty,
            json!({"force": true}),
            json!({
                "output_device": "", "sample_rate": 48_000, "buffer_frames": 256,
                "master_pair": "1/2", "cue_pair": "off", "cue_device": "x", "booth_pair": "5/6",
                "booth_device": "x", "booth_gain_db": -6.0, "deck_a_input_device": "x",
                "deck_a_input_pair": "1/2", "deck_b_input_device": "x", "deck_b_input_pair": "3/4",
                "mic_input_device": "x", "mic_input_pair": "1/2",
            }),
        );
        check(
            DvsSetParams::is_empty,
            json!({"deck": "b"}),
            json!({
                "dvs_enabled": false, "mode": "int", "format": "mixvibes_vinyl", "riaa": false, "input_gain_db": 0.0,
                "threshold_db": -48.0, "lead_in_seconds": 0.0, "lead_in_offset_secs": 12.5,
                "swap_channels": false,
                "on_signal_loss": "fallback_int", "hold_ms": 0, "auto_relock": false,
            }),
        );
        check(
            AppSetParams::is_empty,
            json!({}),
            json!({"tooltip_mode": "simple", "locale": "es", "isolator_mode": "club"}),
        );
    }
    // Scripts, saved settings and saved mappings depend on these spellings.
    // Names on the wire.
    {
        use DvsTimecodeFormat::*;
        for (value, name) in [
            (json!(SeratoVinylA), "serato_vinyl_a"),
            (json!(SeratoVinylB), "serato_vinyl_b"),
            (json!(SeratoCd), "serato_cd"),
            (json!(TraktorVinylA), "traktor_vinyl_a"),
            (json!(TraktorVinylB), "traktor_vinyl_b"),
            (json!(TraktorMk2), "traktor_mk2"),
            (json!(MixvibesVinyl), "mixvibes_vinyl"),
            (json!(DvsMode::Int), "int"),
            (json!(DvsMode::Abs), "abs"),
            (json!(DvsMode::Rel), "rel"),
            (json!(DvsMode::Thru), "thru"),
            (
                json!(MidiRelativeEncoding::TwosComplement),
                "twos_complement",
            ),
            (json!(MidiRelativeEncoding::BinaryOffset), "binary_offset"),
            (json!(MidiRelativeEncoding::SignMagnitude), "sign_magnitude"),
            (json!(TooltipMode::Detailed), "detailed"),
            (json!(TooltipMode::Simple), "simple"),
            (json!(TooltipMode::Off), "off"),
            (json!(Locale::En), "en"),
            (json!(Locale::Es), "es"),
        ] {
            assert_eq!(value, name);
        }
    }
    // An app from before a field existed leaves it out.
    // Replies from an older app still load.
    {
        fn check<T: Serialize + DeserializeOwned>(reply: &T, newer: &str) {
            let mut old = serde_json::to_value(reply).unwrap();
            let removed = old.as_object_mut().unwrap().remove(newer);
            assert!(removed.is_some(), "{newer}");
            let parsed: T = serde_json::from_value(old.clone()).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), old, "{newer}");
        }
        check(&status(DeckId::A), "dvs");
        check(&status(DeckId::A), "mixer");
        check(&app_status(), "audio");
        for field in ["built", "recording", "auto_dj", "enter_deck", "cue_split"] {
            check(&app_status(), field);
        }
    }
    // Clients keep working when an app from a newer version adds result fields.
    // Clients ignore unknown result fields.
    {
        fn check<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(
            value: &T,
            field: &str,
            extra: Value,
        ) {
            let mut json = serde_json::to_value(value).unwrap();
            json.as_object_mut().unwrap().insert(field.into(), extra);
            let parsed: T = serde_json::from_value(json).unwrap();
            assert_eq!(&parsed, value, "{field}");
        }
        check(&app_status(), "future_field", json!({"nested": [1, 2, 3]}));
        check(&status(DeckId::A), "future_mixer", json!(true));
        check(&midi_monitor(), "future_flag", json!("x"));
        check(&midi_targets(), "future_list", json!([]));
    }
    // An app from before tooltip settings were exposed still answers `app.status`.
    // App status from an older app defaults tooltip mode and locale.
    {
        let mut old = serde_json::to_value(app_status()).unwrap();
        let fields = old.as_object_mut().unwrap();
        assert!(fields.remove("tooltip_mode").is_some());
        assert!(fields.remove("locale").is_some());
        let parsed: AppStatusResult = serde_json::from_value(old).unwrap();
        assert_eq!(parsed.tooltip_mode, TooltipMode::Detailed);
        assert_eq!(parsed.locale, Locale::En);

        let old = json!({"tooltip_mode": "simple", "locale": "es"});
        let parsed: AppSettingsResult = serde_json::from_value(old).unwrap();
        assert_eq!(parsed.isolator_mode, IsolatorMode::SoundSystem);
    }
}

#[test]
fn concurrent_clients_overlap_get_their_own_answers_and_are_capped() {
    const THREADS: usize = 8;
    const CALLS: usize = 40;
    let inside = Arc::new(AtomicUsize::new(0));
    let arrived = inside.clone();
    let (_server, endpoint) = serve(move |command: Command| {
        let Command::DeckLoad(params) = command else {
            return Ok(Reply::ACK);
        };
        let text = params.path_key_or_path;
        // Every thread's first call waits for all of them: a serialized server never gets there.
        if text.ends_with(":0") {
            arrived.fetch_add(1, Ordering::SeqCst);
            let started = Instant::now();
            while arrived.load(Ordering::SeqCst) < THREADS {
                if started.elapsed() > Duration::from_secs(3) {
                    return Err(RpcError::rejected("handlers did not overlap"));
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(pong(&text))
    });
    thread::scope(|scope| {
        for t in 0..THREADS {
            let endpoint = &endpoint;
            scope.spawn(move || {
                let mut client = connect(endpoint);
                for i in 0..CALLS {
                    let text = format!("{t}:{i}");
                    let params = json!({"deck": "a", "path_key_or_path": text});
                    let reply = raw_call(&mut client, "deck.load", params).unwrap();
                    assert_eq!(reply["version"], text.as_str());
                }
            });
        }
    });

    // The connections above are closed; their server threads need a moment to notice.
    thread::sleep(Duration::from_millis(100));
    let mut held: Vec<_> = (0..MAX_CONNECTIONS)
        .map(|_| {
            let mut client = connect(&endpoint);
            ping(&mut client).unwrap();
            client
        })
        .collect();
    assert_eq!(rpc_code(ping(&mut connect(&endpoint))), SERVER_BUSY);
    for client in &mut held {
        ping(client).unwrap();
    }
    held.pop();
    let started = Instant::now();
    while ping(&mut connect(&endpoint)).is_err() {
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "slot never freed"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn bad_frames_and_slow_answers_are_contained() {
    // Protocol errors leave the same connection usable.
    {
        let plays = Arc::new(AtomicUsize::new(0));
        let count = plays.clone();
        let (_server, endpoint) = serve(move |command: Command| {
            match command {
                Command::DeckCue(_) => panic!("intentional handler panic"),
                Command::DeckPlay(_) => drop(count.fetch_add(1, Ordering::SeqCst)),
                _ => {}
            }
            Ok(Reply::ACK)
        });
        within(move || {
            let mut raw = Raw::connect(&endpoint);
            let request = |id: u32, method: &str, params: &str| {
                format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#)
                    + "\n"
            };
            let mut expect = |frame: &str, id: Value, code: i32| {
                raw.send(frame.as_bytes());
                let reply = raw.receive();
                assert_eq!(reply["id"], id, "{frame} -> {reply}");
                assert_eq!(reply["error"]["code"], code, "{frame} -> {reply}");
            };
            expect("{not json\n", Value::Null, PARSE_ERROR);
            expect(
                "[{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"app.ping\"}]\n",
                Value::Null,
                INVALID_REQUEST,
            );
            expect(
                "{\"jsonrpc\":\"1.0\",\"id\":2,\"method\":\"app.ping\"}\n",
                json!(2),
                INVALID_REQUEST,
            );
            expect(&request(3, "deck.eject", "{}"), json!(3), METHOD_NOT_FOUND);
            for (method, params) in [
                ("deck.play", r#"{"deck":"a","extra":1}"#),
                ("deck.play", r#"{"deck":"c"}"#),
                ("deck.play", "{}"),
                ("deck.instant_double", r#"{"from_deck":"a","to_deck":"a"}"#),
                ("audio.devices", r#"{"rescan":true}"#),
                ("audio.status", r#"{"extra":1}"#),
                ("audio.set", r#"{"cue_pairs":"3/4"}"#),
                ("dvs.status", r#"{"deck":"a"}"#),
                ("dvs.set", r#"{"mode":"abs"}"#),
                ("dvs.set", r#"{"deck":"a","mode":"absolute"}"#),
                ("dvs.set", r#"{"deck":"a","gain_db":3}"#),
                ("dvs.set", r#"{"deck":"a","hold_ms":-1}"#),
                ("dvs.set", r#"{"deck":"a","lead_in_offset_secs":"fast"}"#),
                ("dvs.calibrate", r#"{"deck":"a","action":"stop"}"#),
                ("dvs.calibrate", r#"{"deck":"a","extra":1}"#),
                ("dvs.telemetry", r#"{"deck":"a","scope":1}"#),
                ("dvs.telemetry", r#"{"deck":"a","scope_points":513}"#),
                ("midi.ports", r#"{"rescan":true}"#),
                ("midi.set", r#"{"input":"x"}"#),
                ("midi.learn_start", "{}"),
                ("midi.learn_start", r#"{"target":"param:x","timeout":1}"#),
                ("midi.learn_bind", r#"{"cc":1}"#),
                ("midi.learn_bind", r#"{"target":"param:x","cc":256}"#),
                (
                    "midi.learn_bind",
                    r#"{"target":"param:x","cc":1,"relative":"offset"}"#,
                ),
                ("midi.preset_load", "{}"),
                ("midi.preset_save", r#"{"name":"x","path":"y"}"#),
            ] {
                expect(&request(4, method, params), json!(4), INVALID_PARAMS);
            }
            expect(
                &request(5, "deck.cue", r#"{"deck":"a"}"#),
                json!(5),
                INTERNAL_ERROR,
            );
            assert_eq!(plays.load(Ordering::SeqCst), 0);

            // A notification runs but is not answered, so the next line belongs to the request.
            raw.send(
                b"{\"jsonrpc\":\"2.0\",\"method\":\"deck.play\",\"params\":{\"deck\":\"a\"}}\n",
            );
            let two = request(6, "app.ping", "{}") + &request(7, "deck.pause", r#"{"deck":"a"}"#);
            raw.send(two.as_bytes());
            for id in [6, 7] {
                let reply = raw.receive();
                assert_eq!(reply["id"], id, "{reply}");
                assert!(reply.get("result").is_some(), "{reply}");
            }
            assert_eq!(plays.load(Ordering::SeqCst), 1);
        });
    }
    // Oversized frames are refused on both sides.
    {
        let (_server, endpoint) = serve(ack_all);
        let target = endpoint.clone();
        within(move || {
            let mut raw = Raw::connect(&target);
            raw.send(&vec![b'x'; MAX_FRAME_BYTES + 64 * 1024]);
            let reply = raw.receive();
            assert_eq!(reply["id"], Value::Null);
            assert_eq!(reply["error"]["code"], INVALID_REQUEST);
            // Closed: end of stream, or a reset.
            assert!(matches!(raw.0.read(&mut [0; 16]), Ok(0) | Err(_)));
        });

        let mut client = connect(&endpoint);
        ping(&mut client).unwrap();
        let huge = json!({"deck": "a", "path_key_or_path": "x".repeat(MAX_FRAME_BYTES)});
        assert!(matches!(
            raw_call(&mut client, "deck.load", huge),
            Err(IpcError::FrameTooLarge)
        ));
        ping(&mut client).unwrap();
    }
    // A slow answer times out and closes the connection.
    {
        let (_server, endpoint) = serve(|_: Command| {
            thread::sleep(Duration::from_millis(300));
            Ok(Reply::ACK)
        });
        let mut client = connect(&endpoint);
        let timeout = Duration::from_millis(50);
        assert!(matches!(
            client.call_raw("app.ping", Value::Null, timeout),
            Err(IpcError::Timeout(after)) if after == timeout
        ));
        assert!(matches!(ping(&mut client), Err(IpcError::Disconnected)));
    }
}

#[test]
fn server_lifecycle_reports_absent_and_duplicate_and_shuts_down_cleanly() {
    // Absent and duplicate servers are reported.
    {
        let endpoint = endpoint();
        let absent = || {
            let started = Instant::now();
            assert!(matches!(
                IpcClient::connect(&endpoint),
                Err(IpcError::NotRunning)
            ));
            assert!(started.elapsed() < Duration::from_millis(500));
        };
        absent();
        let start = || IpcServer::start(endpoint.clone(), Arc::new(ack_all));
        let mut first = start().unwrap();
        assert!(matches!(start(), Err(IpcError::AlreadyRunning)));
        ping(&mut connect(&endpoint)).unwrap();
        first.shutdown();
        absent();
        let _second = start().unwrap();
        ping(&mut connect(&endpoint)).unwrap();
    }
    // Shutdown is quick joins every thread and frees the name.
    {
        let (entered, in_handler) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let gate = Mutex::new((entered, released));
        let handler: Arc<dyn RequestHandler> = Arc::new(move |command: Command| {
            if matches!(command, Command::DeckPlay(_)) {
                let gate = gate.lock().unwrap();
                gate.0.send(()).unwrap();
                let _ = gate.1.recv_timeout(HANG);
            }
            Ok(Reply::ACK)
        });
        let endpoint = endpoint();
        let mut server = IpcServer::start(endpoint.clone(), handler.clone()).unwrap();
        let mut idle: Vec<_> = (0..3)
            .map(|_| {
                let mut client = connect(&endpoint);
                ping(&mut client).unwrap();
                client
            })
            .collect();
        let mut busy = connect(&endpoint);
        let call = thread::spawn(move || {
            let reply = raw_call(&mut busy, "deck.play", json!({"deck": "a"}));
            (busy, reply)
        });
        in_handler.recv_timeout(HANG).unwrap();

        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            release.send(()).unwrap();
        });
        let started = Instant::now();
        server.shutdown();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(Arc::strong_count(&handler), 1, "handler threads remain");
        releaser.join().unwrap();
        let (busy, reply) = call.join().unwrap();
        reply.unwrap();
        idle.push(busy);
        server.shutdown();
        drop(server);

        for client in &mut idle {
            assert!(matches!(ping(client), Err(IpcError::Disconnected)));
        }
        // A tool that keeps its dead connection open must not block the next app instance.
        assert!(matches!(
            IpcClient::connect(&endpoint),
            Err(IpcError::NotRunning)
        ));
        for _ in 0..20 {
            let mut server = IpcServer::start(endpoint.clone(), handler.clone()).unwrap();
            ping(&mut connect(&endpoint)).unwrap();
            server.shutdown();
        }
        assert_eq!(Arc::strong_count(&handler), 1);
        drop(idle);
    }
}

#[cfg(unix)]
#[test]
fn only_a_stale_socket_file_is_replaced() {
    use std::os::unix::net::UnixListener;

    let path = std::env::temp_dir().join(format!("slktr-it-{}.s", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let endpoint = Endpoint::new(path.to_str().unwrap()).unwrap();
    let start = || IpcServer::start(endpoint.clone(), Arc::new(ack_all));

    drop(UnixListener::bind(&path).unwrap());
    assert!(path.exists(), "dropping a listener leaves its file behind");
    let mut server = start().unwrap();
    ping(&mut connect(&endpoint)).unwrap();
    server.shutdown();
    assert!(!path.exists(), "shutdown removes the socket");

    std::fs::write(&path, "keep me").unwrap();
    let refused = start();
    assert!(matches!(refused, Err(IpcError::InvalidEndpoint(_))));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep me");
    std::fs::remove_file(&path).unwrap();
}
