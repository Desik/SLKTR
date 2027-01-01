//! End to end: the `slktr-mcp` binary over stdio against temporary databases and test IPC servers.
//!
//! Children never see the user's settings or library, and can only reach a server started here.

use serde_json::{Value, json};
use slktr_core::db::{LibraryDb, LibrarySnapshot};
use slktr_core::smart_crate::evaluate_smart_crate;
use slktr_core::track_meta::{
    BeatGrid, BpmMultiplier, FileFingerprint, MusicalKey, TrackAnalysis, path_cache_key,
};
use slktr_ipc::protocol::{
    APP_CLOSING, AppSettingsResult, AudioDevicesParams, AudioDevicesResult, AudioSetParams,
    AudioStatusParams, AudioStatusResult, BeatJumpParams, Command as AppCommand, DeckId,
    DeckLoadParams, DeckParams, DeckStatusResult, DvsCalibrateAction, DvsCalibrateParams,
    DvsDeckStatus, DvsMode, DvsSetParams, DvsStatusResult, DvsTelemetryParams, EchoDivision,
    EchoStatus, EchoTimeMode, FxReturnStatus, FxSendPair, FxSendsStatus, FxSetParams,
    FxStatusResult, InstantDoubleParams, IsolatorMode, Locale, MicCaptureKind, MicSetParams,
    MicStatusResult, MidiLearnBindParams, MidiLearnStartParams, MidiLearnStatusResult,
    MidiMonitorParams, MidiPortsParams, MidiPortsResult, MidiPresetListResult,
    MidiPresetLoadParams, MidiPresetSaveParams, MidiPresetSaveResult, MidiRelativeEncoding,
    MidiSetParams, MidiStatusResult, NoParams, REJECTED, ReloadResult, Reply, ReverbKind,
    ReverbStatus, RpcError, TooltipMode,
};
use slktr_ipc::{Endpoint, IpcServer, TcpConfig};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Longer than the server's own analysis budget.
const DEADLINE: Duration = Duration::from_secs(90);

// ── Sandbox ───────────────────────────────────────────────────────────────────────────────

/// Short, because it also has to fit in a Unix socket path.
fn unique() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    format!(
        "smt-{}-{nanos}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// A temporary directory, removed on drop, that is each child's whole world.
struct Sandbox {
    dir: PathBuf,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Sandbox {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(unique());
        std::fs::create_dir(&dir).unwrap();
        // A child's working directory is reported with symlinks resolved (macOS `/var`).
        #[cfg(unix)]
        let dir = std::fs::canonicalize(&dir).unwrap();
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn database(&self) -> PathBuf {
        self.path("library.db")
    }

    fn db(&self) -> LibraryDb {
        LibraryDb::open(&self.database()).unwrap()
    }

    fn load(&self) -> LibrarySnapshot {
        self.db().load().unwrap()
    }

    /// The only way a child is built.
    fn command(&self, env: &[(&str, &str)], args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_slktr-mcp"));
        for name in [
            "SLKTR_DB_PATH",
            "SLKTR_IPC_ENDPOINT",
            "SLKTR_IPC_TCP",
            "SLKTR_IPC_TOKEN",
        ] {
            command.env_remove(name);
        }
        for name in ["APPDATA", "LOCALAPPDATA", "XDG_CONFIG_HOME", "HOME"] {
            command.env(name, &self.dir);
        }
        command
            .env("SLKTR_IPC_ENDPOINT", unique())
            .envs(env.iter().copied())
            .current_dir(&self.dir)
            .arg("--db")
            .arg(self.database())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn session(&self, env: &[(&str, &str)], args: &[&str]) -> Session {
        Session::start(self.command(env, args))
    }
}

// ── Session ───────────────────────────────────────────────────────────────────────────────

/// A running server. Every stdout line is checked as it is read, and [`Session::finish`] rejects
/// any that was never asked for.
struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Vec<u8>>,
    stderr: Option<thread::JoinHandle<String>>,
    stdout: String,
    next_id: u64,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn drain(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).unwrap();
        String::from_utf8(bytes).expect("output is UTF-8")
    })
}

fn wait(child: &mut Child) -> ExitStatus {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if start.elapsed() > DEADLINE {
            let _ = child.kill();
            let _ = child.wait();
            panic!("slktr-mcp did not exit within {DEADLINE:?}");
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[track_caller]
fn check_response(response: &Value) {
    assert_eq!(response["jsonrpc"], "2.0", "{response}");
    let members = response.as_object().expect("a response is an object");
    assert_ne!(
        members.contains_key("result"),
        members.contains_key("error"),
        "{response}"
    );
}

impl Session {
    fn start(mut command: Command) -> Self {
        let mut child = command.spawn().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let mut line = Vec::new();
                match stdout.read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if sender.send(line).is_err() => break,
                    Ok(_) => {}
                }
            }
        });
        Self {
            stdin: child.stdin.take(),
            stderr: Some(drain(child.stderr.take().unwrap())),
            child,
            lines,
            stdout: String::new(),
            next_id: 1000,
        }
    }

    /// Writes `text` and a newline.
    fn send(&mut self, text: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        stdin
            .write_all(format!("{text}\n").as_bytes())
            .and_then(|()| stdin.flush())
            .expect("the server reads its input");
    }

    /// The next stdout line.
    fn read(&mut self) -> Value {
        let line = self
            .lines
            .recv_timeout(DEADLINE)
            .expect("an answer before the deadline");
        let line = String::from_utf8(line).expect("output is UTF-8");
        self.stdout.push_str(&line);
        assert!(line.ends_with('\n'), "unterminated line: {line:?}");
        let value: Value = serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("not JSON on stdout ({e}): {line:?}"));
        check_response(&value);
        value
    }

    fn exchange(&mut self, text: &str) -> Value {
        self.send(text);
        self.read()
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let response = self.exchange(&message.to_string());
        assert_eq!(response["id"], id, "{response}");
        response
    }

    #[track_caller]
    fn result(&mut self, method: &str, params: Value) -> Value {
        let mut response = self.request(method, params);
        assert!(response.get("error").is_none(), "{method}: {response}");
        response["result"].take()
    }

    /// The decoded text content of a tool call, and its `isError`.
    #[track_caller]
    fn call(&mut self, name: &str, arguments: Value) -> (Value, bool) {
        let result = self.result("tools/call", json!({"name": name, "arguments": arguments}));
        let content = result["content"].as_array().unwrap();
        assert_eq!(content.len(), 1, "{result}");
        assert_eq!(content[0]["type"], "text", "{result}");
        let text = content[0]["text"].as_str().unwrap();
        let payload = serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"));
        (payload, result["isError"].as_bool().unwrap())
    }

    #[track_caller]
    fn ok(&mut self, name: &str, arguments: Value) -> Value {
        let (payload, is_error) = self.call(name, arguments);
        assert!(!is_error, "{name}: {payload}");
        payload
    }

    /// The `error` object of a tool that ran and failed.
    #[track_caller]
    fn fail(&mut self, name: &str, arguments: Value) -> Value {
        let (mut payload, is_error) = self.call(name, arguments);
        assert!(is_error, "{name}: {payload}");
        assert!(payload["error"]["message"].is_string(), "{payload}");
        payload["error"].take()
    }

    /// The decoded JSON of a resource.
    #[track_caller]
    fn resource(&mut self, uri: &str) -> Value {
        let result = self.result("resources/read", json!({"uri": uri}));
        let content = &result["contents"][0];
        assert_eq!(
            (&content["uri"], &content["mimeType"]),
            (&json!(uri), &json!("application/json"))
        );
        serde_json::from_str(content["text"].as_str().unwrap()).unwrap()
    }

    /// Closes stdin; the server must exit cleanly with nothing unread. Returns stdout and stderr.
    fn finish(mut self) -> (String, String) {
        drop(self.stdin.take());
        let status = wait(&mut self.child);
        match self.lines.recv_timeout(DEADLINE) {
            Err(RecvTimeoutError::Disconnected) => {}
            other => panic!("unexpected output after the last answer: {other:?}"),
        }
        let stderr = self.stderr.take().unwrap().join().unwrap();
        assert_eq!(status.code(), Some(0), "{stderr}");
        (std::mem::take(&mut self.stdout), stderr)
    }
}

// ── Test servers and data ─────────────────────────────────────────────────────────────────

type Seen = Arc<Mutex<Vec<AppCommand>>>;
type Answer = fn(&AppCommand) -> Result<Reply, RpcError>;

fn deck_status(deck: DeckId) -> DeckStatusResult {
    serde_json::from_value(json!({
        "deck": deck, "source": "file", "loading": false, "is_playing": true,
        "playhead_samples": 48000, "playhead_seconds": 1.0, "sample_rate": 48000,
        "duration_seconds": 180.0, "playback_rate": 1.0, "bpm": 140.0, "key": "Am",
        "title": "Dub One", "artist": null, "path_key": "a/b.wav", "loop_active": false,
        "loop_beats": null, "sync": false, "master": true, "quantize": true
    }))
    .unwrap()
}

fn mic_status() -> MicStatusResult {
    MicStatusResult {
        enabled: true,
        device: Some("USB Mic".into()),
        active_device: Some("USB Mic".into()),
        capture_state: MicCaptureKind::Open,
        capture_error: None,
        gain_db: -6.0,
        hpf_hz: 90.0,
        eq_low_db: 1.5,
        eq_high_db: -1.0,
        mute: false,
        ptt_active: false,
        talkover_enabled: true,
        talkover_depth_db: -12.0,
        talkover_threshold_db: -28.0,
        talkover_duck_db: 3.0,
        talkover_active: true,
        echo_send: 0.3,
        reverb_send: 0.2,
        pitch_st: -4.0,
        voice_filter: 0.6,
        peak_level: 0.55,
        rms_level: 0.3,
    }
}

fn fx_status() -> FxStatusResult {
    FxStatusResult {
        echo: EchoStatus {
            enabled: true,
            time_ms: 375.0,
            sync: true,
            division: EchoDivision::DottedEighth,
            feedback: 0.65,
            tone: 0.5,
            filter_hz: 2_500.0,
            saturation: 0.4,
            ping_pong: true,
            to_reverb_send: 0.35,
            return_level: 0.7,
            echo_time_mode: EchoTimeMode::Clean,
        },
        reverb: ReverbStatus {
            enabled: true,
            kind: ReverbKind::Spring,
            decay: 0.65,
            damping: 0.4,
            tone: 0.55,
            pre_delay_ms: 15.0,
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
                echo: 0.25,
                reverb: 0.1,
            },
            mic: FxSendPair {
                echo: 0.3,
                reverb: 0.2,
            },
            siren: FxSendPair {
                echo: 0.4,
                reverb: 0.15,
            },
        },
    }
}

fn audio_status() -> AudioStatusResult {
    serde_json::from_value(json!({
        "running": true, "output": "Interface", "output_id": "wasapi:1",
        "engine_sample_rate": 48000, "device_sample_rate": 44100, "buffer_frames": 256,
        "output_latency_ms": 5.5, "full_duplex": true, "booth_gain_db": 0.0,
        "routes": [{"bus": "cue", "device": null, "device_id": null, "pair": "3/4", "active": true}],
        "inputs": [], "hotplug": "ready", "device_generation": 3, "xruns": 0
    }))
    .unwrap()
}

fn dvs_deck(deck: DeckId) -> DvsDeckStatus {
    serde_json::from_value(json!({
        "deck": deck, "mode": "abs", "effective_mode": "rel", "format": "traktor_mk2",
        "riaa": false, "input_gain_db": 0.0, "threshold_db": -42.0, "lead_in_seconds": 0.0,
        "lead_in_offset_secs": 0.0,
        "swap_channels": false, "on_signal_loss": "fallback_int", "hold_ms": 250,
        "auto_relock": true, "lock": "locked", "signal_quality": 0.5, "calibration": "idle"
    }))
    .unwrap()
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

fn answer(command: &AppCommand) -> Result<Reply, RpcError> {
    Ok(match command {
        AppCommand::AppStatus(_) => Reply::AppStatus(Box::new(
            serde_json::from_value(json!({
                "version": "9.9.9",
                "pid": 4242,
                "mode": {"console": "dj", "layout": "dual_deck"},
                "audio_running": true, "master_deck": "a", "crossfader": 0.0,
                "deck_a": deck_status(DeckId::A), "deck_b": deck_status(DeckId::B),
                "mic": {
                    "enabled": true, "mute": false, "ptt_active": false,
                    "capture_state": "open", "talkover_enabled": true,
                    "talkover_active": true, "talkover_duck_db": 3.0,
                    "peak_level": 0.55, "rms_level": 0.3
                },
                "fx": {
                    "echo_enabled": true, "echo_sync": true, "echo_ping_pong": true,
                    "reverb_enabled": true, "reverb_kind": "spring",
                    "return_level": 0.9, "return_hpf_hz": 100.0, "return_kill": false
                }
            }))
            .unwrap(),
        )),
        AppCommand::AppSettings(_) => Reply::AppSettings(AppSettingsResult {
            tooltip_mode: TooltipMode::Detailed,
            locale: Locale::En,
            isolator_mode: IsolatorMode::SoundSystem,
        }),
        AppCommand::AppSet(params) => Reply::AppSettings(AppSettingsResult {
            tooltip_mode: params.tooltip_mode.unwrap_or(TooltipMode::Detailed),
            locale: params.locale.unwrap_or(Locale::En),
            isolator_mode: params.isolator_mode.unwrap_or_default(),
        }),
        AppCommand::DeckStatus(params) => Reply::DeckStatus(Box::new(deck_status(params.deck))),
        AppCommand::MicStatus(_) | AppCommand::MicSet(_) => {
            Reply::MicStatus(Box::new(mic_status()))
        }
        AppCommand::FxStatus(_) | AppCommand::FxSet(_) => Reply::FxStatus(Box::new(fx_status())),
        AppCommand::AudioDevices(_) => Reply::AudioDevices(AudioDevicesResult {
            generation: 3,
            devices: vec![],
        }),
        AppCommand::AudioStatus(_) | AppCommand::AudioSet(_) => {
            Reply::AudioStatus(Box::new(audio_status()))
        }
        AppCommand::DvsStatus(_) => Reply::DvsStatus(Box::new(DvsStatusResult {
            dvs_enabled: true,
            deck_a: dvs_deck(DeckId::A),
            deck_b: dvs_deck(DeckId::B),
        })),
        AppCommand::MidiPorts(_) => Reply::MidiPorts(MidiPortsResult {
            inputs: vec!["Mixer".into()],
            outputs: vec!["Lights".into()],
        }),
        AppCommand::MidiStatus(_) | AppCommand::MidiSet(_) | AppCommand::MidiPresetLoad(_) => {
            Reply::MidiStatus(Box::new(midi_status()))
        }
        AppCommand::MidiLearnStart(_)
        | AppCommand::MidiLearnCancel(_)
        | AppCommand::MidiLearnBind(_)
        | AppCommand::MidiLearnStatus(_) => Reply::MidiLearnStatus(Box::new(midi_learn())),
        AppCommand::MidiPresetList(_) => Reply::MidiPresetList(midi_presets()),
        AppCommand::MidiMonitor(params) => Reply::MidiMonitor(
            serde_json::from_value(json!({
                "latest": 1,
                "missed": 0,
                "events": if params.after.is_some() {
                    json!([])
                } else {
                    json!([{
                        "number": 1, "source": "ch1:cc19", "value": 64,
                        "target": "param:deck_a_fader", "before": -60.0, "after": -12.0,
                        "waiting": true
                    }])
                }
            }))
            .unwrap(),
        ),
        AppCommand::MidiTargets(_) => {
            Reply::MidiTargets(slktr_ipc::protocol::MidiTargetsResult { targets: vec![] })
        }
        AppCommand::MidiPresetSave(params) => Reply::MidiPresetSave(MidiPresetSaveResult {
            name: params.name.clone(),
            binding_count: 40,
            led_rule_count: 1,
        }),
        AppCommand::DvsSet(params) => Reply::DvsDeck(Box::new(dvs_deck(params.deck))),
        AppCommand::DvsCalibrate(params) => Reply::DvsCalibrate(
            serde_json::from_value(json!({"deck": params.deck, "state": "measuring"})).unwrap(),
        ),
        AppCommand::DvsTelemetry(params) => Reply::DvsTelemetry(
            serde_json::from_value(json!({
                "deck": params.deck, "sequence": 9, "effective_mode": "rel", "lock": "locked",
                "signal_quality": 0.5, "level_left_db": -12.0, "level_right_db": -12.5,
                "rpm": 33.5, "rate": 1.0, "pitch_percent": 0.0, "timecode_seconds": null,
                "raw_timecode_seconds": null,
                "phase_radians": 0.0, "phase_error": 0.0, "dropped_frames": 0, "relocks": 0,
                "scope": vec![[0.5, -0.5]; usize::from(params.scope_points)]
            }))
            .unwrap(),
        ),
        AppCommand::DeckLoad(load) if load.path_key_or_path == "refused.wav" => {
            return Err(RpcError::rejected("deck is playing"));
        }
        AppCommand::LibraryReload(_) => Reply::Reload(ReloadResult {
            tracks: 1,
            crates: 0,
            smart_crates: 0,
        }),
        _ => Reply::ACK,
    })
}

/// A local socket server that records what it is asked; returns its endpoint name.
fn serve(answer: Answer) -> (IpcServer, String, Seen) {
    let name = unique();
    let seen = Seen::default();
    let record = Arc::clone(&seen);
    let server = IpcServer::start(
        Endpoint::new(&name).unwrap(),
        Arc::new(move |command: AppCommand| {
            record.lock().unwrap().push(command.clone());
            answer(&command)
        }),
    )
    .unwrap();
    (server, name, seen)
}

fn take(seen: &Seen) -> Vec<AppCommand> {
    std::mem::take(&mut *seen.lock().unwrap())
}

/// Adds an analysis to a track already in the library.
fn analysed(sandbox: &Sandbox, path: &Path, edit: impl FnOnce(&mut TrackAnalysis)) {
    let mut analysis = TrackAnalysis::default();
    edit(&mut analysis);
    sandbox
        .db()
        .merge_analysis(path, FileFingerprint::default(), &analysis)
        .unwrap();
}

fn tempo_key(analysis: &mut TrackAnalysis, bpm: f64, key: &str) {
    analysis.set_bpm(bpm, 0.9);
    analysis.set_key(MusicalKey::parse(key).unwrap(), 0.9);
}

fn field<'a>(report: &'a Value, list: &str, name: &str) -> Vec<&'a str> {
    report[list]
        .as_array()
        .unwrap_or_else(|| panic!("no {list} in {report}"))
        .iter()
        .map(|item| item[name].as_str().unwrap())
        .collect()
}

fn titles(report: &Value) -> Vec<&str> {
    field(report, "tracks", "title")
}

/// 16-bit mono PCM at 22.05 kHz, 12 s, a decaying kick-like burst on every beat.
fn click_wav(bpm: f64) -> Vec<u8> {
    const RATE: u32 = 22_050;
    let frames = RATE * 12;
    let mut bytes = Vec::new();
    bytes.extend(b"RIFF");
    bytes.extend((36 + frames * 2).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes()); // PCM
    bytes.extend(1u16.to_le_bytes()); // mono
    bytes.extend(RATE.to_le_bytes());
    bytes.extend((RATE * 2).to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend((frames * 2).to_le_bytes());
    for frame in 0..frames {
        let since = (f64::from(frame) / f64::from(RATE)) % (60.0 / bpm);
        let sample = (std::f64::consts::TAU * 110.0 * since).sin() * (-since * 30.0).exp() * 0.9;
        bytes.extend(((sample * f64::from(i16::MAX)) as i16).to_le_bytes());
    }
    bytes
}

// ── Protocol ──────────────────────────────────────────────────────────────────────────────

#[test]
fn handshake_and_catalog() {
    let sandbox = Sandbox::new();
    let mut mcp = sandbox.session(&[], &[]);
    for (asked, offered) in [
        ("2024-11-05", "2024-11-05"),
        ("2025-03-26", "2025-03-26"),
        ("2099-01-01", "2025-03-26"),
        ("1.0", "2025-03-26"),
    ] {
        let result = mcp.result("initialize", json!({"protocolVersion": asked}));
        assert_eq!(result["protocolVersion"], offered, "{asked}");
        assert_eq!(
            result["serverInfo"],
            json!({"name": "slktr-mcp", "version": env!("CARGO_PKG_VERSION")})
        );
        assert!(result["capabilities"]["tools"].is_object());
        assert!(result["capabilities"]["resources"].is_object());
    }
    // An answer to the notification would be read as the answer to the ping.
    mcp.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    assert_eq!(mcp.result("ping", json!({})), json!({}));

    let tools = mcp.result("tools/list", json!({}));
    let mut names = field(&tools, "tools", "name");
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "slktr_app_set",
            "slktr_app_settings",
            "slktr_audio_devices",
            "slktr_audio_set",
            "slktr_audio_status",
            "slktr_crates_list",
            "slktr_crates_show",
            "slktr_deck_beat_jump",
            "slktr_deck_instant_double",
            "slktr_deck_load",
            "slktr_deck_status",
            "slktr_deck_transport",
            "slktr_dvs_calibrate",
            "slktr_dvs_set",
            "slktr_dvs_status",
            "slktr_dvs_telemetry",
            "slktr_fx_set",
            "slktr_fx_status",
            "slktr_library_analyze",
            "slktr_library_backup",
            "slktr_library_backups",
            "slktr_library_export",
            "slktr_library_health",
            "slktr_library_import",
            "slktr_library_restore",
            "slktr_library_scan",
            "slktr_library_search",
            "slktr_library_tag",
            "slktr_mic_set",
            "slktr_mic_status",
            "slktr_midi_learn_bind",
            "slktr_midi_learn_cancel",
            "slktr_midi_learn_start",
            "slktr_midi_learn_status",
            "slktr_midi_monitor",
            "slktr_midi_ports",
            "slktr_midi_preset_list",
            "slktr_midi_preset_load",
            "slktr_midi_preset_save",
            "slktr_midi_set",
            "slktr_midi_status",
            "slktr_record_marker",
            "slktr_record_start",
            "slktr_record_status",
            "slktr_record_stop",
            "slktr_smart_crates_eval",
            "slktr_smart_crates_list",
            "slktr_smart_crates_save",
            "slktr_status",
            "slktr_test_answer",
            "slktr_test_finish",
            "slktr_test_list",
            "slktr_test_start",
            "slktr_test_view",
            "slktr_test_wait",
            "slktr_update_check",
            "slktr_update_status",
            "slktr_usb_export",
        ]
    );
    // Member names on the wire; the schemas themselves are checked next to the tools.
    let tool = &tools["tools"][0];
    assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
    for hint in [
        "readOnlyHint",
        "destructiveHint",
        "idempotentHint",
        "openWorldHint",
    ] {
        assert!(tool["annotations"][hint].is_boolean(), "{hint}: {tool}");
    }
    let resources = mcp.result("resources/list", json!({}));
    assert_eq!(
        field(&resources, "resources", "uri"),
        ["slktr://status", "slktr://crates", "slktr://smart-crates"]
    );
    assert_eq!(mcp.finish().1, "");
    assert!(!sandbox.database().exists());
}

#[test]
fn protocol_errors_leave_the_session_usable() {
    let sandbox = Sandbox::new();
    let mut mcp = sandbox.session(&[], &[]);
    let code = |response: &Value| {
        (
            response["id"].clone(),
            response["error"]["code"].as_i64().unwrap(),
        )
    };
    for (line, id, expected) in [
        ("{not json", Value::Null, -32700),
        ("[]", Value::Null, -32600),
        (
            r#"{"jsonrpc":"2.0","id":"m","method":"nope"}"#,
            json!("m"),
            -32601,
        ),
    ] {
        assert_eq!(code(&mcp.exchange(line)), (id, expected), "{line}");
    }

    for (name, arguments) in [("nope", json!({})), ("slktr_status", json!({"extra": 1}))] {
        let response = mcp.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert_eq!(response["error"]["code"], -32602, "{name}: {response}");
    }
    let unknown = mcp.request("resources/read", json!({"uri": "slktr://nope"}));
    assert_eq!(unknown["error"]["code"], -32002, "{unknown}");

    let oversized = "x".repeat(512 * 1024 + 1);
    assert_eq!(code(&mcp.exchange(&oversized)), (Value::Null, -32600));
    assert_eq!(mcp.result("ping", json!({})), json!({}));

    // Blank lines get no answer; `\r\n` ends a line too.
    mcp.send("\n\r\n   \r");
    let ids = [json!("first"), json!(2), json!("3"), json!(4)];
    let pipelined: Vec<String> = ids
        .iter()
        .map(|id| json!({"jsonrpc": "2.0", "id": id, "method": "ping"}).to_string() + "\r")
        .collect();
    mcp.send(&pipelined.join("\n"));
    for id in ids {
        let response = mcp.read();
        assert_eq!(
            (&response["id"], &response["result"]),
            (&id, &json!({})),
            "{response}"
        );
    }
    mcp.finish();
}

// ── Library ───────────────────────────────────────────────────────────────────────────────

#[test]
fn library_tools_work_offline_and_keep_user_data() {
    // Library works offline and only scan creates it.
    {
        let sandbox = Sandbox::new();
        let mut mcp = sandbox.session(&[], &[]);
        let rules = json!([{"field": "bpm", "min": 100}]);
        for (name, arguments) in [
            ("slktr_library_search", json!({})),
            ("slktr_library_tag", json!({"track": "a", "genre": "Dub"})),
            ("slktr_library_analyze", json!({})),
            ("slktr_crates_list", json!({})),
            ("slktr_crates_show", json!({"crate_id_or_name": "x"})),
            ("slktr_smart_crates_list", json!({})),
            ("slktr_smart_crates_eval", json!({"smart_crate": "x"})),
            (
                "slktr_smart_crates_save",
                json!({"name": "x", "rules": rules}),
            ),
        ] {
            assert_eq!(mcp.fail(name, arguments)["kind"], "failed", "{name}");
        }
        assert_eq!(std::fs::read_dir(&sandbox.dir).unwrap().count(), 0);

        let a = sandbox.file("music/a.wav", b"a");
        let b = sandbox.file("music/deeper/b.wav", b"b");
        let c = sandbox.file("music/c.wav", b"c");
        sandbox.file("music/notes.txt", b"n");
        let scanned = mcp.ok(
            "slktr_library_scan",
            json!({"paths": [sandbox.path("music")]}),
        );
        assert_eq!(
            (&scanned["found"], &scanned["added"], &scanned["reloaded"]),
            (&json!(3), &json!(3), &json!(false)),
            "{scanned}"
        );
        assert!(scanned.get("reload_error").is_none(), "{scanned}");

        analysed(&sandbox, &a, |t| tempo_key(t, 140.0, "Am"));
        analysed(&sandbox, &b, |t| {
            tempo_key(t, 70.0, "C");
            t.bpm_multiplier = BpmMultiplier::Double;
        });
        analysed(&sandbox, &c, |t| tempo_key(t, 174.0, "F#m"));

        let tagged = mcp.ok(
            "slktr_library_tag",
            json!({"track": a, "riddim": "Sleng Teng", "add_tags": ["Heavy"]}),
        );
        assert_eq!(
            (&tagged["changed"], &tagged["reloaded"]),
            (&json!(true), &json!(false))
        );
        assert!(tagged.get("reload_error").is_none(), "{tagged}");
        mcp.ok(
            "slktr_library_tag",
            json!({"track": path_cache_key(&b), "set_tags": ["heavy"]}),
        );
        assert_eq!(
            mcp.fail(
                "slktr_library_tag",
                json!({"track": "nope.wav", "genre": "x"})
            )["kind"],
            "failed"
        );

        let range = json!({"bpm_min": 138, "bpm_max": 142, "key": "Am", "harmonic": true});
        for (extra, expected) in [
            (json!({}), &["a", "b"][..]),
            (json!({"harmonic": false}), &["a"]),
            (json!({"riddim": "sleng"}), &["a"]),
            (json!({"tags": ["HEAVY"]}), &["a", "b"]),
        ] {
            let mut arguments = range.clone();
            arguments
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let found = mcp.ok("slktr_library_search", arguments);
            assert_eq!(titles(&found), expected, "{extra}");
            assert_eq!(found["total"], expected.len(), "{extra}");
        }
        let limited = mcp.ok("slktr_library_search", json!({"limit": 1}));
        assert_eq!(
            (&limited["total"], titles(&limited)),
            (&json!(3), vec!["a"])
        );

        sandbox
            .db()
            .set_crate_tracks("Warmup", &[c.clone(), a.clone()])
            .unwrap();
        assert_eq!(
            mcp.ok("slktr_crates_list", json!({}))["crates"],
            json!([{"number": 1, "name": "Warmup", "tracks": 2}])
        );
        for wanted in ["warmup", "1"] {
            let shown = mcp.ok("slktr_crates_show", json!({"crate_id_or_name": wanted}));
            assert_eq!(
                (&shown["name"], &shown["total"], titles(&shown)),
                (&json!("Warmup"), &json!(2), vec!["c", "a"])
            );
        }
        let shown = mcp.ok(
            "slktr_crates_show",
            json!({"crate_id_or_name": "1", "limit": 1}),
        );
        assert_eq!((&shown["total"], titles(&shown)), (&json!(2), vec!["c"]));
        mcp.finish();
    }
    // Smart crates save replace rename and evaluate.
    {
        let sandbox = Sandbox::new();
        let mut mcp = sandbox.session(&[], &[]);
        let files: Vec<PathBuf> = ["a.wav", "b.wav", "c.wav"]
            .iter()
            .map(|name| sandbox.file(name, b"x"))
            .collect();
        mcp.ok("slktr_library_scan", json!({"paths": files}));
        for (file, bpm) in files.iter().zip([140.0, 90.0, 141.0]) {
            analysed(&sandbox, file, |t| tempo_key(t, bpm, "Am"));
        }

        let fast = json!([{"field": "bpm", "min": 138, "max": 142}]);
        let slow = json!([{"field": "bpm", "max": 100}]);
        let first = mcp.ok(
            "slktr_smart_crates_save",
            json!({"name": "Heavy", "rules": fast}),
        );
        assert_eq!(
            (&first["created"], &first["total"]),
            (&json!(true), &json!(2))
        );
        let id = first["id"].as_str().unwrap().to_owned();
        let replaced = mcp.ok(
            "slktr_smart_crates_save",
            json!({"name": "heavy", "match_mode": "any", "rules": slow}),
        );
        assert_eq!(
            (&replaced["created"], &replaced["id"], &replaced["total"]),
            (&json!(false), &json!(id), &json!(1))
        );
        assert_eq!(replaced["match_mode"], "any");
        let renamed = mcp.ok(
            "slktr_smart_crates_save",
            json!({"id": id, "name": "Steppers", "rules": fast}),
        );
        assert_eq!(
            (&renamed["created"], &renamed["id"], &renamed["name"]),
            (&json!(false), &json!(id), &json!("Steppers"))
        );
        mcp.ok(
            "slktr_smart_crates_save",
            json!({"name": "Slow", "rules": slow}),
        );
        let before = mcp.ok("slktr_smart_crates_list", json!({}));
        assert_eq!(field(&before, "smart_crates", "name"), ["Steppers", "Slow"]);

        mcp.fail(
            "slktr_smart_crates_save",
            json!({"id": id, "name": "slow", "rules": fast}),
        );
        let response = mcp.request(
            "tools/call",
            json!({
                "name": "slktr_smart_crates_save",
                "arguments": {"id": id, "name": "Bad", "rules": [fast[0], {"field": "nope"}]},
            }),
        );
        assert_eq!(response["error"]["code"], -32602, "{response}");
        assert_eq!(mcp.ok("slktr_smart_crates_list", json!({})), before);
        assert_eq!(field(&before, "smart_crates", "id")[0], id);
        assert_eq!(before["smart_crates"][0]["tracks"], 2);

        let snapshot = sandbox.load();
        let stored = snapshot.library.smart_crate(&id).unwrap();
        let expected = evaluate_smart_crate(&snapshot.library, &snapshot.analysis, stored);
        assert_eq!(expected.len(), 2);
        for wanted in ["steppers", id.as_str()] {
            let report = mcp.ok("slktr_smart_crates_eval", json!({"smart_crate": wanted}));
            assert_eq!(field(&report, "tracks", "path_key"), expected);
            assert_eq!(report["total"], 2);
        }

        assert_eq!(mcp.resource("slktr://smart-crates"), before);
        let crates = mcp.ok("slktr_crates_list", json!({}));
        assert_eq!(mcp.resource("slktr://crates"), crates);
        mcp.finish();
    }
    // Analyze leaves hand corrections unless asked to redo.
    {
        let sandbox = Sandbox::new();
        let corrupt = sandbox.file("music/a_corrupt.wav", b"this is not audio");
        let click = sandbox.file("music/b_click.wav", &click_wav(120.0));
        sandbox.file("music/c_click.wav", &click_wav(120.0));
        let mut mcp = sandbox.session(&[], &[]);
        mcp.ok(
            "slktr_library_scan",
            json!({"paths": [sandbox.path("music")]}),
        );
        mcp.ok(
            "slktr_library_tag",
            json!({"track": click, "riddim": "Stalag", "add_tags": ["Heavy"]}),
        );

        let failed_only_the_corrupt_file = |report: &Value| {
            let failed = field(report, "failed", "path");
            assert_eq!(failed.len(), 1, "{report}");
            assert!(failed[0].ends_with("a_corrupt.wav"), "{report}");
        };
        let check_click = |track: &Value| {
            let bpm = track["bpm"].as_f64().expect("a BPM for the click track");
            assert!((bpm - 120.0).abs() < 1.5, "BPM {bpm}");
            assert_eq!(
                (&track["riddim"], &track["tags"]),
                (&json!("Stalag"), &json!(["Heavy"]))
            );
        };

        let first = mcp.ok("slktr_library_analyze", json!({"limit": 1}));
        assert_eq!(field(&first, "analyzed", "title"), ["b_click"]);
        assert_eq!(first["remaining"], 1, "{first}");
        failed_only_the_corrupt_file(&first);
        check_click(&first["analyzed"][0]);

        let rest = mcp.ok("slktr_library_analyze", json!({}));
        assert_eq!(field(&rest, "analyzed", "title"), ["c_click"]);
        let nothing = mcp.ok("slktr_library_analyze", json!({}));
        assert_eq!(
            (&nothing["analyzed"], &nothing["remaining"]),
            (&json!([]), &json!(0))
        );
        failed_only_the_corrupt_file(&nothing);

        // A correction by hand, as the app would store it.
        let mut edited = sandbox.load().analysis.get(&click).unwrap().clone();
        edited.set_bpm(99.0, 1.0);
        edited.beat_grid = BeatGrid::constant(99.0, 0.25);
        let grid = edited.beat_grid.clone();
        sandbox
            .db()
            .merge_analysis(&click, FileFingerprint::from_path(&click).unwrap(), &edited)
            .unwrap();

        let kept = mcp.ok("slktr_library_analyze", json!({"tracks": [click]}));
        assert_eq!(kept["analyzed"], json!([]), "{kept}");
        let stored = sandbox.load().analysis.get(&click).unwrap().clone();
        assert_eq!((stored.bpm, stored.beat_grid), (Some(99.0), grid.clone()));

        let redone = mcp.ok(
            "slktr_library_analyze",
            json!({"tracks": [click], "redo": true}),
        );
        check_click(&redone["analyzed"][0]);
        let stored = sandbox.load().analysis.get(&click).unwrap().clone();
        assert_ne!(stored.beat_grid, grid);

        let broken = mcp.ok("slktr_library_analyze", json!({"tracks": [corrupt]}));
        failed_only_the_corrupt_file(&broken);
        mcp.finish();
    }
}

// ── The running app ───────────────────────────────────────────────────────────────────────

#[test]
fn live_tools_reach_the_app_and_only_changes_reload_it() {
    // Live tools reach the app.
    {
        let sandbox = Sandbox::new();
        let (_server, name, seen) = serve(answer);
        let mut mcp = sandbox.session(&[("SLKTR_IPC_ENDPOINT", &name)], &[]);
        let (a, b) = (DeckId::A, DeckId::B);
        let on = |deck| DeckParams { deck };

        let status = mcp.ok("slktr_status", json!({}));
        assert_eq!(
            (
                &status["version"],
                &status["pid"],
                &status["deck_b"]["deck"]
            ),
            (&json!("9.9.9"), &json!(4242), &json!("b"))
        );
        assert_eq!(take(&seen), [AppCommand::AppStatus(NoParams {})]);
        assert_eq!(
            mcp.ok("slktr_app_settings", json!({})),
            json!({"tooltip_mode": "detailed", "locale": "en", "isolator_mode": "sound_system"})
        );
        assert_eq!(take(&seen), [AppCommand::AppSettings(NoParams {})]);
        assert_eq!(
            mcp.ok(
                "slktr_app_set",
                json!({"tooltip_mode": "simple", "locale": "es", "isolator_mode": "club"})
            ),
            json!({"tooltip_mode": "simple", "locale": "es", "isolator_mode": "club"})
        );
        assert_eq!(
            take(&seen),
            [AppCommand::AppSet(slktr_ipc::protocol::AppSetParams {
                tooltip_mode: Some(TooltipMode::Simple),
                locale: Some(Locale::Es),
                isolator_mode: Some(IsolatorMode::Club),
            })]
        );
        assert_eq!(
            mcp.ok("slktr_deck_status", json!({"deck": "b"}))["title"],
            "Dub One"
        );
        assert_eq!(take(&seen), [AppCommand::DeckStatus(on(b))]);

        sandbox.file("x.wav", b"x");
        let mut load = |track: &str| {
            let reply = mcp.ok(
                "slktr_deck_load",
                json!({"deck": "b", "path_key_or_path": track}),
            );
            assert_eq!(reply["accepted"], true, "{reply}");
            match take(&seen).as_slice() {
                [
                    AppCommand::DeckLoad(DeckLoadParams {
                        deck: DeckId::B,
                        path_key_or_path,
                    }),
                ] => path_key_or_path.clone(),
                other => panic!("{other:?}"),
            }
        };
        let loaded = load("x.wav");
        assert!(Path::new(&loaded).is_absolute(), "{loaded}");
        assert_eq!(Path::new(&loaded), sandbox.path("x.wav"));
        assert_eq!(load("some/Library Key.wav"), "some/Library Key.wav");

        let jump = AppCommand::DeckBeatJump(BeatJumpParams { deck: a, beats: -8 });
        let double = |to| AppCommand::DeckInstantDouble(InstantDoubleParams::onto(to));
        let transport = |action: &str| {
            (
                "slktr_deck_transport",
                json!({"deck": "a", "action": action}),
            )
        };
        for ((tool, arguments), expected) in [
            (transport("play"), AppCommand::DeckPlay(on(a))),
            (transport("pause"), AppCommand::DeckPause(on(a))),
            (transport("toggle"), AppCommand::DeckTogglePlay(on(a))),
            (transport("cue"), AppCommand::DeckCue(on(a))),
            (
                ("slktr_deck_beat_jump", json!({"deck": "a", "beats": -8})),
                jump,
            ),
            (
                ("slktr_deck_instant_double", json!({"from_deck": "a"})),
                double(b),
            ),
            (
                (
                    "slktr_deck_instant_double",
                    json!({"from_deck": "b", "to_deck": "a"}),
                ),
                double(a),
            ),
        ] {
            let reply = mcp.ok(tool, arguments.clone());
            assert_eq!(reply["accepted"], true, "{tool} {arguments}");
            assert_eq!(take(&seen), [expected], "{tool} {arguments}");
        }

        let mut resource = mcp.resource("slktr://status");
        assert_eq!(
            resource.as_object_mut().unwrap().remove("running"),
            Some(json!(true))
        );
        assert_eq!(resource, status);
        assert_eq!(resource["mic"]["capture_state"], "open");
        assert_eq!(resource["fx"]["reverb_kind"], "spring");
        assert_eq!(take(&seen), [AppCommand::AppStatus(NoParams {})]);

        let mic = mcp.ok("slktr_mic_status", json!({}));
        assert_eq!(mic["device"], "USB Mic");
        assert_eq!(take(&seen), [AppCommand::MicStatus(NoParams {})]);

        let mic_set = mcp.ok(
            "slktr_mic_set",
            json!({
                "enabled": true, "gain_db": -6.0, "hpf_hz": 90.0, "talkover_enabled": true,
                "pitch_st": -4.0, "voice_filter": 0.6
            }),
        );
        assert_eq!(mic_set["enabled"], true);
        assert_eq!(mic_set["pitch_st"], -4.0);
        assert_eq!(
            take(&seen),
            [AppCommand::MicSet(MicSetParams {
                enabled: Some(true),
                gain_db: Some(-6.0),
                hpf_hz: Some(90.0),
                talkover_enabled: Some(true),
                pitch_st: Some(-4.0),
                voice_filter: Some(0.6),
                ..Default::default()
            })]
        );

        let fx = mcp.ok("slktr_fx_status", json!({}));
        assert_eq!(fx["echo"]["division"], "1/8d");
        assert_eq!(fx["echo"]["echo_time_mode"], "clean");
        assert_eq!(take(&seen), [AppCommand::FxStatus(NoParams {})]);

        let fx_set = mcp.ok(
            "slktr_fx_set",
            json!({
                "echo_ping_pong": true,
                "echo_division": "1/8",
                "echo_time_mode": "clean",
                "reverb_kind": "room",
                "return_kill": true,
                "deck_a_echo_send": 0.5
            }),
        );
        assert_eq!(fx_set["master_return"]["hpf_hz"], 100.0);
        assert_eq!(
            take(&seen),
            [AppCommand::FxSet(FxSetParams {
                echo_ping_pong: Some(true),
                echo_division: Some(EchoDivision::Eighth),
                echo_time_mode: Some(EchoTimeMode::Clean),
                reverb_kind: Some(ReverbKind::Room),
                return_kill: Some(true),
                deck_a_echo_send: Some(0.5),
                ..Default::default()
            })]
        );

        let devices = mcp.ok("slktr_audio_devices", json!({"refresh": true}));
        assert_eq!(devices["generation"], 3);
        let audio = mcp.ok("slktr_audio_status", json!({}));
        assert_eq!(audio["routes"][0]["pair"], "3/4");
        mcp.ok(
            "slktr_audio_set",
            json!({"cue_pair": "3/4", "buffer_frames": 256, "force": true}),
        );
        assert_eq!(
            take(&seen),
            [
                AppCommand::AudioDevices(AudioDevicesParams { refresh: true }),
                AppCommand::AudioStatus(AudioStatusParams {}),
                AppCommand::AudioSet(AudioSetParams {
                    cue_pair: Some("3/4".into()),
                    buffer_frames: Some(256),
                    force: Some(true),
                    ..Default::default()
                }),
            ]
        );

        let dvs = mcp.ok("slktr_dvs_status", json!({}));
        assert_eq!(dvs["deck_b"]["effective_mode"], "rel");
        assert_eq!(dvs["dvs_enabled"], true);
        assert_eq!(dvs["deck_b"]["lead_in_offset_secs"], 0.0);
        let set = mcp.ok(
        "slktr_dvs_set",
        json!({"deck": "b", "dvs_enabled": true, "mode": "abs", "threshold_db": -42, "lead_in_offset_secs": 12.5}),
    );
        assert_eq!(set["deck"], "b");
        let calibration = mcp.ok("slktr_dvs_calibrate", json!({"deck": "a"}));
        assert_eq!(calibration["state"], "measuring");
        let signal = mcp.ok(
            "slktr_dvs_telemetry",
            json!({"deck": "a", "scope_points": 512}),
        );
        assert_eq!(signal["scope"].as_array().unwrap().len(), 512);
        assert_eq!(
            take(&seen),
            [
                AppCommand::DvsStatus(NoParams {}),
                AppCommand::DvsSet(DvsSetParams {
                    dvs_enabled: Some(true),
                    mode: Some(DvsMode::Abs),
                    threshold_db: Some(-42.0),
                    lead_in_offset_secs: Some(12.5),
                    ..DvsSetParams::new(DeckId::B)
                }),
                AppCommand::DvsCalibrate(DvsCalibrateParams {
                    deck: DeckId::A,
                    action: DvsCalibrateAction::Start,
                }),
                AppCommand::DvsTelemetry(DvsTelemetryParams {
                    deck: DeckId::A,
                    scope_points: 512,
                }),
            ]
        );

        let ports = mcp.ok("slktr_midi_ports", json!({"refresh": true}));
        assert_eq!(ports["inputs"], json!(["Mixer"]));
        let midi = mcp.ok("slktr_midi_status", json!({}));
        assert_eq!(midi["wanted_output_port"], "Lights");
        let monitor = mcp.ok("slktr_midi_monitor", json!({}));
        assert_eq!(monitor["latest"], 1);
        assert_eq!(monitor["events"][0]["waiting"], true);
        let newer = mcp.ok("slktr_midi_monitor", json!({"after": 1}));
        assert_eq!(newer["events"], json!([]));
        mcp.ok(
        "slktr_midi_set",
        json!({"input_port": "auto", "output_port": "Lights", "feedback_enabled": true, "soft_takeover": false}),
    );
        let learn = mcp.ok(
            "slktr_midi_learn_start",
            json!({"target": "param:x", "timeout_ms": 5000}),
        );
        assert_eq!(learn["armed_target"], "param:x");
        mcp.ok("slktr_midi_learn_cancel", json!({}));
        mcp.ok(
            "slktr_midi_learn_bind",
            json!({"target": "param:x", "channel": 16, "cc": 19, "fourteen_bit": true,
               "relative": "binary_offset", "sensitivity": 0.5, "invert": true}),
        );
        mcp.ok("slktr_midi_learn_status", json!({}));
        let presets = mcp.ok("slktr_midi_preset_list", json!({}));
        assert_eq!(field(&presets, "presets", "name"), ["Default", "Club"]);
        mcp.ok("slktr_midi_preset_load", json!({"name": "Club"}));
        let saved = mcp.ok(
            "slktr_midi_preset_save",
            json!({"name": "My Set", "overwrite": true}),
        );
        assert_eq!(saved["name"], "My Set");
        assert_eq!(
            take(&seen),
            [
                AppCommand::MidiPorts(MidiPortsParams { refresh: true }),
                AppCommand::MidiStatus(NoParams {}),
                AppCommand::MidiMonitor(MidiMonitorParams { after: None }),
                AppCommand::MidiMonitor(MidiMonitorParams { after: Some(1) }),
                AppCommand::MidiSet(MidiSetParams {
                    input_port: Some("auto".into()),
                    output_port: Some("Lights".into()),
                    feedback_enabled: Some(true),
                    soft_takeover: Some(false),
                }),
                AppCommand::MidiLearnStart(MidiLearnStartParams {
                    target: "param:x".into(),
                    timeout_ms: Some(5000),
                }),
                AppCommand::MidiLearnCancel(NoParams {}),
                AppCommand::MidiLearnBind(MidiLearnBindParams {
                    target: "param:x".into(),
                    channel: Some(16),
                    cc: Some(19),
                    fourteen_bit: Some(true),
                    relative: Some(MidiRelativeEncoding::BinaryOffset),
                    sensitivity: Some(0.5),
                    invert: Some(true),
                    ..Default::default()
                }),
                AppCommand::MidiLearnStatus(NoParams {}),
                AppCommand::MidiPresetList(NoParams {}),
                AppCommand::MidiPresetLoad(MidiPresetLoadParams {
                    name: "Club".into(),
                }),
                AppCommand::MidiPresetSave(MidiPresetSaveParams {
                    name: "My Set".into(),
                    overwrite: true,
                }),
            ]
        );
        let refused = mcp.fail(
            "slktr_deck_load",
            json!({"deck": "a", "path_key_or_path": "refused.wav"}),
        );
        assert_eq!(
            (&refused["kind"], &refused["rpc_code"]),
            (&json!("refused"), &json!(REJECTED)),
            "{refused}"
        );
        assert_eq!(REJECTED, -32000);
        mcp.finish();

        // Nothing listens on the default test endpoint.
        let mut mcp = sandbox.session(&[], &[]);
        let absent = mcp.fail("slktr_status", json!({}));
        assert_eq!(absent["kind"], "not_running");
        let message = absent["message"].as_str().unwrap();
        assert!(
            message.starts_with("SLKTR is not running (or is still starting); start SLKTR"),
            "{message}"
        );
        assert_eq!(mcp.resource("slktr://status"), json!({"running": false}));
        mcp.finish();

        // During app shutdown, APP_CLOSING maps to not_running so slktr://status stays clean.
        let (_closing, closing_name, _) =
            serve(|_| Err(RpcError::new(APP_CLOSING, "SLKTR is closing")));
        let mut mcp = sandbox.session(&[("SLKTR_IPC_ENDPOINT", &closing_name)], &[]);
        let closing = mcp.fail("slktr_status", json!({}));
        assert_eq!(
            (&closing["kind"], &closing["rpc_code"]),
            (&json!("not_running"), &json!(APP_CLOSING)),
            "{closing}"
        );
        assert_eq!(mcp.resource("slktr://status"), json!({"running": false}));
        mcp.finish();
    }
    // Only changing writes reload the app.
    {
        let sandbox = Sandbox::new();
        sandbox.file("music/a.wav", b"a");
        let (_server, name, seen) = serve(answer);
        let env = [("SLKTR_IPC_ENDPOINT", name.as_str())];
        let reload = [AppCommand::LibraryReload(NoParams {})];
        let scan = json!({"paths": [sandbox.path("music")]});
        let file = sandbox.path("music/a.wav");
        let tag = |tag: &str| json!({"track": file, "add_tags": [tag]});

        let mut mcp = sandbox.session(&env, &[]);
        for (tool, arguments) in [
            ("slktr_library_scan", scan),
            ("slktr_library_tag", tag("One")),
        ] {
            assert_eq!(mcp.ok(tool, arguments.clone())["reloaded"], true, "{tool}");
            assert_eq!(take(&seen), reload, "{tool}");
            assert_eq!(mcp.ok(tool, arguments)["reloaded"], false, "{tool}");
            assert!(take(&seen).is_empty(), "{tool}");
        }
        mcp.finish();

        let mut quiet = sandbox.session(&env, &["--no-reload"]);
        let written = quiet.ok("slktr_library_tag", tag("Two"));
        assert_eq!(
            (&written["changed"], &written["reloaded"]),
            (&json!(true), &json!(false))
        );
        assert!(written.get("reload_error").is_none(), "{written}");
        assert!(take(&seen).is_empty());
        quiet.finish();

        let (_refusing, refusing, _) = serve(|_| Err(RpcError::rejected("busy saving")));
        let mut mcp = sandbox.session(&[("SLKTR_IPC_ENDPOINT", &refusing)], &[]);
        let refused = mcp.ok("slktr_library_tag", tag("Three"));
        assert_eq!(
            (&refused["changed"], &refused["reloaded"]),
            (&json!(true), &json!(false))
        );
        assert_eq!(refused["reload_error"], "busy saving");
        mcp.finish();
        let snapshot = sandbox.load();
        assert_eq!(
            snapshot.analysis.get(&file).unwrap().tags,
            ["One", "Two", "Three"]
        );
    }
}

#[test]
fn tcp_needs_the_token_and_a_broken_variable_only_disables_live_tools() {
    // Tcp needs the token and never prints it.
    {
        const TOKEN: &str = "Zq7-s3cr3t-token";
        let sandbox = Sandbox::new();
        let server = IpcServer::start_tcp(
            TcpConfig::new("127.0.0.1:0".parse().unwrap(), Some(TOKEN)),
            Arc::new(|command: AppCommand| match command {
                AppCommand::DeckPlay(_) => Err(RpcError::rejected(format!("echo {TOKEN}"))),
                command => answer(&command),
            }),
        )
        .unwrap();
        let address = server.tcp_addr().unwrap().to_string();
        let clean = |text: &str| assert!(!text.contains("s3cr3t"), "{text}");
        let env = [
            ("SLKTR_IPC_TCP", address.as_str()),
            ("SLKTR_IPC_TOKEN", TOKEN),
        ];

        for mut mcp in [
            sandbox.session(&env, &[]),
            sandbox.session(&[], &["--tcp", &address, "--token", TOKEN]),
        ] {
            assert_eq!(mcp.ok("slktr_status", json!({}))["version"], "9.9.9");
            let echoed = mcp.fail(
                "slktr_deck_transport",
                json!({"deck": "a", "action": "play"}),
            );
            assert_eq!(echoed["message"], "echo <redacted>");
            let loaded = mcp.ok(
                "slktr_deck_load",
                json!({"deck": "a", "path_key_or_path": TOKEN}),
            );
            assert_eq!(loaded["path_key_or_path"], "<redacted>");
            for (method, params) in [
                (TOKEN, json!({})),
                ("tools/call", json!({"name": TOKEN})),
                (
                    "tools/call",
                    json!({"name": "slktr_status", "arguments": {TOKEN: 1}}),
                ),
                (
                    "tools/call",
                    json!({"name": "slktr_deck_status", "arguments": {"deck": TOKEN}}),
                ),
                (
                    "tools/call",
                    json!({"name": "slktr_library_search", "arguments": {"key": TOKEN}}),
                ),
                (
                    "tools/call",
                    json!({"name": "slktr_library_scan", "arguments": {"paths": [TOKEN]}}),
                ),
                (
                    "tools/call",
                    json!({
                        "name": "slktr_smart_crates_save",
                        "arguments": {"name": "x", "rules": [{"field": TOKEN}]},
                    }),
                ),
                ("resources/read", json!({"uri": TOKEN})),
                ("resources/read", json!({"uri": format!("slktr://{TOKEN}")})),
            ] {
                let response = mcp.request(method, params);
                assert!(response.get("error").is_some(), "{method}: {response}");
            }
            let (stdout, stderr) = mcp.finish();
            clean(&stdout);
            clean(&stderr);
        }

        for args in [
            &["--tcp", address.as_str(), "--token", "Zq7-s3cr3t-wrong"][..],
            &["--tcp", address.as_str()],
        ] {
            let mut mcp = sandbox.session(&[], args);
            let error = mcp.fail("slktr_status", json!({}));
            assert_eq!(error["kind"], "unauthorized", "{args:?}: {error}");
            let (stdout, stderr) = mcp.finish();
            clean(&stdout);
            clean(&stderr);
        }

        // Exit code and stderr of a child that must not serve.
        let startup = |env: &[(&str, &str)], args: &[&str]| {
            let mut child = sandbox.command(env, args).spawn().unwrap();
            drop(child.stdin.take());
            let stdout = drain(child.stdout.take().unwrap());
            let stderr = drain(child.stderr.take().unwrap());
            let code = wait(&mut child).code();
            let stderr = stderr.join().unwrap();
            assert_eq!(stdout.join().unwrap(), "", "{args:?}: {stderr}");
            clean(&stderr);
            (code, stderr)
        };
        let joined = format!("--token{TOKEN}");
        let with_token = [("SLKTR_IPC_TOKEN", TOKEN)];
        for env in [&with_token[..], &[]] {
            for args in [
                &["--token", TOKEN][..],
                &["--token", TOKEN, "nonsense"],
                &[&joined],
                &["--token", TOKEN, "--tcp", &address, "--endpoint", "x"],
                // A token in the wrong flag.
                &["--tcp", TOKEN],
            ] {
                let (code, stderr) = startup(env, args);
                assert_eq!(code, Some(2), "{args:?}: {stderr}");
                assert!(!stderr.is_empty(), "{args:?}");
            }
        }
        let (code, stderr) = startup(&with_token, &[TOKEN]);
        assert_eq!(code, Some(2), "{stderr}");
        let (code, help) = startup(&with_token, &["--help"]);
        assert_eq!(code, Some(0), "{help}");
        assert!(help.contains("--token"), "{help}");
    }
    // A broken tcp variable only disables live tools.
    {
        let sandbox = Sandbox::new();
        let file = sandbox.file("a.wav", b"a");
        let mut mcp = sandbox.session(&[("SLKTR_IPC_TCP", "localhost:nope")], &[]);
        mcp.ok("slktr_library_scan", json!({"paths": [file]}));
        assert_eq!(mcp.ok("slktr_library_search", json!({}))["total"], 1);
        for (tool, arguments) in [
            ("slktr_status", json!({})),
            ("slktr_deck_status", json!({"deck": "a"})),
        ] {
            assert_eq!(mcp.fail(tool, arguments)["kind"], "config", "{tool}");
        }
        let (_, stderr) = mcp.finish();
        assert!(stderr.contains("SLKTR_IPC_TCP"), "{stderr}");
    }
}

#[test]
fn equipment_tools_use_the_sandbox_settings_folder() {
    let sandbox = Sandbox::new();
    let (_server, name, _seen) = serve(answer);
    let mut mcp = sandbox.session(&[("SLKTR_IPC_ENDPOINT", &name)], &[]);

    let list = mcp.ok("slktr_test_list", json!({}));
    let tests = list["tests"].as_array().unwrap();
    assert!(!tests.is_empty(), "{list}");
    assert_eq!(list["pending_changes"], json!([]), "{list}");
    assert_eq!(list["unfinished_session"], Value::Null, "{list}");

    // The test app reports both decks playing, so an ordinary start is refused.
    let first = "A3";
    let refused = mcp.fail(
        "slktr_test_start",
        json!({"tests": [first], "person_agreed": true}),
    );
    assert_eq!(refused["kind"], "busy", "{refused}");
    assert_eq!(
        mcp.ok("slktr_test_view", json!({})),
        json!({"active": false})
    );

    let started = mcp.ok(
        "slktr_test_start",
        json!({"tests": [first], "person_agreed": true, "during_playback_agreed": true}),
    );
    assert_eq!(started["active"], true, "{started}");
    // A second call can open the folder again: the first call released it.
    let view = mcp.ok("slktr_test_view", json!({}));
    assert_eq!(view["active"], true, "{view}");
    let folder = sandbox.path("SLKTR").join("equipment-tests");
    assert!(
        folder.is_dir(),
        "the session must live under the temporary APPDATA folder"
    );
    let finished = mcp.ok("slktr_test_finish", json!({}));
    assert!(finished["report"]["text"].is_string(), "{finished}");
    mcp.finish();
}

#[test]
fn transfer_tools_only_tell_until_they_are_told_to_apply() {
    let sandbox = Sandbox::new();
    drop(sandbox.db());
    let tracks = || sandbox.load().library.entries.len();
    for name in ["a.wav", "b.wav"] {
        sandbox.file(&format!("dj/{name}"), name.as_bytes());
    }
    let source = sandbox.file("dj/Set.m3u8", b"a.wav\nb.wav\n");
    let mut mcp = sandbox.session(&[], &[]);
    let import = |more: Value| {
        let mut args = json!({"source": source});
        args.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        args
    };
    let told = mcp.ok("slktr_library_import", import(json!({})));
    assert_eq!(
        (&told["applied"], &told["added"]),
        (&json!(false), &json!(2))
    );
    assert_eq!(tracks(), 0);
    let done = mcp.ok("slktr_library_import", import(json!({"apply": true})));
    assert_eq!((&done["applied"], tracks()), (&json!(true), 2));
    let backup = done["backup"].as_str().unwrap().to_owned();

    std::fs::write(&source, "a.wav\n").unwrap();
    let mirror = json!({"mirror": true, "apply": true});
    let error = mcp.fail("slktr_library_import", import(mirror));
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("removes 1 tracks")
    );
    assert_eq!(tracks(), 2);

    let error = mcp.fail(
        "slktr_library_restore",
        json!({"backup": backup, "apply": true}),
    );
    assert!(error["message"].as_str().unwrap().contains("explicit"));
    assert_eq!(tracks(), 2);

    let lists = sandbox.path("lists");
    let song = sandbox.load().library.entries[0].path.clone();
    sandbox
        .db()
        .set_track_tags(&song, None, Some("Stalag"), &["heavy".to_owned()])
        .unwrap();
    let mut args = json!({"format": "m3u8", "path": lists});
    let told = mcp.ok("slktr_library_export", args.clone());
    let left_out = told["left_out"].to_string();
    assert!(left_out.contains("tags, riddim"), "{left_out}");
    assert_eq!(told["playlists"], 1);
    assert!(!lists.exists());
    args["apply"] = json!(true);
    mcp.ok("slktr_library_export", args);
    assert_eq!(std::fs::read_dir(&lists).unwrap().count(), 1);
    assert_eq!(mcp.finish().1, "");
}
