//! App-level IPC and live reload tests: a real `State` on this thread, clients on others.

use super::*;
use crate::db::{LibraryDb, LibrarySnapshot};
use crate::smart_crate::{MatchMode, SmartCrate, SmartCrateRule, TextMatchOp};
use slktr_ipc::protocol::{
    APP_CLOSING, AppStatus, AudioSet, AudioSetParams, BeatJumpParams, DeckBeatJump, DeckCue,
    DeckId, DeckInstantDouble, DeckLoad, DeckLoadParams, DeckParams, DeckPause, DeckPlay,
    DeckSource, DeckStatus, DeckStatusResult, DeckTogglePlay, EchoDivision, FxSet, FxSetParams,
    FxStatus, INVALID_PARAMS, InstantDoubleParams, LibraryReload, MicCaptureKind, MicSet,
    MicSetParams, MicStatus, NoParams, PingResult, REJECTED, ReverbKind, UNAUTHORIZED,
};
use slktr_ipc::{Endpoint, IpcClient, IpcError, TcpConfig};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, ScopedJoinHandle};

const DEADLINE: Duration = Duration::from_secs(10);
const A: DeckParams = DeckParams { deck: DeckId::A };
const B: DeckParams = DeckParams { deck: DeckId::B };

fn unique() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("slktr-app-{}-{n}", std::process::id())
}

/// Declare before the `State` that uses it so it is removed afterwards.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(unique());
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn serve(database: Option<PathBuf>) -> (State, IpcClient, Endpoint) {
    let mut state = State::with_library(database);
    // Fields rather than `set_layout`, which writes the settings file.
    state.settings.layout = LayoutMode::DualDeck;
    state.params.set_bool(ParamId::SINGLE_DECK_MODE, false);
    let endpoint = Endpoint::new(&unique()).unwrap();
    state.start_ipc(endpoint.clone()).unwrap();
    let client = IpcClient::connect(&endpoint).unwrap();
    (state, client, endpoint)
}

/// What the UI thread does until `handle` finishes.
fn finish<T>(state: &mut State, handle: ScopedJoinHandle<'_, T>, poll: bool) -> T {
    static CLOCK: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let clock = CLOCK.get_or_init(Instant::now);
    let started = Instant::now();
    while !handle.is_finished() {
        state.pump_ipc();
        if poll {
            state.poll(clock.elapsed().as_secs_f64(), &mut Tx::default());
        }
        assert!(started.elapsed() < DEADLINE, "client never finished");
        thread::sleep(Duration::from_millis(1));
    }
    handle
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn drive<T: Send>(state: &mut State, client: impl FnOnce() -> T + Send) -> T {
    thread::scope(|scope| {
        let handle = scope.spawn(client);
        finish(state, handle, true)
    })
}

/// Runs one command with the IPC pump alone, so no `poll` refreshes the deck state it set from
/// a transport the audio thread has not updated yet.
fn press<T: Send>(state: &mut State, client: impl FnOnce() -> T + Send) -> T {
    thread::scope(|scope| {
        let handle = scope.spawn(client);
        finish(state, handle, false)
    })
}

fn rejected<T: std::fmt::Debug>(result: Result<T, IpcError>) -> String {
    match result {
        Err(IpcError::Rpc(error)) if error.code == REJECTED => error.message,
        other => panic!("expected a rejection, got {other:?}"),
    }
}

fn wait_status(
    state: &mut State,
    client: &mut IpcClient,
    deck: DeckParams,
    done: impl Fn(&DeckStatusResult) -> bool + Send + Sync,
) -> DeckStatusResult {
    drive(state, || {
        let started = Instant::now();
        loop {
            let status = client.call::<DeckStatus>(&deck).unwrap();
            if done(&status) {
                return status;
            }
            assert!(started.elapsed() < Duration::from_secs(8), "{status:?}");
            thread::sleep(Duration::from_millis(5));
        }
    })
}

/// Silent: the tests open the real output device when there is one.
fn silent_wav(dir: &Path, seconds: u32) -> PathBuf {
    let path = dir.join("tone.wav");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 44_100,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&path, spec).unwrap();
    for _ in 0..44_100 * seconds {
        writer.write_sample(0_i16).unwrap();
    }
    writer.finalize().unwrap();
    path
}

fn load(deck: DeckId, file: &Path) -> DeckLoadParams {
    DeckLoadParams {
        deck,
        path_key_or_path: file.to_str().unwrap().to_owned(),
    }
}

/// Without an output device nothing renders, so the published transport never moves.
fn audio_renders(state: &State) -> bool {
    let started = Instant::now();
    while state.engine.rendered_seconds() == 0.0 && started.elapsed() < Duration::from_secs(1) {
        thread::sleep(Duration::from_millis(10));
    }
    let renders = state.engine.rendered_seconds() > 0.0;
    if !renders {
        eprintln!("no audio is rendering: playhead and published transport are not checked");
    }
    renders
}

/// Loads `path` onto Deck A and lets the background analysis of the silent file finish.
fn load_tone(state: &mut State, client: &mut IpcClient, path: &Path) -> DeckStatusResult {
    drive(state, || client.call::<DeckLoad>(&load(DeckId::A, path))).unwrap();
    let loaded = wait_status(state, client, A, |status| {
        !status.loading && status.title.as_deref() == Some("tone")
    });
    let started = Instant::now();
    while state.deck_loading(0)
        || state.persistence.save.is_unsaved()
        || !state.analysis_seen.is_empty()
    {
        drive(state, || thread::sleep(Duration::from_millis(40)));
        assert!(started.elapsed() < DEADLINE, "analysis never settled");
    }
    loaded
}

fn set_bpm_120(state: &mut State, path: &Path) {
    state.analysis_cache.insert(
        path.to_path_buf(),
        FileFingerprint::from_path(path).unwrap(),
        TrackAnalysis {
            bpm: Some(120.0),
            ..Default::default()
        },
    );
    state.publish_deck_analysis(0, path);
}

fn track(dir: &Path, name: &str) -> CrateEntry {
    CrateEntry::from_path(dir.join(format!("{name}.wav"))).unwrap()
}

fn riddim_crate() -> SmartCrate {
    SmartCrate {
        id: "sleng".into(),
        name: "Sleng Teng".into(),
        match_mode: MatchMode::All,
        rules: vec![SmartCrateRule::RiddimTag {
            op: TextMatchOp::Equals,
            value: "Sleng Teng".into(),
        }],
    }
}

fn titles(snapshot: &LibrarySnapshot) -> Vec<&str> {
    let mut titles: Vec<_> = snapshot
        .library
        .entries
        .iter()
        .map(|entry| entry.title.as_str())
        .collect();
    titles.sort_unstable();
    titles
}

fn crate_names(snapshot: &LibrarySnapshot) -> Vec<&str> {
    let mut names: Vec<_> = snapshot
        .library
        .custom_crates
        .iter()
        .map(|custom| custom.name.as_str())
        .collect();
    names.sort_unstable();
    names
}

fn riddim(snapshot: &LibrarySnapshot, path: &Path) -> Option<String> {
    snapshot.analysis.get(path)?.riddim.clone()
}

#[test]
fn library_edits_survive_reload_and_restart() {
    // A loaded library track keeps its length across restarts.
    {
        let dir = TempDir::new();
        let database = dir.0.join("library.db");
        let path = silent_wav(&dir.0, 10);
        let mut entry = track(&dir.0, "tone");
        entry.duration = None;
        LibraryDb::open(&database)
            .unwrap()
            .upsert_track(&entry)
            .unwrap();

        let (mut state, mut client, _) = serve(Some(database.clone()));
        load_tone(&mut state, &mut client, &path);
        assert_eq!(state.library.entries[0].duration, Some(10.0));
        drop(state);

        let reopened = LibraryDb::open(&database).unwrap().load().unwrap();
        assert_eq!(reopened.library.entries[0].duration, Some(10.0));
    }

    // Reload keeps external writes and local edits through later saves.
    {
        let dir = TempDir::new();
        let db = dir.0.join("library.db");
        let [one, two, gone, new, newer] =
            ["one", "two", "gone", "new", "newer"].map(|name| track(&dir.0, name));
        LibraryDb::open(&db)
            .unwrap()
            .import_tracks(&[one.clone(), two.clone(), gone.clone()])
            .unwrap();
        let (mut state, mut client, _) = serve(Some(db.clone()));
        assert_eq!(state.library.total_track_count(), 3);

        let mut external = LibraryDb::open(&db).unwrap();
        external
            .import_tracks(&[new.clone(), newer.clone()])
            .unwrap();
        external.remove_track(&gone.path).unwrap();
        external
            .set_track_tags(&one.path, None, Some("Sleng Teng"), &["dubplate".into()])
            .unwrap();
        external.upsert_smart_crate(&riddim_crate()).unwrap();
        external
            .set_crate_tracks("Remote", std::slice::from_ref(&two.path))
            .unwrap();
        drop(external);
        state.library_action(LibraryAction::CreateCrate("Local".into()));
        assert!(state.persistence.save.is_unsaved(), "edit already saved");

        let counts = drive(&mut state, || client.call::<LibraryReload>(&NoParams {})).unwrap();
        assert_eq!(
            (counts.tracks, counts.crates, counts.smart_crates),
            (4, 2, 1)
        );
        let shown = LibrarySnapshot {
            library: state.library.clone(),
            analysis: state.analysis_cache.clone(),
            ..Default::default()
        };
        assert_eq!(titles(&shown), ["new", "newer", "one", "two"]);
        assert_eq!(crate_names(&shown), ["Local", "Remote"]);
        assert_eq!(riddim(&shown, &one.path).as_deref(), Some("Sleng Teng"));
        assert_eq!(state.smart_crate_count("sleng"), 1);

        // A save after the reload must diff against what was reloaded, not the stale baseline.
        state.library_action(LibraryAction::CreateCrate("Later".into()));
        drop(state);
        let saved = LibraryDb::open(&db).unwrap().load().unwrap();
        assert_eq!(titles(&saved), ["new", "newer", "one", "two"]);
        assert_eq!(crate_names(&saved), ["Later", "Local", "Remote"]);
        assert_eq!(riddim(&saved, &one.path).as_deref(), Some("Sleng Teng"));
        assert_eq!(saved.analysis.get(&one.path).unwrap().tags, ["dubplate"]);
        assert_eq!(saved.library.smart_crates, [riddim_crate()]);
    }

    // An edit made while reload is in flight is not lost.
    {
        let dir = TempDir::new();
        let db = dir.0.join("library.db");
        let (mut state, mut client, _) = serve(Some(db.clone()));
        LibraryDb::open(&db)
            .unwrap()
            .import_tracks(&[track(&dir.0, "external")])
            .unwrap();

        let counts = thread::scope(|scope| {
            let handle = scope.spawn(|| client.call::<LibraryReload>(&NoParams {}));
            // `drain_ipc` dispatches without consuming worker results, so the edit below is
            // guaranteed to happen before the loaded state could be applied.
            let started = Instant::now();
            while !state.ipc_reload_in_flight() {
                state.drain_ipc();
                assert!(started.elapsed() < DEADLINE, "reload never dispatched");
                thread::sleep(Duration::from_millis(1));
            }
            state.library_action(LibraryAction::CreateCrate("During".into()));
            finish(&mut state, handle, false)
        })
        .unwrap();
        assert_eq!((counts.tracks, counts.crates), (1, 1));
        assert_eq!(state.library.total_track_count(), 1);
        assert_eq!(state.library.custom_crates[0].name, "During");

        drop(state);
        let saved = LibraryDb::open(&db).unwrap().load().unwrap();
        assert_eq!(titles(&saved), ["external"]);
        assert_eq!(crate_names(&saved), ["During"]);
    }
}

#[test]
fn deck_commands_drive_guard_and_report_failures() {
    // Deck commands drive the real deck.
    {
        let dir = TempDir::new();
        let path = silent_wav(&dir.0, 10);

        let (mut state, mut client, _) = serve(None);
        let renders = audio_renders(&state);
        // The screen speaks Spanish. Remote control and its errors stay in English.
        state.settings.locale = slktr_core::tooltips::Locale::Es;

        let missing = dir.0.join("missing.wav");
        let message = drive(&mut state, || {
            rejected(client.call::<DeckLoad>(&load(DeckId::A, &missing)))
        });
        assert!(message.contains("File not found"), "{message}");

        let loaded = load_tone(&mut state, &mut client, &path);
        assert_eq!(loaded.source, DeckSource::File);
        assert_eq!(loaded.path_key, Some(track_meta::path_cache_key(&path)));
        assert!((loaded.duration_seconds - 10.0).abs() < 0.01, "{loaded:?}");
        assert_eq!(loaded.sample_rate, 48_000);
        assert_eq!((loaded.is_playing, loaded.playhead_samples), (false, 0));
        assert!(!state.engine.is_playing_deck(0));

        let message = drive(&mut state, || {
            rejected(client.call::<DeckBeatJump>(&BeatJumpParams {
                deck: DeckId::A,
                beats: 4,
            }))
        });
        assert!(message.contains("BPM"), "{message}");

        drive(&mut state, || client.call::<DeckPlay>(&A)).unwrap();
        assert!(state.engine.is_playing_deck(0));
        if renders {
            wait_status(&mut state, &mut client, A, |status| status.is_playing);
        }
        let message = drive(&mut state, || {
            rejected(client.call::<DeckLoad>(&load(DeckId::A, &path)))
        });
        assert!(message.contains("playing"), "{message}");
        assert!(state.confirmation().is_none() && state.engine.is_playing_deck(0));
        for _ in 0..2 {
            drive(&mut state, || client.call::<DeckPause>(&A)).unwrap();
            assert!(!state.engine.is_playing_deck(0));
        }
        for playing in [true, false] {
            drive(&mut state, || client.call::<DeckTogglePlay>(&A)).unwrap();
            assert_eq!(state.engine.is_playing_deck(0), playing);
        }

        state.params.set(ParamId::DECK_CUE_POINTS[0], 2.0);
        press(&mut state, || client.call::<DeckCue>(&A)).unwrap();
        assert_eq!(state.deck_positions[0], 2.0);
        let at = |seconds: f64| {
            move |status: &DeckStatusResult| (status.playhead_seconds - seconds).abs() < 0.01
        };
        if renders {
            wait_status(&mut state, &mut client, A, at(2.0));
        }
        set_bpm_120(&mut state, &path);
        drive(&mut state, || {
            client.call::<DeckBeatJump>(&BeatJumpParams {
                deck: DeckId::A,
                beats: 4,
            })
        })
        .unwrap();
        if renders {
            wait_status(&mut state, &mut client, A, at(4.0));
        }

        drive(&mut state, || {
            client.call::<DeckInstantDouble>(&InstantDoubleParams::onto(DeckId::B))
        })
        .unwrap();
        let doubled = wait_status(&mut state, &mut client, B, |status| !status.loading);
        assert_eq!(doubled.title, loaded.title);
        assert_eq!(doubled.path_key, loaded.path_key);
        assert_eq!(doubled.duration_seconds, loaded.duration_seconds);
        assert_eq!(doubled.bpm, Some(120.0));
    }

    // Unavailable decks and expired commands are never executed.
    {
        let (mut state, mut client, endpoint) = serve(None);
        state.params.set_bool(ParamId::DECK_SOURCES[1], true);
        // Without `poll`, which returns a LIVE deck to FILE on machines that have no audio input.
        let message = press(&mut state, || rejected(client.call::<DeckPlay>(&B)));
        assert!(message.contains("LIVE"), "{message}");
        state.params.set_bool(ParamId::DECK_SOURCES[1], false);
        state.settings.layout = LayoutMode::SingleDeck;
        state.visible_single_deck = 0;
        let message = drive(&mut state, || rejected(client.call::<DeckPlay>(&B)));
        assert!(message.contains("hidden"), "{message}");

        // Nothing pumps from here on. Ping still answers, and the queued cue expires.
        state.params.set(ParamId::DECK_CUE_POINTS[0], 1.0);
        let pid = thread::scope(|scope| {
            scope
                .spawn(|| {
                    let ping = client.call_raw("app.ping", serde_json::Value::Null, DEADLINE);
                    let ping: PingResult = serde_json::from_value(ping.unwrap()).unwrap();
                    let queued = client.call_raw(
                        "deck.cue",
                        serde_json::json!({"deck": "a"}),
                        Duration::from_millis(100),
                    );
                    assert!(matches!(queued, Err(IpcError::Timeout(_))), "{queued:?}");
                    ping.pid
                })
                .join()
                .unwrap()
        });
        assert_eq!(pid, std::process::id());
        // The app gives up after the command's own timeout, not the client's.
        thread::sleep(Duration::from_millis(3100));
        state.pump_ipc();
        assert_eq!(state.deck_positions[0], 0.0, "an expired command ran");

        let mut client = IpcClient::connect(&endpoint).unwrap();
        press(&mut state, || client.call::<DeckCue>(&A)).unwrap();
        assert_eq!(state.deck_positions[0], 1.0);
    }

    // Chained seeks over ipc build on each other.
    {
        let dir = TempDir::new();
        // Long enough that the playing deck cannot reach the end on a slow machine.
        let path = silent_wav(&dir.0, 30);
        let (mut state, mut client, endpoint) = serve(None);
        let renders = audio_renders(&state);
        load_tone(&mut state, &mut client, &path);
        set_bpm_120(&mut state, &path);
        let mut clients: Vec<_> = (0..3)
            .map(|_| IpcClient::connect(&endpoint).unwrap())
            .collect();

        let cue = ("deck.cue", serde_json::json!({"deck": "a"}));
        let jump = |beats: i32| {
            let params = serde_json::json!({"deck": "a", "beats": beats});
            ("deck.beat_jump", params)
        };
        // At 120 BPM a beat is half a second. `None` means relative to where the chain began.
        let chains: [(Vec<Call>, Option<f64>, f64); 3] = [
            (vec![cue.clone(), jump(4)], Some(1.0), 2.0),
            (vec![jump(2), jump(4), jump(2)], None, 4.0),
            (vec![jump(4), cue.clone()], Some(1.0), 0.0),
        ];
        state.params.set(ParamId::DECK_CUE_POINTS[0], 1.0);

        for playing in [false, true] {
            if playing {
                drive(&mut state, || client.call::<DeckPlay>(&A)).unwrap();
                if renders {
                    wait_status(&mut state, &mut client, A, |status| status.is_playing);
                }
            }
            for (requests, from, offset) in &chains {
                let (before, started) = burst(&mut state, &mut clients, requests);
                let target = from.unwrap_or(before) + offset;
                let check = |seconds: f64| {
                    let slack = if playing {
                        started.elapsed().as_secs_f64() + 0.1
                    } else {
                        0.001
                    };
                    assert!(
                        (target - 0.001..=target + slack).contains(&seconds),
                        "{requests:?} playing={playing}: {seconds} != {target}"
                    );
                };
                check(state.engine.position_deck_seconds(0));
                if renders {
                    // Let the audio thread land the jump, then read what it published.
                    drive(&mut state, || thread::sleep(Duration::from_millis(100)));
                    let status = drive(&mut state, || client.call::<DeckStatus>(&A)).unwrap();
                    check(status.playhead_seconds);
                    check(state.engine.position_deck_seconds(0));
                }
            }
        }

        // CUE then PLAY on a deck that sits at its end resumes at the cue, not at 0.
        drive(&mut state, || client.call::<DeckPause>(&A)).unwrap();
        state.engine.seek_deck_seconds(0, 30.0);
        if renders {
            wait_status(&mut state, &mut client, A, |status| {
                !status.is_playing && status.playhead_seconds > 29.99
            });
        }
        let play = ("deck.play", serde_json::json!({"deck": "a"}));
        let (_, started) = burst(&mut state, &mut clients, &[cue, play]);
        assert!(state.engine.is_playing_deck(0));
        let position = state.engine.position_deck_seconds(0);
        let latest = 1.0 + started.elapsed().as_secs_f64() + 0.1;
        assert!((0.999..=latest).contains(&position), "{position}");
    }

    // Corrupt deck load surfaces decode failure and keeps previous track.
    {
        let dir = TempDir::new();
        let good = silent_wav(&dir.0, 5);
        let corrupt = dir.0.join("corrupt.wav");
        std::fs::write(&corrupt, b"not a valid wav file").unwrap();

        let (mut state, mut client, _) = serve(None);
        state.settings.locale = slktr_core::tooltips::Locale::Es;
        let loaded = load_tone(&mut state, &mut client, &good);
        assert_eq!(loaded.title.as_deref(), Some("tone"));
        assert_eq!(loaded.load_error, None);

        let message = drive(&mut state, || {
            rejected(client.call::<DeckLoad>(&load(DeckId::A, &corrupt)))
        });
        assert!(
            message.contains("Could not load that file on Deck A"),
            "{message}"
        );

        let after = drive(&mut state, || client.call::<DeckStatus>(&A)).unwrap();
        assert!(!after.loading);
        assert_eq!(after.title.as_deref(), Some("tone"));
        assert!(after.load_error.is_some(), "{after:?}");

        // A later successful load clears the recorded error.
        let reloaded = load_tone(&mut state, &mut client, &good);
        assert_eq!(reloaded.load_error, None);
    }

    // `force` was accepted but ignored: any routing change cut a playing deck.
    {
        let (mut state, mut client, _endpoint) = serve(None);
        state.engine.load_demo_deck(1).unwrap();
        let buffer = |frames, force| AudioSetParams {
            buffer_frames: Some(frames),
            force,
            ..Default::default()
        };
        // Nothing plays, so there is nothing to protect.
        press(&mut state, || client.call::<AudioSet>(&buffer(512, None))).unwrap();
        assert_eq!(state.settings.audio_routing.buffer_frames, Some(512));

        state.engine.play_deck(1);
        for force in [None, Some(false)] {
            let refused = press(&mut state, || client.call::<AudioSet>(&buffer(256, force)));
            let message = rejected(refused);
            assert!(message.contains("Deck B") && message.contains("--force"));
            assert!(message.contains("force: true"), "{message}");
        }
        assert_eq!(state.settings.audio_routing.buffer_frames, Some(512));
        assert_eq!(state.engine.audio_wanted_routing().buffer_frames, Some(512));

        // The booth trim never touches a stream.
        let trim = AudioSetParams {
            booth_gain_db: Some(-6.0),
            ..Default::default()
        };
        press(&mut state, || client.call::<AudioSet>(&trim)).unwrap();
        assert_eq!(state.engine.audio_wanted_routing().booth_gain_db(), -6.0);

        let forced = buffer(256, Some(true));
        press(&mut state, || client.call::<AudioSet>(&forced)).unwrap();
        assert_eq!(state.engine.audio_wanted_routing().buffer_frames, Some(256));
        assert!(state.engine.is_playing_deck(1));
    }
}

/// A method and its params.
type Call = (&'static str, serde_json::Value);

/// Sends one request per client, each only after the previous one has arrived, then runs all of
/// them in that order in a single pump. Returns Deck A's playhead from just before, and when that was.
fn burst(state: &mut State, clients: &mut [IpcClient], requests: &[Call]) -> (f64, Instant) {
    assert!(requests.len() <= clients.len());
    thread::scope(|scope| {
        let (calls, held): (Vec<_>, Vec<_>) = clients
            .iter_mut()
            .zip(requests)
            .map(|(client, (method, params))| {
                let call = scope.spawn(move || client.call_raw(method, params.clone(), DEADLINE));
                (call, state.hold_ipc_request(DEADLINE))
            })
            .unzip();
        for request in held {
            state.requeue_ipc_request(request);
        }
        let before = (state.engine.position_deck_seconds(0), Instant::now());
        state.pump_ipc();
        // No further pumping: a request that was not queued in time fails here.
        for call in calls {
            call.join().unwrap().unwrap();
        }
        before
    })
}

#[test]
fn clients_share_one_app_and_are_released_on_drop() {
    // Tcp and local clients drive the same app.
    {
        const TOKEN: &str = "app-test-token";
        let loopback = || TcpConfig::new(([127, 0, 0, 1], 0).into(), Some(TOKEN));
        let dir = TempDir::new();
        let path = silent_wav(&dir.0, 10);
        let (mut state, mut local, _) = serve(None);
        let addr = state.start_ipc_tcp(loopback()).unwrap();
        assert!(matches!(
            state.start_ipc_tcp(loopback()),
            Err(IpcError::AddressInUse(_))
        ));

        // Refused by the connection thread: nothing pumps.
        let mut stranger = IpcClient::connect_tcp(addr, None).unwrap();
        let refused = stranger.call::<DeckPlay>(&A);
        assert!(
            matches!(&refused, Err(IpcError::Rpc(error)) if error.code == UNAUTHORIZED),
            "{refused:?}"
        );

        let mut remote = IpcClient::connect_tcp(addr, Some(TOKEN)).unwrap();
        drive(&mut state, || {
            remote.call::<DeckLoad>(&load(DeckId::A, &path))
        })
        .unwrap();
        wait_status(&mut state, &mut local, A, |status| {
            !status.loading && status.title.as_deref() == Some("tone")
        });
        drive(&mut state, || local.call::<DeckPlay>(&A)).unwrap();
        drive(&mut state, || remote.call::<DeckPause>(&A)).unwrap();
        assert!(!state.engine.is_playing_deck(0));

        let (done, result) = mpsc::channel();
        let waiting = thread::spawn(move || {
            done.send(remote.call::<DeckStatus>(&A).map(drop)).unwrap();
        });
        thread::sleep(Duration::from_millis(100));
        assert!(result.try_recv().is_err(), "the caller did not wait");
        drop(state);
        let released = result.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(released.is_err(), "answered by a closing app");
        waiting.join().unwrap();

        // TCP works on its own, without a local server.
        let mut state = State::with_library(None);
        let addr = state.start_ipc_tcp(loopback()).unwrap();
        let mut remote = IpcClient::connect_tcp(addr, Some(TOKEN)).unwrap();
        let status = drive(&mut state, || remote.call::<DeckStatus>(&A)).unwrap();
        assert_eq!(status.deck, DeckId::A);
    }

    // Dropping the app releases waiting clients.
    {
        let (mut state, mut reloading, endpoint) = serve(None);
        let mut asking = IpcClient::connect(&endpoint).unwrap();
        let (done, results) = mpsc::channel();
        let reload_done = done.clone();
        let reload = thread::spawn(move || {
            let result = reloading.call::<LibraryReload>(&NoParams {});
            reload_done.send(result.map(drop)).unwrap();
        });
        let started = Instant::now();
        while !state.ipc_reload_in_flight() {
            state.drain_ipc();
            assert!(started.elapsed() < DEADLINE, "reload never dispatched");
            thread::sleep(Duration::from_millis(1));
        }
        let status = thread::spawn(move || {
            done.send(asking.call::<DeckStatus>(&A).map(drop)).unwrap();
        });
        // Long enough for the status request to be queued; nothing pumps it.
        thread::sleep(Duration::from_millis(100));
        assert!(results.try_recv().is_err(), "a caller did not wait");

        let started = Instant::now();
        drop(state);
        for _ in 0..2 {
            let result = results.recv_timeout(Duration::from_secs(2)).unwrap();
            match result {
                Err(IpcError::Rpc(ref error)) if error.code == APP_CLOSING => {
                    assert_eq!(result.unwrap_err().kind(), "not_running");
                }
                Err(IpcError::Disconnected) => {}
                other => panic!("expected APP_CLOSING or Disconnected on shutdown, got {other:?}"),
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        reload.join().unwrap();
        status.join().unwrap();
    }
}

#[test]
fn mixer_mic_fx_and_status_over_ipc() {
    // Isolator mode over ipc limits bands and keeps their stored values.
    {
        use slktr_ipc::protocol::{AppSet, AppSetParams, AppSettings, IsolatorMode};
        let (mut state, mut client, _) = serve(None);
        let band = ParamId::BAND_GAINS[0][1];
        state.params.set(band, 10.0);
        for (mode, plays) in [
            (IsolatorMode::Club, 6.0),
            (IsolatorMode::Standard, 6.0),
            (IsolatorMode::SoundSystem, 10.0),
        ] {
            let params = AppSetParams {
                isolator_mode: Some(mode),
                ..Default::default()
            };
            let set = drive(&mut state, || client.call::<AppSet>(&params)).unwrap();
            assert_eq!(set.isolator_mode, mode);
            let read = drive(&mut state, || client.call::<AppSettings>(&NoParams {})).unwrap();
            assert_eq!(read, set);
            assert_eq!(state.params.effective_band_db(0, 1), plays, "{mode:?}");
            assert_eq!(state.params.get(band), 10.0, "{mode:?}");
        }
    }

    // Mic and fx ipc commands drive real state and status.
    {
        let (mut state, mut client, _) = serve(None);

        let initial_status = drive(&mut state, || client.call::<AppStatus>(&NoParams {})).unwrap();
        let mic_summary = initial_status.mic.expect("AppStatus includes mic summary");
        let fx_summary = initial_status.fx.expect("AppStatus includes fx summary");
        assert!(!mic_summary.enabled);
        assert_eq!(mic_summary.capture_state, MicCaptureKind::Off);
        assert!(!fx_summary.return_kill);

        // Reject empty and out-of-range Mic updates without mutating state.
        for bad in [
            MicSetParams::default(),
            MicSetParams {
                gain_db: Some(24.0),
                ..Default::default()
            },
            MicSetParams {
                hpf_hz: Some(10.0),
                ..Default::default()
            },
        ] {
            let err = drive(&mut state, || client.call::<MicSet>(&bad)).unwrap_err();
            assert!(
                matches!(err, IpcError::Rpc(ref rpc) if rpc.code == INVALID_PARAMS),
                "{err:?}"
            );
        }

        let updated_mic = drive(&mut state, || {
            client.call::<MicSet>(&MicSetParams {
                enabled: Some(true),
                device: Some("Test Input".into()),
                gain_db: Some(-4.5),
                hpf_hz: Some(110.0),
                eq_low_db: Some(2.0),
                eq_high_db: Some(-1.5),
                mute: Some(true),
                talkover_enabled: Some(true),
                talkover_depth_db: Some(-15.0),
                talkover_threshold_db: Some(-30.0),
                echo_send: Some(0.35),
                reverb_send: Some(0.25),
                pitch_st: Some(-3.0),
                voice_filter: Some(0.6),
            })
        })
        .unwrap();
        assert!(updated_mic.enabled);
        assert_eq!(updated_mic.device.as_deref(), Some("Test Input"));
        assert_eq!(updated_mic.capture_state, MicCaptureKind::Open);
        assert!((updated_mic.gain_db - (-4.5)).abs() < 1e-4);
        assert!((updated_mic.hpf_hz - 110.0).abs() < 1e-4);
        assert!((updated_mic.eq_low_db - 2.0).abs() < 1e-4);
        assert!((updated_mic.eq_high_db - (-1.5)).abs() < 1e-4);
        assert!(updated_mic.mute);
        assert!(updated_mic.talkover_enabled);
        assert!((updated_mic.talkover_depth_db - (-15.0)).abs() < 1e-4);
        assert!((updated_mic.talkover_threshold_db - (-30.0)).abs() < 1e-4);
        assert!((updated_mic.echo_send - 0.35).abs() < 1e-4);
        assert!((updated_mic.reverb_send - 0.25).abs() < 1e-4);
        assert!((updated_mic.pitch_st - (-3.0)).abs() < 1e-4);
        assert!((updated_mic.voice_filter - 0.6).abs() < 1e-4);
        assert_eq!(
            drive(&mut state, || client.call::<MicStatus>(&NoParams {})).unwrap(),
            updated_mic
        );

        // Clearing device with "default" restores system default.
        let reset_dev = drive(&mut state, || {
            client.call::<MicSet>(&MicSetParams {
                device: Some("default".into()),
                hpf_hz: Some(0.0),
                ..Default::default()
            })
        })
        .unwrap();
        assert_eq!(reset_dev.device, None);
        assert_eq!(reset_dev.hpf_hz, 0.0);

        // Reject empty and out-of-range FX updates atomically (no partial writes).
        let before_fx = drive(&mut state, || client.call::<FxStatus>(&NoParams {})).unwrap();
        for bad in [
            FxSetParams::default(),
            FxSetParams {
                echo_ping_pong: Some(true),
                return_hpf_hz: Some(999.0),
                ..Default::default()
            },
        ] {
            let err = drive(&mut state, || client.call::<FxSet>(&bad)).unwrap_err();
            assert!(
                matches!(err, IpcError::Rpc(ref rpc) if rpc.code == INVALID_PARAMS),
                "{err:?}"
            );
        }
        assert_eq!(
            drive(&mut state, || client.call::<FxStatus>(&NoParams {})).unwrap(),
            before_fx
        );

        let updated_fx = drive(&mut state, || {
            client.call::<FxSet>(&FxSetParams {
                echo_enabled: Some(true),
                echo_time_ms: Some(420.0),
                echo_time_mode: Some(slktr_ipc::protocol::EchoTimeMode::Clean),
                echo_sync: Some(true),
                echo_division: Some(EchoDivision::Eighth),
                echo_feedback: Some(0.7),
                echo_tone: Some(0.45),
                echo_filter_hz: Some(3_200.0),
                echo_saturation: Some(0.5),
                echo_ping_pong: Some(true),
                echo_to_reverb_send: Some(0.4),
                echo_return_level: Some(0.85),
                reverb_enabled: Some(true),
                reverb_kind: Some(ReverbKind::Room),
                reverb_decay: Some(0.75),
                reverb_damping: Some(0.35),
                reverb_tone: Some(0.6),
                reverb_pre_delay_ms: Some(30.0),
                reverb_return_level: Some(0.65),
                return_level: Some(0.9),
                return_hpf_hz: Some(120.0),
                return_kill: Some(true),
                deck_a_echo_send: Some(0.5),
                deck_a_reverb_send: Some(0.2),
                deck_b_echo_send: Some(0.15),
                deck_b_reverb_send: Some(0.45),
                mic_echo_send: Some(0.4),
                mic_reverb_send: Some(0.3),
                siren_echo_send: Some(0.8),
                siren_reverb_send: Some(0.6),
            })
        })
        .unwrap();
        assert!((updated_fx.echo.time_ms - 420.0).abs() < 1e-4);
        assert!(updated_fx.echo.sync);
        assert_eq!(updated_fx.echo.division, EchoDivision::Eighth);
        assert!(updated_fx.echo.ping_pong);
        assert!((updated_fx.echo.saturation - 0.5).abs() < 1e-4);
        assert!((updated_fx.echo.to_reverb_send - 0.4).abs() < 1e-4);
        assert_eq!(updated_fx.reverb.kind, ReverbKind::Room);
        assert!((updated_fx.reverb.pre_delay_ms - 30.0).abs() < 1e-4);
        assert!((updated_fx.master_return.level - 0.9).abs() < 1e-4);
        assert!((updated_fx.master_return.hpf_hz - 120.0).abs() < 1e-4);
        assert!(updated_fx.master_return.kill);
        assert!((updated_fx.sends.deck_a.echo - 0.5).abs() < 1e-4);
        assert!((updated_fx.sends.deck_b.reverb - 0.45).abs() < 1e-4);
        assert!((updated_fx.sends.mic.echo - 0.4).abs() < 1e-4);
        assert!((updated_fx.sends.siren.reverb - 0.6).abs() < 1e-4);

        let after_status = drive(&mut state, || client.call::<AppStatus>(&NoParams {})).unwrap();
        let mic_after = after_status.mic.unwrap();
        let fx_after = after_status.fx.unwrap();
        assert!(mic_after.enabled && mic_after.mute && mic_after.talkover_enabled);
        assert!(fx_after.echo_sync && fx_after.echo_ping_pong && fx_after.return_kill);
        assert_eq!(fx_after.reverb_kind, ReverbKind::Room);
    }

    // Deck status reports mixer values in every isolator mode.
    {
        use slktr_ipc::protocol::{
            AppSet, AppSetParams, BandStatus, IsolatorMode, LiveInputStatus,
        };

        fn check_bands(bands: &[BandStatus], expected: &[(&str, f32, f32, bool)]) {
            assert_eq!(bands.len(), expected.len());
            for (band, &(name, stored, playing, killed)) in bands.iter().zip(expected) {
                assert_eq!(band.name, name);
                assert_eq!(band.stored_db, stored, "{name}");
                assert_eq!(band.playing_db, playing, "{name}");
                assert_eq!(band.killed, killed, "{name}");
                assert!(band.stored_db.is_finite() && band.playing_db.is_finite());
            }
        }

        let (mut state, mut client, _) = serve(None);
        state.params.set(ParamId::DECK_GAINS[0], 3.5);
        state.params.set(ParamId::DECK_FADERS[0], -8.0);
        state.params.set_bool(ParamId::DECK_MONITOR_CUES[0], true);
        state.params.set(ParamId::BAND_GAINS[0][0], 10.0);
        state.params.set(ParamId::BAND_GAINS[0][1], 8.0);
        state.params.set(ParamId::BAND_GAINS[0][2], -3.0);
        state.params.set(ParamId::BAND_GAINS[0][3], 2.0);
        state.params.set_bool(ParamId::BAND_KILLS[0][2], true);
        state.live_buf_ms[0] = 20.0;
        state.live_hpf_hz[0] = 35.0;
        state.live_width_pct[0] = 100.0;
        state.live_riaa[0] = true;

        for mode in [
            IsolatorMode::SoundSystem,
            IsolatorMode::Club,
            IsolatorMode::Standard,
        ] {
            let params = AppSetParams {
                isolator_mode: Some(mode),
                ..Default::default()
            };
            drive(&mut state, || client.call::<AppSet>(&params)).unwrap();
            let status = drive(&mut state, || client.call::<DeckStatus>(&A)).unwrap();
            let mixer = status.mixer.expect("deck.status includes the mixer");
            assert!(mixer.gain_db.is_finite() && mixer.volume_db.is_finite());
            assert_eq!(mixer.gain_db, 3.5);
            assert_eq!(mixer.volume_db, -8.0);
            assert!(mixer.headphone_cue);
            assert_eq!(
                mixer.live,
                LiveInputStatus {
                    riaa: true,
                    hpf_hz: 35.0,
                    width_percent: 100.0,
                    buffer_ms: 20.0,
                }
            );
            match mode {
                IsolatorMode::SoundSystem => check_bands(
                    &mixer.bands,
                    &[
                        ("SUB", 10.0, 10.0, false),
                        ("BASS", 8.0, 8.0, false),
                        ("MIDS", -3.0, -3.0, true),
                        ("TOPS", 2.0, 2.0, false),
                    ],
                ),
                IsolatorMode::Club => check_bands(
                    &mixer.bands,
                    &[
                        ("LOW", 10.0, 6.0, false),
                        ("LO-MID", 8.0, 6.0, false),
                        ("HI-MID", -3.0, -3.0, true),
                        ("HIGH", 2.0, 2.0, false),
                    ],
                ),
                IsolatorMode::Standard => check_bands(
                    &mixer.bands,
                    &[
                        ("LOW", 8.0, 6.0, false),
                        ("MID", -3.0, -3.0, true),
                        ("HIGH", 2.0, 2.0, false),
                    ],
                ),
            }
        }
    }

    // App status reports built time and live state fields.
    {
        let (mut state, mut client, _) = serve(None);
        let before = drive(&mut state, || client.call::<AppStatus>(&NoParams {})).unwrap();
        let built = before.built.as_deref().expect("built time");
        assert_eq!(built.len(), 16);
        assert_eq!(built.as_bytes()[4], b'-');
        assert_eq!(built.as_bytes()[7], b'-');
        assert_eq!(built.as_bytes()[10], b' ');
        assert_eq!(built.as_bytes()[13], b':');
        assert_eq!(built.bytes().filter(u8::is_ascii_digit).count(), 12);
        assert_eq!(before.recording, Some(false));
        assert_eq!(before.auto_dj, Some(false));
        assert_eq!(before.enter_deck, Some(DeckId::A));
        assert_eq!(before.cue_split, Some(false));

        state.recording = RecordingUi::Capturing(0);
        state.autodj.config.auto_enabled = true;
        state.crate_deck = 1;
        state.params.set_bool(ParamId::CUE_SPLIT_MONO, true);
        let after = drive(&mut state, || client.call::<AppStatus>(&NoParams {})).unwrap();
        assert_eq!(after.built.as_deref(), Some(built));
        assert_eq!(after.recording, Some(true));
        assert_eq!(after.auto_dj, Some(true));
        assert_eq!(after.enter_deck, Some(DeckId::B));
        assert_eq!(after.cue_split, Some(true));
    }
}

#[test]
fn dvs_ipc_round_trip_guards_and_connection_thread_telemetry() {
    use slktr_ipc::protocol::{
        DvsCalibrate, DvsCalibrateAction, DvsCalibrateParams, DvsCalibrationState, DvsMode, DvsSet,
        DvsSetParams, DvsStatus, DvsTelemetry, DvsTelemetryParams, DvsTimecodeFormat,
    };

    let (mut state, mut client, _endpoint) = serve(None);

    // 1. Default status.
    let status = drive(&mut state, || client.call::<DvsStatus>(&NoParams {})).unwrap();
    assert_eq!(status.deck_a.mode, DvsMode::Int);
    assert_eq!(status.deck_a.effective_mode, DvsMode::Int);
    assert!(!status.deck_a.riaa);

    // 2. Empty and out-of-range dvs.set updates are rejected with INVALID_PARAMS (-32602).
    let empty_err = drive(&mut state, || {
        client.call::<DvsSet>(&DvsSetParams::new(DeckId::A))
    })
    .unwrap_err();
    match empty_err {
        IpcError::Rpc(rpc) => assert_eq!(rpc.code, INVALID_PARAMS),
        other => panic!("expected INVALID_PARAMS, got {other:?}"),
    }

    let mut bad_gain = DvsSetParams::new(DeckId::A);
    bad_gain.input_gain_db = Some(99.0);
    let gain_err = drive(&mut state, || client.call::<DvsSet>(&bad_gain)).unwrap_err();
    match gain_err {
        IpcError::Rpc(rpc) => assert_eq!(rpc.code, INVALID_PARAMS),
        other => panic!("expected INVALID_PARAMS, got {other:?}"),
    }

    // DVS is off by default, so a timecode mode is refused and nothing changes.
    assert!(!status.dvs_enabled);
    let mut set_rel = DvsSetParams::new(DeckId::B);
    set_rel.mode = Some(DvsMode::Rel);
    set_rel.riaa = Some(true);
    let refused = drive(&mut state, || client.call::<DvsSet>(&set_rel));
    assert!(rejected(refused).contains("dvs_enabled"));
    assert!(!state.dvs_deck_status(DeckId::B).riaa);

    // 3. Valid dvs.set updates mode, format, RIAA, and gain, and reflects in deck.status.
    let mut set_abs = DvsSetParams::new(DeckId::A);
    set_abs.dvs_enabled = Some(true);
    set_abs.mode = Some(DvsMode::Abs);
    set_abs.format = Some(DvsTimecodeFormat::TraktorVinylA);
    set_abs.riaa = Some(true);
    set_abs.input_gain_db = Some(6.0);
    set_abs.swap_channels = Some(true);
    let updated = drive(&mut state, || client.call::<DvsSet>(&set_abs)).unwrap();
    assert_eq!(updated.mode, DvsMode::Abs);
    assert_eq!(updated.format, DvsTimecodeFormat::TraktorVinylA);
    assert!(updated.riaa);
    assert!((updated.input_gain_db - 6.0).abs() < 1e-4);
    assert!(updated.swap_channels);

    let deck_status = drive(&mut state, || {
        client.call::<DeckStatus>(&DeckParams { deck: DeckId::A })
    })
    .unwrap();
    let dvs_summary = deck_status.dvs.expect("deck.status should include dvs");
    assert_eq!(dvs_summary.mode, DvsMode::Abs);
    assert!(dvs_summary.riaa);

    // 4. deck.play is rejected (-32000) while DVS owns the deck.
    let play_err = drive(&mut state, || {
        client.call::<DeckPlay>(&DeckParams { deck: DeckId::A })
    })
    .unwrap_err();
    match play_err {
        IpcError::Rpc(rpc) => assert_eq!(rpc.code, REJECTED),
        other => panic!("expected REJECTED, got {other:?}"),
    }

    // 5. Switch to THRU and confirm deck.cue is rejected (-32000).
    let mut set_thru = DvsSetParams::new(DeckId::A);
    set_thru.mode = Some(DvsMode::Thru);
    let thru_status = drive(&mut state, || client.call::<DvsSet>(&set_thru)).unwrap();
    assert_eq!(thru_status.mode, DvsMode::Thru);

    let cue_err = drive(&mut state, || {
        client.call::<DeckCue>(&DeckParams { deck: DeckId::A })
    })
    .unwrap_err();
    match cue_err {
        IpcError::Rpc(rpc) => assert_eq!(rpc.code, REJECTED),
        other => panic!("expected REJECTED, got {other:?}"),
    }

    // 6. Calibration lifecycle.
    let cal_start = drive(&mut state, || {
        client.call::<DvsCalibrate>(&DvsCalibrateParams {
            deck: DeckId::A,
            action: DvsCalibrateAction::Start,
        })
    })
    .unwrap();
    assert_eq!(cal_start.state, DvsCalibrationState::Measuring);

    let cal_cancel = drive(&mut state, || {
        client.call::<DvsCalibrate>(&DvsCalibrateParams {
            deck: DeckId::A,
            action: DvsCalibrateAction::Cancel,
        })
    })
    .unwrap();
    assert_eq!(cal_cancel.state, DvsCalibrationState::Idle);

    // 7. dvs.telemetry is answered directly on the IPC connection thread WITHOUT draining UI IPC!
    let telemetry = client
        .call::<DvsTelemetry>(&DvsTelemetryParams {
            deck: DeckId::A,
            scope_points: 16,
        })
        .expect("dvs.telemetry must answer on the connection thread without UI poll");
    assert_eq!(telemetry.deck, DeckId::A);
    assert!(telemetry.rate.is_finite());
    assert!(telemetry.rpm.is_finite());
    assert!(telemetry.pitch_percent.is_finite());
    assert!(telemetry.scope.len() <= 16);

    // 8. Turning DVS off through deck B also returns deck A to INT.
    let mut off = DvsSetParams::new(DeckId::B);
    off.dvs_enabled = Some(false);
    drive(&mut state, || client.call::<DvsSet>(&off)).unwrap();
    let status = drive(&mut state, || client.call::<DvsStatus>(&NoParams {})).unwrap();
    assert!(!status.dvs_enabled);
    assert_eq!(status.deck_a.mode, DvsMode::Int);
}
