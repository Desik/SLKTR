//! End to end: the `slktr-cli` binary against temporary databases and test IPC servers.
//!
//! Children never see the user's settings or library, and can only reach a server started here.

use serde_json::{Value, json};
use slktr_core::crate_list::CrateEntry;
use slktr_core::db::{LibraryDb, LibrarySnapshot};
use slktr_core::smart_crate::{
    MatchMode, SmartCrate, SmartCrateRule, TextMatchOp, evaluate_smart_crate,
};
use slktr_core::track_meta::{
    BpmMultiplier, FileFingerprint, MusicalKey, TrackAnalysis, path_cache_key,
};
use slktr_ipc::protocol::{
    APP_TIMEOUT, AppSettingsResult, AppStatusResult, AudioDevicesResult, BeatJumpParams,
    Command as AppCommand, DeckId, DeckLoadParams, DeckParams, DeckStatusResult, EchoDivision,
    EchoStatus, EchoTimeMode, FxReturnStatus, FxSendPair, FxSendsStatus, FxSetParams,
    FxStatusResult, INTERNAL_ERROR, InstantDoubleParams, IsolatorMode, Locale, MicCaptureKind,
    MicSetParams, MicStatusResult, MidiLearnBindParams, MidiLearnStartParams,
    MidiLearnStatusResult, MidiMonitorEvent, MidiMonitorResult, MidiPortsParams, MidiPortsResult,
    MidiPresetListResult, MidiPresetLoadParams, MidiPresetSaveParams, MidiPresetSaveResult,
    MidiSetParams, MidiStatusResult, MidiTargetsResult, NoParams, PingResult, REJECTED,
    RecordMarkerParams, RecordMarkerResult, RecordState, RecordStatusResult, ReloadResult, Reply,
    ReverbKind, ReverbStatus, RpcError, TooltipMode,
};
use slktr_ipc::{Endpoint, IpcServer, TcpConfig};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
        "slt-{}-{nanos}-{}",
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
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_slktr-cli"));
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
            .current_dir(&self.dir)
            .arg("--db")
            .arg(self.database())
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn run(&self, args: &[&str]) -> Run {
        finish(self.command(args))
    }

    fn run_env(&self, env: &[(&str, &str)], args: &[&str]) -> Run {
        let mut command = self.command(args);
        command.envs(env.iter().copied());
        finish(command)
    }

    /// Runs with lines on stdin, as a terminal or a pipe would send them.
    fn run_stdin(&self, args: &[&str], input: &str) -> Run {
        let mut command = self.command(args);
        command.stdin(Stdio::piped());
        let mut child = command.spawn().unwrap();
        {
            let mut stdin = child.stdin.take().unwrap();
            let _ = stdin.write_all(input.as_bytes());
        }
        let stdout = drain(child.stdout.take().unwrap());
        let stderr = drain(child.stderr.take().unwrap());
        let status = wait(&mut child);
        Run {
            code: status.code().expect("exit code"),
            stdout: stdout.join().unwrap(),
            stderr: stderr.join().unwrap(),
        }
    }
}

#[derive(Debug)]
struct Run {
    code: i32,
    stdout: String,
    stderr: String,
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
            panic!("slktr-cli did not finish within {DEADLINE:?}");
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn drain(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).unwrap();
        String::from_utf8(bytes).expect("output is UTF-8")
    })
}

fn finish(mut command: Command) -> Run {
    let mut child = command.spawn().unwrap();
    let stdout = drain(child.stdout.take().unwrap());
    let stderr = drain(child.stderr.take().unwrap());
    let status = wait(&mut child);
    Run {
        code: status.code().expect("exit code"),
        stdout: stdout.join().unwrap(),
        stderr: stderr.join().unwrap(),
    }
}

/// Exactly one JSON document; `from_str` rejects anything after it.
fn document(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not one JSON document ({e}): {text:?}"))
}

impl Run {
    #[track_caller]
    fn ok(self) -> Self {
        assert_eq!(self.code, 0, "{self:?}");
        self
    }

    /// Success with `--json`.
    #[track_caller]
    fn json(self) -> Value {
        assert_eq!((self.code, self.stderr.as_str()), (0, ""), "{self:?}");
        document(&self.stdout)
    }

    /// Failure with `--json`; returns the `error` object.
    #[track_caller]
    fn json_error(self, code: i32) -> Value {
        assert_eq!(
            (self.code, self.stdout.as_str()),
            (code, ""),
            "{}",
            self.stderr
        );
        let mut envelope = document(&self.stderr);
        assert_eq!(envelope.as_object().unwrap().len(), 1, "{envelope}");
        assert_eq!(envelope["error"]["exit_code"], code, "{envelope}");
        assert!(envelope["error"]["message"].is_string(), "{envelope}");
        envelope["error"].take()
    }
}

// ── Test servers and data ─────────────────────────────────────────────────────────────────

type Seen = Arc<Mutex<Vec<AppCommand>>>;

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
        eq_low_db: 2.0,
        eq_high_db: -1.0,
        mute: false,
        ptt_active: false,
        talkover_enabled: true,
        talkover_depth_db: -12.0,
        talkover_threshold_db: -28.0,
        talkover_duck_db: 0.0,
        talkover_active: false,
        echo_send: 0.3,
        reverb_send: 0.2,
        pitch_st: -4.0,
        voice_filter: 0.6,
        peak_level: 0.5,
        rms_level: 0.25,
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
            kind: ReverbKind::Room,
            decay: 0.7,
            damping: 0.4,
            tone: 0.6,
            pre_delay_ms: 25.0,
            return_level: 0.55,
        },
        master_return: FxReturnStatus {
            level: 0.9,
            hpf_hz: 120.0,
            kill: false,
        },
        sends: FxSendsStatus {
            deck_a: FxSendPair {
                echo: 0.4,
                reverb: 0.1,
            },
            deck_b: FxSendPair {
                echo: 0.25,
                reverb: 0.25,
            },
            mic: FxSendPair {
                echo: 0.3,
                reverb: 0.2,
            },
            siren: FxSendPair {
                echo: 0.3,
                reverb: 0.5,
            },
        },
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

fn answer(command: &AppCommand) -> Result<Reply, RpcError> {
    Ok(match command {
        AppCommand::AppPing(_) => Reply::Ping(PingResult {
            version: "9.9.9".into(),
            pid: 4242,
        }),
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
                    "talkover_active": false, "talkover_duck_db": 0.0,
                    "peak_level": 0.5, "rms_level": 0.25
                },
                "fx": {
                    "echo_enabled": true, "echo_sync": true, "echo_ping_pong": true,
                    "reverb_enabled": true, "reverb_kind": "room",
                    "return_level": 0.9, "return_hpf_hz": 120.0, "return_kill": false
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
            generation: 1,
            devices: vec![],
        }),
        AppCommand::MidiTargets(_) => Reply::MidiTargets(MidiTargetsResult { targets: vec![] }),
        AppCommand::RecordStart(_) | AppCommand::RecordStop(_) | AppCommand::RecordStatus(_) => {
            Reply::RecordStatus(RecordStatusResult {
                state: RecordState::Recording,
                seconds: 3754.0,
                bytes: 1_400_000_000,
                multitrack: true,
                tracks: 14,
                markers: 2,
                lost_seconds: 0.0,
                free_bytes: Some(9_000_000_000),
                minutes_left: Some(190),
            })
        }
        AppCommand::RecordMarker(_) => Reply::RecordMarker(RecordMarkerResult {
            number: 3,
            seconds: 65.0,
        }),
        AppCommand::MidiMonitor(params) => Reply::MidiMonitor(monitor_result(params.after)),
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
        AppCommand::MidiPresetSave(params) => Reply::MidiPresetSave(MidiPresetSaveResult {
            name: params.name.clone(),
            binding_count: 40,
            led_rule_count: 1,
        }),
        AppCommand::LibraryReload(_) => Reply::Reload(ReloadResult {
            tracks: 3,
            crates: 2,
            smart_crates: 1,
        }),
        _ => Reply::ACK,
    })
}

fn monitor_result(after: Option<u64>) -> MidiMonitorResult {
    match after {
        None => MidiMonitorResult {
            latest: 0,
            missed: 0,
            events: vec![],
        },
        Some(0) => MidiMonitorResult {
            latest: 1,
            missed: 0,
            events: vec![MidiMonitorEvent {
                number: 1,
                source: "ch1:cc19".into(),
                value: 42,
                target: Some("param:deck_a_fader".into()),
                before: Some(0.0),
                after: Some(-6.5),
                waiting: true,
            }],
        },
        Some(_) => MidiMonitorResult {
            latest: 1,
            missed: 0,
            events: vec![],
        },
    }
}

type Answer = fn(&AppCommand) -> Result<Reply, RpcError>;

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

/// Tracks that exist only in the database; `edit` describes the analysis, if any.
fn seed(sandbox: &Sandbox, file: &str, edit: Option<&dyn Fn(&mut TrackAnalysis)>) -> PathBuf {
    let path = sandbox.path(file);
    let mut db = sandbox.db();
    db.import_tracks(&[CrateEntry::from_path(path.clone()).unwrap()])
        .unwrap();
    if let Some(edit) = edit {
        let mut analysis = TrackAnalysis::default();
        edit(&mut analysis);
        db.merge_analysis(&path, FileFingerprint::default(), &analysis)
            .unwrap();
    }
    path
}

fn described(
    bpm: f64,
    key: &'static str,
    genre: &'static str,
    riddim: &'static str,
    tags: &'static [&'static str],
) -> impl Fn(&mut TrackAnalysis) {
    move |analysis| {
        analysis.set_bpm(bpm, 0.9);
        analysis.set_key(MusicalKey::parse(key).unwrap(), 0.9);
        analysis.genre = Some(genre.into()).filter(|g: &String| !g.is_empty());
        analysis.riddim = Some(riddim.into()).filter(|r: &String| !r.is_empty());
        analysis.tags = tags.iter().map(|t| (*t).to_owned()).collect();
    }
}

fn titles(report: &Value) -> Vec<&str> {
    report["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect()
}

/// 16-bit mono PCM at 22.05 kHz, 12 s. With `bpm`, a decaying kick-like burst on every beat.
fn wav(bpm: Option<f64>) -> Vec<u8> {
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
        let sample = bpm.map_or(0.0, |bpm| {
            let t = f64::from(frame) / f64::from(RATE);
            let since = t % (60.0 / bpm);
            (std::f64::consts::TAU * 110.0 * since).sin() * (-since * 30.0).exp() * 0.9
        });
        bytes.extend(((sample * f64::from(i16::MAX)) as i16).to_le_bytes());
    }
    bytes
}

// ── Library ───────────────────────────────────────────────────────────────────────────────

#[test]
fn library_scan_analyze_and_tag_keep_user_data() {
    // Scan is the only command that creates the library.
    {
        let sandbox = Sandbox::new();
        for args in [
            &["library", "search"][..],
            &["library", "analyze"],
            &["library", "tag", "a.wav", "--genre", "Dub"],
            &["crates", "list"],
            &["crates", "show", "x"],
            &["smart-crates", "list"],
            &["smart-crates", "eval", "x"],
        ] {
            let mut args = args.to_vec();
            args.push("--json");
            assert_eq!(sandbox.run(&args).json_error(1)["kind"], "failed");
        }
        sandbox.file("music/a.wav", b"a");
        sandbox.file("music/deeper/b.mp3", b"b");
        sandbox.file("music/notes.txt", b"n");
        for bad in ["music/notes.txt", "music/missing.wav"] {
            sandbox
                .run(&["library", "scan", "music/a.wav", bad, "--json"])
                .json_error(1);
        }
        assert!(!sandbox.database().exists());

        let scan = ["library", "scan", "music", "music/a.wav", "--json"];
        let first = sandbox.run(&scan).json();
        assert_eq!((&first["found"], &first["added"]), (&json!(2), &json!(2)));
        let second = sandbox.run(&scan).json();
        assert_eq!((&second["found"], &second["added"]), (&json!(2), &json!(0)));
        let library = sandbox.load().library;
        assert_eq!(library.entries.len(), 2);
        let roots: Vec<String> = library.folders.iter().map(|f| path_cache_key(f)).collect();
        assert_eq!(roots, [path_cache_key(&sandbox.path("music"))]);
    }
    // Analyze progresses past failures and keeps user metadata.
    {
        let sandbox = Sandbox::new();
        sandbox.file("music/a_corrupt.wav", b"this is not audio");
        sandbox.file("music/b_click.wav", &wav(Some(120.0)));
        sandbox.file("music/c_silent.wav", &wav(None));
        sandbox.run(&["library", "scan", "music"]).ok();
        sandbox
            .run(&[
                "library",
                "tag",
                "music/b_click.wav",
                "--riddim",
                "Stalag",
                "--add-tag",
                "Heavy",
            ])
            .ok();

        // A partial failure reports the good results on stdout and one error on stderr.
        let analyze = |extra: &[&str]| {
            let mut args = vec!["library", "analyze", "--json"];
            args.extend(extra);
            let run = sandbox.run(&args);
            assert_eq!(run.code, 1, "{run:?}");
            let error = document(&run.stderr);
            assert_eq!(error["error"]["exit_code"], 1);
            let report = document(&run.stdout);
            let failed = report["failed"].as_array().unwrap();
            assert_eq!(failed.len(), 1, "{report}");
            assert!(
                failed[0]["path"]
                    .as_str()
                    .unwrap()
                    .ends_with("a_corrupt.wav")
            );
            report
        };
        let analyzed = |report: &Value| -> Vec<String> {
            report["analyzed"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["title"].as_str().unwrap().to_owned())
                .collect()
        };
        let check_click = |track: &Value| {
            let bpm = track["bpm"].as_f64().expect("a BPM for the click track");
            assert!((bpm - 120.0).abs() < 1.5, "BPM {bpm}");
            assert_eq!(track["riddim"], "Stalag");
            assert_eq!(track["tags"], json!(["Heavy"]));
        };

        let first = analyze(&["--limit", "1"]);
        assert_eq!(analyzed(&first), ["b_click"]);
        assert_eq!(first["remaining"], 1);
        check_click(&first["analyzed"][0]);
        let second = analyze(&["--limit", "1"]);
        assert_eq!(analyzed(&second), ["c_silent"]);
        assert_eq!(second["analyzed"][0]["bpm"], Value::Null);
        // Neither the finished click nor the BPM-less silence is selected again.
        assert!(analyzed(&analyze(&[])).is_empty());
        let all = analyze(&["--all"]);
        assert_eq!(analyzed(&all), ["b_click", "c_silent"]);
        check_click(&all["analyzed"][0]);
    }
    // Tag edits and offline writes.
    {
        let sandbox = Sandbox::new();
        let file = sandbox.file("music/a.wav", b"a");
        sandbox.run(&["library", "scan", "music"]).ok();
        let key = path_cache_key(&file);
        let file = file.to_str().unwrap();
        let tag = |track: &str, edit: &[&str]| {
            let mut args = vec!["library", "tag", track, "--json"];
            args.extend(edit);
            sandbox.run(&args).json()
        };

        // With no app running the write succeeds and is silent about the reload.
        let added = tag("music/a.wav", &["--add-tag", "Dub", "--add-tag", "DUB"]);
        assert_eq!(added["track"]["tags"], json!(["Dub"]));
        assert_eq!(
            (&added["changed"], &added["reloaded"]),
            (&true.into(), &false.into())
        );
        assert!(added.get("reload_error").is_none(), "{added}");
        let human = sandbox
            .run(&["library", "tag", "music/a.wav", "--genre", "Roots"])
            .ok();
        assert_eq!(human.stderr, "");

        for (track, edit) in [
            (file, &["--add-tag", "dub"][..]),
            (&key, &["--genre", "Roots"]),
            (file, &["--remove-tag", "absent"]),
        ] {
            assert_eq!(tag(track, edit)["changed"], false, "{edit:?}");
        }
        assert_eq!(
            tag(&key, &["--remove-tag", "dUb"])["track"]["tags"],
            json!([])
        );
        let set = tag(
            file,
            &[
                "--set-tags",
                "Steppers, heavy,STEPPERS",
                "--riddim",
                "Stalag",
            ],
        );
        assert_eq!(set["track"]["tags"], json!(["Steppers", "heavy"]));
        let cleared = tag(file, &["--set-tags", "", "--genre", " ", "--riddim", ""]);
        assert_eq!(cleared["changed"], true);
        assert_eq!(cleared["track"]["tags"], json!([]));
        assert_eq!(cleared["track"]["genre"], Value::Null);
        assert_eq!(cleared["track"]["riddim"], Value::Null);

        let conflict = [
            "library",
            "tag",
            file,
            "--set-tags",
            "a",
            "--add-tag",
            "b",
            "--json",
        ];
        assert_eq!(sandbox.run(&conflict).json_error(2)["kind"], "usage");
        sandbox
            .run(&["library", "tag", "nope.wav", "--genre", "x", "--json"])
            .json_error(1);
    }
}

#[test]
fn library_search_and_crates() {
    // Search filters order and output.
    {
        let sandbox = Sandbox::new();
        let uni = "Alpha Ünïcode 低音";
        seed(
            &sandbox,
            &format!("{uni}.wav"),
            Some(&described(
                140.0,
                "Am",
                "Dub",
                "Sleng Teng",
                &["Roots", "Heavy"],
            )),
        );
        let half = described(70.0, "C", "", "", &["Heavy"]);
        seed(
            &sandbox,
            "beta.wav",
            Some(&|a: &mut TrackAnalysis| {
                half(a);
                a.bpm_multiplier = BpmMultiplier::Double;
            }),
        );
        seed(
            &sandbox,
            "Gamma.wav",
            Some(&described(174.0, "F#m", "Jungle", "", &[])),
        );
        seed(
            &sandbox,
            "delta.wav",
            Some(&described(87.0, "Em", "", "", &[])),
        );
        seed(&sandbox, "Epsilon.wav", None);

        let search = |filters: &[&str]| {
            let mut args = vec!["library", "search", "--json"];
            args.extend(filters);
            sandbox.run(&args).json()
        };
        let everything = [uni, "beta", "delta", "Epsilon", "Gamma"];
        for (filters, expected) in [
            (&[][..], &everything[..]),
            (&["--bpm-min", "140", "--bpm-max", "140"], &[uni, "beta"]),
            (&["--bpm-min", "141"], &["Gamma"]),
            (&["--bpm-max", "87"], &["delta"]),
            (&["--key", "Am"], &[uni]),
            (&["--key", "8A"], &[uni]),
            (&["--key", "Am", "--harmonic"], &[uni, "beta", "delta"]),
            (&["--riddim", "sleng"], &[uni]),
            (&["--tag", "HEAVY"], &[uni, "beta"]),
            (&["--tag", "heavy", "--tag", "roots"], &[uni]),
            (&["DUB ünïcode"], &[uni]),
            (
                &["--bpm-min", "140", "--tag", "heavy", "--key", "C"],
                &["beta"],
            ),
            (&["nothing-like-this"], &[]),
        ] {
            let report = search(filters);
            assert_eq!(titles(&report), expected, "{filters:?}");
            assert_eq!(report["total"], expected.len(), "{filters:?}");
        }
        let limited = search(&["--limit", "2"]);
        assert_eq!(titles(&limited), &everything[..2]);
        assert_eq!(limited["total"], 5);

        for bad in [
            &["--key", "H#"][..],
            &["--bpm-min", "150", "--bpm-max", "100"],
            &["--bpm-min=-1"],
            &["--harmonic"],
            &["--limit", "0"],
        ] {
            let mut args = vec!["library", "search", "--json"];
            args.extend(bad);
            assert_eq!(sandbox.run(&args).json_error(2)["kind"], "usage", "{bad:?}");
        }

        let human = sandbox.run(&["library", "search", "--limit", "1"]).ok();
        assert!(human.stdout.starts_with("TITLE"), "{}", human.stdout);
        assert!(human.stdout.contains(uni), "{}", human.stdout);
        assert!(
            human.stdout.ends_with("showing 1 of 5 tracks\n"),
            "{}",
            human.stdout
        );
        assert_eq!(human.stderr, "");
    }
    // Crates and smart crates.
    {
        let sandbox = Sandbox::new();
        let tagged = |bpm| Some(described(bpm, "Am", "", "", &["Heavy"]));
        let a = seed(&sandbox, "a.wav", tagged(140.0).as_ref().map(|f| f as _));
        let b = seed(&sandbox, "b.wav", tagged(90.0).as_ref().map(|f| f as _));
        let c = seed(&sandbox, "c.wav", tagged(141.0).as_ref().map(|f| f as _));
        let smart = SmartCrate {
            id: "heavy-140".into(),
            name: "Heavy 140".into(),
            match_mode: MatchMode::All,
            rules: vec![
                SmartCrateRule::RiddimTag {
                    op: TextMatchOp::Equals,
                    value: "heavy".into(),
                },
                SmartCrateRule::Bpm {
                    min: Some(138.0),
                    max: Some(142.0),
                    half_double: false,
                },
            ],
        };
        {
            let mut db = sandbox.db();
            db.set_crate_tracks("Warmup", &[c.clone(), a.clone()])
                .unwrap();
            db.set_crate_tracks("Peak Time", std::slice::from_ref(&b))
                .unwrap();
            db.upsert_smart_crate(&smart).unwrap();
        }
        let run = |args: &[&str]| {
            let mut args = args.to_vec();
            args.push("--json");
            sandbox.run(&args)
        };

        assert_eq!(
            run(&["crates", "list"]).json()["crates"],
            json!([
                {"number": 1, "name": "Warmup", "tracks": 2},
                {"number": 2, "name": "Peak Time", "tracks": 1}
            ])
        );
        for wanted in ["warmup", "1"] {
            let shown = run(&["crates", "show", wanted]).json();
            assert_eq!(shown["name"], "Warmup");
            assert_eq!(titles(&shown), ["c", "a"]);
        }
        run(&["crates", "show", "3"]).json_error(1);

        let snapshot = sandbox.load();
        let expected = evaluate_smart_crate(&snapshot.library, &snapshot.analysis, &smart);
        assert_eq!(expected, [path_cache_key(&a), path_cache_key(&c)]);
        assert_eq!(
            run(&["smart-crates", "list"]).json()["smart_crates"][0]["tracks"],
            2
        );
        for wanted in ["heavy 140", "heavy-140"] {
            let report = run(&["smart-crates", "eval", wanted]).json();
            let keys: Vec<&str> = report["tracks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["path_key"].as_str().unwrap())
                .collect();
            assert_eq!(keys, expected);
        }
        let limited = run(&["smart-crates", "eval", "Heavy 140", "--limit", "1"]).json();
        assert_eq!(
            (&limited["total"], titles(&limited)),
            (&json!(2), vec!["a"])
        );
        run(&["smart-crates", "eval", "nope"]).json_error(1);
    }
}

// ── The running app ───────────────────────────────────────────────────────────────────────

#[test]
fn live_commands_reach_the_app() {
    // Live commands reach the app.
    {
        let sandbox = Sandbox::new();
        let (_server, name, seen) = serve(answer);
        let run = |args: &[&str]| sandbox.run_env(&[("SLKTR_IPC_ENDPOINT", &name)], args);
        let sent = |args: &[&str]| {
            let mut args = args.to_vec();
            args.push("--json");
            let reply = run(&args).json();
            let mut commands = take(&seen);
            assert_eq!(commands.len(), 1, "{args:?}: {commands:?}");
            (reply, commands.remove(0))
        };
        let (a, b) = (DeckId::A, DeckId::B);
        let on = |deck| DeckParams { deck };

        let (ping, command) = sent(&["ping"]);
        assert_eq!(ping, json!({"version": "9.9.9", "pid": 4242}));
        assert_eq!(command, AppCommand::AppPing(NoParams {}));
        let (status, command) = sent(&["status"]);
        assert_eq!(
            (&status["pid"], &status["deck_b"]["deck"]),
            (&json!(4242), &json!("b"))
        );
        assert_eq!(command, AppCommand::AppStatus(NoParams {}));
        let (settings, command) = sent(&["settings", "status"]);
        assert_eq!(
            settings,
            json!({"tooltip_mode": "detailed", "locale": "en", "isolator_mode": "sound_system"})
        );
        assert_eq!(command, AppCommand::AppSettings(NoParams {}));
        let (changed, command) = sent(&[
            "settings",
            "set",
            "--tooltip-mode",
            "simple",
            "--locale",
            "es",
            "--isolator-mode",
            "club",
        ]);
        assert_eq!(
            changed,
            json!({"tooltip_mode": "simple", "locale": "es", "isolator_mode": "club"})
        );
        assert_eq!(
            command,
            AppCommand::AppSet(slktr_ipc::protocol::AppSetParams {
                tooltip_mode: Some(TooltipMode::Simple),
                locale: Some(Locale::Es),
                isolator_mode: Some(IsolatorMode::Club),
            })
        );
        for (verb, expected) in [
            ("start", AppCommand::RecordStart(NoParams {})),
            ("stop", AppCommand::RecordStop(NoParams {})),
            ("status", AppCommand::RecordStatus(NoParams {})),
        ] {
            let (reply, command) = sent(&["record", verb]);
            assert_eq!(command, expected);
            assert_eq!(reply["state"], "recording");
        }
        let (marker, command) = sent(&["record", "marker", "Side B"]);
        assert_eq!(marker, json!({"number": 3, "seconds": 65.0}));
        let title = Some("Side B".into());
        assert_eq!(
            command,
            AppCommand::RecordMarker(RecordMarkerParams { title })
        );
        let (deck, command) = sent(&["deck", "status", "a"]);
        assert_eq!(deck["title"], "Dub One");
        assert_eq!(command, AppCommand::DeckStatus(on(a)));
        let (reload, command) = sent(&["reload"]);
        assert_eq!(reload, json!({"tracks": 3, "crates": 2, "smart_crates": 1}));
        assert_eq!(command, AppCommand::LibraryReload(NoParams {}));

        let jump = |beats| AppCommand::DeckBeatJump(BeatJumpParams { deck: a, beats });
        let double = |to| AppCommand::DeckInstantDouble(InstantDoubleParams::onto(to));
        for (args, expected) in [
            (&["deck", "play", "a"][..], AppCommand::DeckPlay(on(a))),
            (&["deck", "pause", "B"], AppCommand::DeckPause(on(b))),
            (&["deck", "toggle", "a"], AppCommand::DeckTogglePlay(on(a))),
            (&["deck", "cue", "b"], AppCommand::DeckCue(on(b))),
            (&["deck", "jump", "a", "-4"], jump(-4)),
            (&["deck", "jump", "a", "8"], jump(8)),
            (&["deck", "double", "a", "b"], double(b)),
            // One deck names the source; the other one is the target.
            (&["deck", "double", "b"], double(a)),
        ] {
            let (reply, command) = sent(args);
            assert_eq!(command, expected, "{args:?}");
            assert_eq!(reply, json!({"ok": true}), "{args:?}");
        }
        // The flag may also come before a negative number's command.
        run(&["--json", "deck", "jump", "a", "-4"]).json();
        assert_eq!(take(&seen), [jump(-4)]);

        sandbox.file("x.wav", b"x");
        let load = |track: &str| match sent(&["deck", "load", "b", track]).1 {
            AppCommand::DeckLoad(DeckLoadParams {
                deck: DeckId::B,
                path_key_or_path,
            }) => path_key_or_path,
            other => panic!("{other:?}"),
        };
        let loaded = load("x.wav");
        assert!(Path::new(&loaded).is_absolute(), "{loaded}");
        assert_eq!(Path::new(&loaded), sandbox.path("x.wav"));
        assert_eq!(load("some/Library Key.wav"), "some/Library Key.wav");

        for bad in [
            &["deck", "double", "a", "a"][..],
            &["deck", "jump", "a", "0"],
            &["deck", "play", "c"],
            &["settings", "set"],
            &["settings", "set", "--tooltip-mode", "loud"],
            &["settings", "set", "--locale", "fr"],
        ] {
            let mut args = bad.to_vec();
            args.push("--json");
            run(&args).json_error(2);
        }
        assert!(take(&seen).is_empty());

        let status = run(&["status"]).ok();
        assert!(
            status
                .stdout
                .lines()
                .any(|line| line.starts_with("pid") && line.ends_with("4242")),
            "{}",
            status.stdout
        );
        take(&seen);

        let human = run(&["deck", "play", "a"]).ok();
        assert_eq!(
            (human.stdout.as_str(), human.stderr.as_str()),
            ("Deck A: play accepted\n", "")
        );
    }
    // Mic fx and midi commands reach the app.
    {
        let sandbox = Sandbox::new();
        let (_server, name, seen) = serve(answer);
        let run = |line: &str, extra: &[&str]| {
            let args: Vec<&str> = line
                .split_whitespace()
                .chain(extra.iter().copied())
                .collect();
            sandbox.run_env(&[("SLKTR_IPC_ENDPOINT", &name)], &args)
        };

        let mic_set = "mic set --enabled true --device Booth --gain -6 --hpf 90 --eq-low 2 \
                   --eq-high -1 --mute false --talkover true --talkover-depth -12 \
                   --talkover-threshold -28 --echo-send 0.3 --reverb-send 0.2 \
                   --pitch-st -4 --voice-filter 0.6";
        let fx_set = "fx set --echo-enabled true --echo-time 375 --echo-sync true \
                  --echo-division 1/8d --echo-feedback 0.65 --echo-tone 0.5 --echo-filter 2500 \
                  --echo-saturation 0.4 --echo-ping-pong true --echo-to-reverb 0.35 \
                  --echo-return 1.25 --echo-time-mode CLEAN --reverb-enabled false --reverb-kind room \
                  --reverb-decay 0.7 --reverb-damping 0.45 --reverb-tone 0.6 \
                  --reverb-pre-delay 25 --reverb-return 1.5 --return-level 0.9 \
                  --return-hpf 120 --return-kill false --deck-a-echo 0.11 --deck-a-reverb 0.12 \
                  --deck-b-echo 0.13 --deck-b-reverb 0.14 --mic-echo 0.15 --mic-reverb 0.16 \
                  --siren-echo 0.17 --siren-reverb 0.18";
        // Each line, the one command it sends, and a member of the reply it prints.
        for (line, sent, member, value) in [
            (
                "mic status",
                AppCommand::MicStatus(NoParams {}),
                "/capture_state",
                json!("open"),
            ),
            (
                mic_set,
                AppCommand::MicSet(MicSetParams {
                    enabled: Some(true),
                    device: Some("Booth".into()),
                    gain_db: Some(-6.0),
                    hpf_hz: Some(90.0),
                    eq_low_db: Some(2.0),
                    eq_high_db: Some(-1.0),
                    mute: Some(false),
                    talkover_enabled: Some(true),
                    talkover_depth_db: Some(-12.0),
                    talkover_threshold_db: Some(-28.0),
                    echo_send: Some(0.3),
                    reverb_send: Some(0.2),
                    pitch_st: Some(-4.0),
                    voice_filter: Some(0.6),
                }),
                "/device",
                json!("USB Mic"),
            ),
            (
                "fx status",
                AppCommand::FxStatus(NoParams {}),
                "/echo/division",
                json!("1/8d"),
            ),
            (
                fx_set,
                AppCommand::FxSet(FxSetParams {
                    echo_enabled: Some(true),
                    echo_time_ms: Some(375.0),
                    echo_sync: Some(true),
                    echo_division: Some(EchoDivision::DottedEighth),
                    echo_feedback: Some(0.65),
                    echo_tone: Some(0.5),
                    echo_filter_hz: Some(2_500.0),
                    echo_saturation: Some(0.4),
                    echo_ping_pong: Some(true),
                    echo_to_reverb_send: Some(0.35),
                    echo_return_level: Some(1.25),
                    echo_time_mode: Some(EchoTimeMode::Clean),
                    reverb_enabled: Some(false),
                    reverb_kind: Some(ReverbKind::Room),
                    reverb_decay: Some(0.7),
                    reverb_damping: Some(0.45),
                    reverb_tone: Some(0.6),
                    reverb_pre_delay_ms: Some(25.0),
                    reverb_return_level: Some(1.5),
                    return_level: Some(0.9),
                    return_hpf_hz: Some(120.0),
                    return_kill: Some(false),
                    deck_a_echo_send: Some(0.11),
                    deck_a_reverb_send: Some(0.12),
                    deck_b_echo_send: Some(0.13),
                    deck_b_reverb_send: Some(0.14),
                    mic_echo_send: Some(0.15),
                    mic_reverb_send: Some(0.16),
                    siren_echo_send: Some(0.17),
                    siren_reverb_send: Some(0.18),
                }),
                "/master_return/hpf_hz",
                json!(120.0),
            ),
            (
                "midi ports --refresh",
                AppCommand::MidiPorts(MidiPortsParams { refresh: true }),
                "/outputs/0",
                json!("Lights"),
            ),
            (
                "midi status",
                AppCommand::MidiStatus(NoParams {}),
                "/input_port",
                json!("Mixer"),
            ),
            (
                "midi set --input auto --output Lights --feedback on --soft-takeover off",
                AppCommand::MidiSet(MidiSetParams {
                    input_port: Some("auto".into()),
                    output_port: Some("Lights".into()),
                    feedback_enabled: Some(true),
                    soft_takeover: Some(false),
                }),
                "/active_preset",
                json!("Club"),
            ),
            (
                "midi learn start param:x --timeout 5000",
                AppCommand::MidiLearnStart(MidiLearnStartParams {
                    target: "param:x".into(),
                    timeout_ms: Some(5000),
                }),
                "/armed_target",
                json!("param:x"),
            ),
            (
                "midi learn cancel",
                AppCommand::MidiLearnCancel(NoParams {}),
                "/saved",
                json!(true),
            ),
            // The other options are covered next to `bind_params`.
            (
                "midi learn bind param:x --cc 19",
                AppCommand::MidiLearnBind(MidiLearnBindParams {
                    target: "param:x".into(),
                    cc: Some(19),
                    ..Default::default()
                }),
                "/last_mapped_source",
                json!("CC 19"),
            ),
            (
                "midi learn status",
                AppCommand::MidiLearnStatus(NoParams {}),
                "/timeout_remaining_ms",
                json!(9500),
            ),
            (
                "midi preset list",
                AppCommand::MidiPresetList(NoParams {}),
                "/presets/1/name",
                json!("Club"),
            ),
            (
                "midi preset load Club",
                AppCommand::MidiPresetLoad(MidiPresetLoadParams {
                    name: "Club".into(),
                }),
                "/active_preset",
                json!("Club"),
            ),
            (
                "midi preset save Mine --overwrite",
                AppCommand::MidiPresetSave(MidiPresetSaveParams {
                    name: "Mine".into(),
                    overwrite: true,
                }),
                "/name",
                json!("Mine"),
            ),
        ] {
            let reply = run(line, &["--json"]).json();
            assert_eq!(reply.pointer(member), Some(&value), "{line}: {reply}");
            assert_eq!(take(&seen), [sent], "{line}");
        }

        // `mic set` and `fx set` require at least one option.
        for bad in ["mic set", "fx set"] {
            let error = run(bad, &["--json"]).json_error(2);
            assert_eq!(error["kind"], "usage", "{bad}");
        }
        assert!(take(&seen).is_empty());

        for (line, expected) in [
            ("status", &["Mic\n", "FX Rack\n", "tooltip mode"][..]),
            (
                "settings status",
                &["tooltip mode", "detailed", "language", "en"],
            ),
            (
                "settings set --locale es",
                &["tooltip mode", "language", "es"],
            ),
            (
                "record status",
                &[
                    "Recording 1:02:34 · 1.4 GB · multitrack · 14 tracks, 2 markers · about 3 hours left",
                ],
            ),
            ("record marker", &["Marker 3 at 1:05"]),
            ("mic status", &["USB Mic"]),
            ("fx status", &["Tape Echo", "FX Sends"]),
            ("midi ports", &["Inputs\n  Mixer\n"]),
            (
                "midi status",
                &["- (missing), wanted: Lights\n", "40 bindings, 1 LED rule\n"],
            ),
            (
                "midi learn status",
                &["CC 19 to action:play:a\n", "9.5 s\n"],
            ),
            ("midi preset list", &["* Club (saved): 40 bindings"]),
            ("midi preset save Club", &["Saved preset Club: 40 bindings"]),
        ] {
            let stdout = run(line, &[]).ok().stdout;
            for text in expected {
                assert!(stdout.contains(text), "{line}: {stdout}");
            }
        }
    }
    // Midi monitor prints one line per message in text and json.
    {
        let sandbox = Sandbox::new();
        let (_server, name, _) = serve(answer);
        let run = |args: &[&str]| sandbox.run_env(&[("SLKTR_IPC_ENDPOINT", &name)], args);

        let human = run(&["midi", "monitor", "--seconds", "1"]).ok();
        assert_eq!(human.stderr, "", "{human:?}");
        assert_eq!(human.stdout.lines().count(), 1, "{:?}", human.stdout);
        let line = human.stdout.trim_end();
        assert!(line.contains("ch1:cc19"), "{line}");
        assert!(line.contains("42"), "{line}");
        assert!(line.contains("Deck A volume"), "{line}");
        assert!(line.contains("-6.5 dB"), "{line}");
        assert!(line.contains("waiting for pickup"), "{line}");

        let json_run = run(&["midi", "monitor", "--seconds", "1", "--json"]).ok();
        assert_eq!(json_run.stderr, "", "{json_run:?}");
        let events: Vec<Value> = json_run
            .stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(events.len(), 1, "{:?}", json_run.stdout);
        assert_eq!(events[0]["source"], "ch1:cc19");
        assert_eq!(events[0]["value"], 42);
        assert_eq!(events[0]["target"], "param:deck_a_fader");
        assert_eq!(events[0]["after"], -6.5);
        assert_eq!(events[0]["waiting"], true);
    }
}

#[test]
fn library_writes_reload_the_app_only_when_something_changed() {
    let sandbox = Sandbox::new();
    sandbox.file("music/a.wav", b"a");
    let (_server, name, seen) = serve(answer);
    let run = |endpoint: &str, args: &[&str]| {
        sandbox
            .run_env(&[("SLKTR_IPC_ENDPOINT", endpoint)], args)
            .json()
    };
    let reload = [AppCommand::LibraryReload(NoParams {})];

    let scan = ["library", "scan", "music", "--json"];
    assert_eq!(run(&name, &scan)["reloaded"], true);
    assert_eq!(take(&seen), reload);
    assert_eq!(run(&name, &scan)["reloaded"], false);
    assert!(take(&seen).is_empty());

    let tag = [
        "library",
        "tag",
        "music/a.wav",
        "--add-tag",
        "One",
        "--json",
    ];
    let written = run(&name, &tag);
    assert_eq!(
        (&written["changed"], &written["reloaded"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(take(&seen), reload);
    assert_eq!(run(&name, &tag)["reloaded"], false);
    let mut quiet = [
        "library",
        "tag",
        "music/a.wav",
        "--add-tag",
        "Two",
        "--json",
    ]
    .to_vec();
    quiet.push("--no-reload");
    let quiet = run(&name, &quiet);
    assert_eq!(
        (&quiet["changed"], &quiet["reloaded"]),
        (&json!(true), &json!(false))
    );
    assert!(take(&seen).is_empty());

    let (_refusing, refusing, _) = serve(|_| Err(RpcError::rejected("busy saving")));
    let args = [
        "library",
        "tag",
        "music/a.wav",
        "--add-tag",
        "Three",
        "--json",
    ];
    let refused = run(&refusing, &args);
    assert_eq!(
        (&refused["changed"], &refused["reloaded"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(refused["reload_error"], "busy saving");
    let snapshot = sandbox.load();
    let stored = snapshot.analysis.get(&sandbox.path("music/a.wav")).unwrap();
    assert_eq!(stored.tags, ["One", "Two", "Three"]);
}

#[test]
fn tcp_needs_the_token_and_never_prints_it() {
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
    let env = [("SLKTR_IPC_TOKEN", TOKEN)];
    let clean = |run: Run| {
        assert!(!run.stdout.contains("s3cr3t"), "{run:?}");
        assert!(!run.stderr.contains("s3cr3t"), "{run:?}");
        run
    };
    let tcp = |args: &[&str]| {
        let mut all = vec!["--tcp", address.as_str(), "--json"];
        all.extend(args);
        clean(sandbox.run(&all))
    };

    // `--tcp` wins over the (unbound) endpoint variable every child has.
    assert_eq!(tcp(&["--token", TOKEN, "ping"]).json()["pid"], 4242);
    clean(sandbox.run_env(&env, &["--tcp", &address, "ping", "--json"])).json();
    for wrong in [&["--token", "Zq7-s3cr3t-wrong", "ping"][..], &["ping"]] {
        assert_eq!(tcp(wrong).json_error(4)["kind"], "unauthorized");
    }
    let echoed = tcp(&["--token", TOKEN, "deck", "play", "a"]).json_error(4);
    assert_eq!(echoed["message"], "echo <redacted>");

    let joined = format!("--token{TOKEN}");
    for args in [
        &["ping", TOKEN][..],
        &[&joined, "ping"],
        &["--token", TOKEN, "nonsense"],
        &[
            "--token",
            TOKEN,
            "--tcp",
            &address,
            "--endpoint",
            "x",
            "ping",
        ],
        &["deck", "play", TOKEN],
    ] {
        for json in [true, false] {
            let mut args = args.to_vec();
            if json {
                args.insert(0, "--json");
            }
            let run = clean(sandbox.run_env(&env, &args));
            assert_eq!((run.code, run.stdout.as_str()), (2, ""), "{run:?}");
        }
    }
    let misplaced = clean(sandbox.run(&["--tcp", TOKEN, "ping", "--json"]));
    assert_eq!(misplaced.json_error(2)["kind"], "usage");
    let help = clean(sandbox.run_env(&env, &["--help"])).ok();
    assert!(help.stdout.contains("--token"), "{}", help.stdout);

    // `--endpoint` wins over the TCP variable.
    let (_local, name, _) = serve(answer);
    let args = ["--endpoint", &name, "ping", "--json"];
    clean(sandbox.run_env(&[("SLKTR_IPC_TCP", &address)], &args)).json();
    // Without it the variable is used, and it wins over the endpoint variable.
    let both = [
        ("SLKTR_IPC_TCP", address.as_str()),
        ("SLKTR_IPC_TOKEN", TOKEN),
    ];
    clean(sandbox.run_env(&both, &["ping", "--json"])).json();
}

// ── Failures ──────────────────────────────────────────────────────────────────────────────

#[test]
fn exit_codes_error_shape_and_closed_pipes() {
    // Exit codes and error shape.
    {
        let sandbox = Sandbox::new();
        let absent = sandbox.run(&["ping", "--json"]).json_error(3);
        assert_eq!(absent["kind"], "not_running");
        assert!(absent.get("rpc_code").is_none());
        let human = sandbox.run(&["ping"]);
        assert_eq!((human.code, human.stdout.as_str()), (3, ""));
        assert_eq!(
            human.stderr.trim_end(),
            "error: SLKTR is not running (or is still starting)"
        );

        let (_server, name, _) = serve(|command| {
            Err(match command {
                AppCommand::DeckPlay(_) => RpcError::rejected("deck is live"),
                AppCommand::DeckPause(_) => RpcError::new(APP_TIMEOUT, "too slow"),
                _ => RpcError::new(INTERNAL_ERROR, "broke"),
            })
        });
        for (action, exit, kind, rpc_code) in [
            ("play", 4, "refused", REJECTED),
            ("pause", 4, "timeout", APP_TIMEOUT),
            ("cue", 1, "ipc", INTERNAL_ERROR),
        ] {
            let args = ["deck", action, "a", "--json"];
            let error = sandbox
                .run_env(&[("SLKTR_IPC_ENDPOINT", &name)], &args)
                .json_error(exit);
            assert_eq!(
                (&error["kind"], &error["rpc_code"]),
                (&json!(kind), &json!(rpc_code))
            );
        }

        for args in [&[][..], &["deck"], &["nonsense"], &["ping", "--nope"]] {
            let mut args = args.to_vec();
            let human = sandbox.run(&args);
            assert_eq!((human.code, human.stdout.as_str()), (2, ""), "{args:?}");
            assert!(!human.stderr.is_empty(), "{args:?}");
            args.push("--json");
            assert_eq!(sandbox.run(&args).json_error(2)["kind"], "usage");
        }
        for flag in ["--help", "--version"] {
            let run = sandbox.run(&[flag]).ok();
            assert!(run.stdout.contains("slktr-cli"), "{}", run.stdout);
            assert_eq!(run.stderr, "");
        }
    }
    // A closed stdout pipe is not an error.
    {
        let sandbox = Sandbox::new();
        let entries: Vec<CrateEntry> = (0..2000)
            .map(|i| {
                let name = format!("a rather long track name to fill the pipe {i:05}.wav");
                CrateEntry::from_path(sandbox.path(&name)).unwrap()
            })
            .collect();
        sandbox.db().import_tracks(&entries).unwrap();

        for args in [&["library", "search"][..], &["library", "search", "--json"]] {
            // Far more than a pipe buffers, so the child is still writing when the reader goes.
            let mut child = sandbox.command(args).spawn().unwrap();
            drop(child.stdout.take());
            let stderr = drain(child.stderr.take().unwrap());
            let status = wait(&mut child);
            let stderr = stderr.join().unwrap();
            assert_eq!((status.code(), stderr.as_str()), (Some(0), ""), "{args:?}");
        }
    }
}

// ── Equipment tests and MIDI monitor ──────────────────────────────────────────────────────

const NOT_OPEN: &str =
    "SLKTR is not open. Start SLKTR, wait until you see the decks, then run this again.";
const TOO_OLD: &str = "This test needs SLKTR 0.2.2 or newer. Update SLKTR, then run this again.";

fn old_app_status() -> AppStatusResult {
    serde_json::from_value(json!({
        "version": "0.2.1",
        "pid": 7,
        "mode": {"console": "dj", "layout": "dual_deck"},
        "audio_running": false,
        "master_deck": null,
        "crossfader": 0.0,
        "deck_a": serde_json::to_value(deck_status(DeckId::A)).unwrap(),
        "deck_b": serde_json::to_value(deck_status(DeckId::B)).unwrap()
    }))
    .unwrap()
}

#[test]
fn guided_test_refuses_what_it_cannot_run() {
    // Piped guided test with slktr closed prints friendly message and exits 3.
    {
        let sandbox = Sandbox::new();
        let run = sandbox.run_stdin(&["test"], "y\nq\n");
        assert_eq!(run.code, 3, "{run:?}");
        assert_eq!(run.stderr, "", "{run:?}");
        assert_eq!(run.stdout, format!("{NOT_OPEN}\n"), "{run:?}");
    }
    // Guided test refuses json and names test start.
    {
        let sandbox = Sandbox::new();
        let error = sandbox.run(&["test", "--json"]).json_error(2);
        assert_eq!(error["kind"], "usage", "{error}");
        assert!(
            error["message"].as_str().unwrap().contains("test start"),
            "{error}"
        );
        let error = sandbox.run(&["test", "run", "all", "--json"]).json_error(2);
        assert!(
            error["message"].as_str().unwrap().contains("test start"),
            "{error}"
        );
        // The scripted start command does support --json.
        let closed = sandbox
            .run(&["test", "start", "all", "--json"])
            .json_error(3);
        assert_eq!(closed["kind"], "not_running", "{closed}");
    }
    // Guided test with older slktr says it needs 0 2 2.
    {
        let sandbox = Sandbox::new();
        let (_server, name, _) = serve(|command| match command {
            AppCommand::AppStatus(_) => Ok(Reply::AppStatus(Box::new(old_app_status()))),
            other => answer(other),
        });
        let run = sandbox.run_env(&[("SLKTR_IPC_ENDPOINT", &name)], &["test"]);
        assert_eq!(run.code, 1, "{run:?}");
        assert_eq!(run.stderr, "", "{run:?}");
        assert_eq!(run.stdout, format!("{TOO_OLD}\n"), "{run:?}");
    }
}

#[test]
fn json_view_and_answer_move_one_scripted_step() {
    let sandbox = Sandbox::new();
    let (_server, name, seen) = serve(answer);
    let run = |args: &[&str]| sandbox.run_env(&[("SLKTR_IPC_ENDPOINT", &name)], args);

    let started = run(&["test", "start", "m5", "--json"]).json();
    assert_eq!(started["test_id"], "M5", "{started}");
    assert_eq!(started["phase"], "do", "{started}");
    assert_eq!(started["step"], 1, "{started}");
    assert!(started["choices"].is_array(), "{started}");
    take(&seen);

    let viewed = run(&["test", "view", "--json"]).json();
    assert_eq!(viewed, started, "view returns the same document");

    let answered = run(&["test", "answer", "next", "--json", "--from", "assistant"]).json();
    assert_eq!(answered["test_id"], "M5", "{answered}");
    assert_eq!(answered["phase"], "do", "{answered}");
    assert_eq!(answered["step"], 2, "{answered}");
    assert_ne!(answered["text"], started["text"]);

    // A missing session is an error, not an empty document.
    let empty_dir = Sandbox::new();
    let error = empty_dir
        .run_env(
            &[("SLKTR_IPC_ENDPOINT", &name)],
            &["test", "view", "--json"],
        )
        .json_error(1);
    assert_eq!(error["kind"], "failed", "{error}");
}

#[test]
fn import_restore_and_export_change_nothing_without_the_matching_confirmation() {
    let sandbox = Sandbox::new();
    drop(sandbox.db());
    let names = ["a.wav", "b.wav", "c.wav"];
    for name in names {
        sandbox.file(&format!("dj/{name}"), name.as_bytes());
    }
    let list = |names: &[&str]| sandbox.file("dj/Set.m3u8", names.join("\n").as_bytes());
    let tracks = || sandbox.load().library.entries.len();
    let run = |args: &[&str]| sandbox.run(&[args, &["--json"]].concat());

    // Merge: a dry run, then the import with its backup.
    list(&names);
    let import = ["library", "import", "dj/Set.m3u8"];
    let dry = run(&[&import[..], &["--dry-run"]].concat()).json();
    assert_eq!(
        (&dry["applied"], &dry["added"], &dry["removals"]),
        (&json!(false), &json!(3), &json!(0))
    );
    assert_eq!(tracks(), 0);
    let done = run(&import).json();
    assert_eq!((&done["applied"], tracks()), (&json!(true), 3));
    let before = done["backup"].as_str().unwrap().to_owned();
    assert!(Path::new(&before).is_dir());

    // Mirror: only with the number that the dry run gave, and only with SLKTR closed.
    list(&names[..1]);
    let mirror = [&import[..], &["--mirror"]].concat();
    let dry = run(&[&mirror[..], &["--dry-run"]].concat()).json();
    assert_eq!(dry["removed_tracks"], 2);
    assert_eq!(dry["removes"].as_array().unwrap().len(), 2);
    let number = dry["removals"].to_string();
    let refused = |args: &[&str], part: &str| {
        let error = run(args).json_error(1);
        assert!(error["message"].as_str().unwrap().contains(part), "{error}");
        assert_eq!(tracks(), 3, "{part}");
    };
    refused(&mirror, "removes 2 tracks");
    refused(
        &[&mirror[..], &["--accept-removals", "1"]].concat(),
        "removes 2 tracks",
    );
    let agreed = [&mirror[..], &["--accept-removals", &number]].concat();
    {
        // An app that does not answer still has the library open.
        let _app = sandbox.db();
        refused(&agreed, "close SLKTR first");
    }
    let (_server, name, _) = serve(answer);
    let open = [&agreed[..], &["--json"]].concat();
    let error = sandbox
        .run_env(&[("SLKTR_IPC_ENDPOINT", &name)], &open)
        .json_error(1);
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("close SLKTR first")
    );
    assert_eq!(tracks(), 3);
    assert_eq!(run(&agreed).json()["removed_tracks"], 2);
    assert_eq!(tracks(), 1);

    // Restore.
    let mirrored = &run(&["library", "backups"]).json()["backups"][0]["path"];
    let mirrored = mirrored.as_str().unwrap().to_owned();
    let restore = ["library", "restore", &mirrored];
    let dry = run(&[&restore[..], &["--dry-run"]].concat()).json();
    assert_eq!(
        (&dry["applied"], &dry["tracks"], &dry["replaces_tracks"]),
        (&json!(false), &json!(3), &json!(1))
    );
    run(&restore).json_error(1);
    assert_eq!(tracks(), 1);
    let done = run(&[&restore[..], &["--replace-library"]].concat()).json();
    assert!(Path::new(done["backup"].as_str().unwrap()).is_dir());
    assert_eq!(tracks(), 3);

    // Export: an existing crate is only replaced when asked, after a copy.
    let export = ["library", "export", "serato", "_Serato_"];
    let song = sandbox.load().library.entries[0].path.clone();
    sandbox
        .db()
        .set_track_tags(&song, None, Some("Stalag"), &["heavy".to_owned()])
        .unwrap();
    let dry = run(&[&export[..], &["--dry-run"]].concat()).json();
    let left_out = dry["left_out"].to_string();
    assert!(left_out.contains("tags, riddim"), "{left_out}");
    assert_eq!((&dry["tracks"], &dry["replaces"]), (&json!(3), &json!([])));
    assert!(!sandbox.path("_Serato_").exists());
    run(&export).json();
    let crates = sandbox.path("_Serato_/Subcrates");
    let file = std::fs::read_dir(&crates)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.metadata().unwrap().len() > 100)
        .unwrap();
    std::fs::write(&file, b"mine").unwrap();
    let error = run(&export).json_error(1);
    assert!(error["message"].as_str().unwrap().contains("exist already"));
    assert_eq!(std::fs::read(&file).unwrap(), b"mine");
    let done = run(&[&export[..], &["--replace"]].concat()).json();
    let copies = Path::new(done["copies"].as_str().unwrap());
    assert!(copies.starts_with(sandbox.path("backups")));
    let copy = copies.join(file.file_name().unwrap());
    assert_eq!(std::fs::read(copy).unwrap(), b"mine");
    assert_ne!(std::fs::read(&file).unwrap(), b"mine");

    let health = run(&["library", "health"]).json();
    assert_eq!(health["tracks_checked"], 3);
    let saved = run(&["library", "backup", "mine", "--zip"]).json();
    assert!(Path::new(saved["path"].as_str().unwrap()).is_file());
    // The text for a terminal.
    for args in [
        &["library", "health"][..],
        &["library", "backups", "mine"],
        &["library", "import", "dj/Set.m3u8", "--dry-run"],
        &["library", "export", "m3u8", "lists", "--relative"],
    ] {
        assert!(!sandbox.run(args).ok().stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn usb_export_needs_a_drive_and_writes_nothing_without_apply() {
    let sandbox = Sandbox::new();
    // Without a drive it is a usage error, and --list-drives is the way to look.
    let error = sandbox.run(&["usb", "export", "--json"]).json_error(2);
    assert!(
        error["message"].as_str().unwrap().contains("DRIVE"),
        "{error}"
    );
    // There is no --dry-run: nothing is written unless --apply is given.
    let error = sandbox
        .run(&["usb", "export", "E:\\", "--dry-run", "--json"])
        .json_error(2);
    assert!(
        error["message"].as_str().unwrap().contains("--dry-run"),
        "{error}"
    );
    let help = sandbox.run(&["usb", "export", "--help"]).ok();
    for part in [
        "Only reads the library",
        "SLKTR deletes nothing on the drive",
        "saved on the computer",
        "Engine DJ is untested by a real player",
        "--apply",
        "--replace-lists",
        "--replace-tracks",
        "--rekordbox",
        "--serato",
        "--engine-dj",
        "--list-drives",
    ] {
        assert!(
            help.stdout.contains(part),
            "missing {part:?}: {}",
            help.stdout
        );
    }
}
