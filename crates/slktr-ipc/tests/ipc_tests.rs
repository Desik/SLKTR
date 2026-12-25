//! The bus over real named pipes (Windows) and Unix sockets.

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

fn app_status() -> AppStatusResult {
    AppStatusResult {
        pid: 4242,
        version: "9.9.9".into(),
        mode: AppMode {
            console: ConsoleKind::Dj,
            layout: LayoutKind::DualDeck,
        },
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
            Command::AppStatus(_) => Reply::AppStatus(Box::new(app_status())),
            Command::DeckStatus(p) => Reply::DeckStatus(Box::new(status(p.deck))),
            Command::MicStatus(_) | Command::MicSet(_) => Reply::MicStatus(Box::new(mic_status())),
            Command::FxStatus(_) | Command::FxSet(_) => Reply::FxStatus(Box::new(fx_status())),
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

    let a = DeckParams { deck: DeckId::A };
    let deck = json!({"deck": "a"});
    let double = Command::DeckInstantDouble(InstantDoubleParams::onto(DeckId::B));
    let calls = [
        ("app.ping", json!({}), Command::AppPing(NoParams {})),
        ("app.status", Value::Null, Command::AppStatus(NoParams {})),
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
    ];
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
fn protocol_errors_leave_the_same_connection_usable() {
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
            format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#) + "\n"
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
        raw.send(b"{\"jsonrpc\":\"2.0\",\"method\":\"deck.play\",\"params\":{\"deck\":\"a\"}}\n");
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

#[test]
fn oversized_frames_are_refused_on_both_sides() {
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

#[test]
fn absent_and_duplicate_servers_are_reported() {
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

#[test]
fn shutdown_is_quick_joins_every_thread_and_frees_the_name() {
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

#[test]
fn a_slow_answer_times_out_and_closes_the_connection() {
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
