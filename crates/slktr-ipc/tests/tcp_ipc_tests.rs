//! The opt-in TCP transport. Only loopback addresses are ever bound.

use serde_json::{Value, json};
use slktr_ipc::protocol::*;
use slktr_ipc::{
    Endpoint, IpcClient, IpcError, IpcServer, IpcTarget, MAX_CONNECTIONS, MAX_FRAME_BYTES,
    RequestHandler, TOKEN_ENV, TcpConfig,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Longest any single wait may take before the test fails.
const HANG: Duration = Duration::from_secs(10);
const TOKEN: &str = "s3cret-tcp-token";
const WRONG: &str = "wr0ng-guess";
const PLAY: &str = r#"{"jsonrpc":"2.0","method":"deck.play","params":{"deck":"a"}}"#;

fn status() -> DeckStatusResult {
    DeckStatusResult {
        deck: DeckId::A,
        source: DeckSource::File,
        loading: false,
        is_playing: true,
        playhead_samples: 48_000,
        playhead_seconds: 1.0,
        sample_rate: 48_000,
        duration_seconds: 2.0,
        playback_rate: 1.0,
        bpm: Some(120.0),
        key: None,
        title: Some("tone".into()),
        artist: None,
        path_key: None,
        loop_active: false,
        loop_beats: None,
        sync: false,
        master: true,
        quantize: false,
        load_error: None,
        dvs: None,
        mixer: None,
    }
}

/// Answers everything and counts `deck.play`, the command that must never slip through.
fn counting() -> (Arc<dyn RequestHandler>, Arc<AtomicUsize>) {
    let plays = Arc::new(AtomicUsize::new(0));
    let count = plays.clone();
    let handler = move |command: Command| {
        Ok(match command {
            Command::AppPing(_) => Reply::Ping(PingResult {
                version: "9.9.9".into(),
                pid: std::process::id(),
            }),
            Command::DeckStatus(_) => Reply::DeckStatus(Box::new(status())),
            Command::DeckPlay(_) => {
                count.fetch_add(1, Ordering::SeqCst);
                Reply::ACK
            }
            _ => Reply::ACK,
        })
    };
    (Arc::new(handler), plays)
}

fn loopback() -> SocketAddr {
    ([127, 0, 0, 1], 0).into()
}

fn start(token: Option<&str>) -> (IpcServer, SocketAddr, Arc<AtomicUsize>) {
    let (handler, plays) = counting();
    let server = IpcServer::start_tcp(TcpConfig::new(loopback(), token), handler).unwrap();
    let addr = server.tcp_addr().unwrap();
    (server, addr, plays)
}

fn connect(addr: SocketAddr, token: Option<&str>) -> IpcClient {
    IpcClient::connect_tcp(addr, token).unwrap()
}

fn ping(client: &mut IpcClient) -> Result<PingResult, IpcError> {
    client.call::<AppPing>(&NoParams {})
}

fn rpc_code<T>(result: Result<T, IpcError>) -> i32 {
    match result {
        Err(IpcError::Rpc(error)) => error.code,
        Err(other) => panic!("expected an RPC error, got {other:?}"),
        Ok(_) => panic!("expected an RPC error, got success"),
    }
}

fn request(id: u32, method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string() + "\n"
}

/// A connection that sends whatever it likes. Every read and write has a timeout.
struct Raw(BufReader<TcpStream>);

impl Raw {
    fn connect(addr: SocketAddr) -> Self {
        let stream = TcpStream::connect_timeout(&addr, HANG).unwrap();
        stream.set_read_timeout(Some(HANG)).unwrap();
        stream.set_write_timeout(Some(HANG)).unwrap();
        Self(BufReader::new(stream))
    }

    fn send(&mut self, bytes: &[u8]) {
        self.0.get_mut().write_all(bytes).unwrap();
    }

    fn receive(&mut self) -> Value {
        let mut line = String::new();
        self.0.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("{error}: {line:?}"))
    }

    /// Sends one request and returns the response to it.
    fn ask(&mut self, id: u32, method: &str, params: Value) -> Value {
        self.send(request(id, method, params).as_bytes());
        let reply = self.receive();
        assert_eq!(reply["id"], id, "{reply}");
        reply
    }

    /// Fails unless the server closed cleanly with nothing further to say. A reset fails.
    fn expect_end(mut self) {
        let mut rest = String::new();
        self.0.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "");
    }
}

#[test]
fn tcp_reach_and_bind_rules() {
    // A tokenless loopback server answers every way of reaching it.
    {
        let (_server, addr, _) = start(None);
        assert!(
            addr.ip().is_loopback() && addr.port() != 0,
            "the real port: {addr}"
        );
        let any: SocketAddr = ([0, 0, 0, 0], addr.port()).into();
        let target = IpcTarget::Tcp(TcpConfig::new(addr, None));
        let clients = [
            connect(addr, None),
            IpcClient::connect_target(&target).unwrap(),
            // A token the server does not need, and the address a server would be told to use.
            connect(addr, Some(TOKEN)),
            connect(any, None),
        ];
        for mut client in clients {
            assert_eq!(ping(&mut client).unwrap().version, "9.9.9");
            let deck = DeckParams { deck: DeckId::A };
            assert_eq!(client.call::<DeckStatus>(&deck).unwrap(), status());
        }

        let (handler, _) = counting();
        let v6: SocketAddr = "[::1]:0".parse().unwrap();
        match IpcServer::start_tcp(TcpConfig::new(v6, None), handler) {
            Ok(server) => {
                let bound = server.tcp_addr().unwrap();
                let any: SocketAddr = format!("[::]:{}", bound.port()).parse().unwrap();
                ping(&mut connect(bound, None)).unwrap();
                ping(&mut connect(any, None)).unwrap();
            }
            Err(IpcError::Io(error)) => eprintln!("IPv6 loopback unavailable, skipped: {error}"),
            Err(error) => panic!("{error}"),
        }
    }
    // The network needs a token and a taken port is reported.
    {
        let (handler, _) = counting();
        for text in ["0.0.0.0:0", "[::]:0", "192.0.2.1:0", "[::ffff:127.0.0.1]:0"] {
            let addr: SocketAddr = text.parse().unwrap();
            for token in [None, Some(""), Some("  \t")] {
                match IpcServer::start_tcp(TcpConfig::new(addr, token), handler.clone()) {
                    Err(error @ IpcError::TokenRequired(refused)) => {
                        assert_eq!(refused, addr);
                        assert!(error.to_string().contains(TOKEN_ENV), "{error}");
                    }
                    other => panic!("{text}: {:?}", other.map(|_| "bound")),
                }
            }
        }

        let (_server, addr, _) = start(None);
        let second = IpcServer::start_tcp(TcpConfig::new(addr, None), handler);
        assert!(matches!(second, Err(IpcError::AddressInUse(taken)) if taken == addr));
        ping(&mut connect(addr, None)).unwrap();
    }
}

#[test]
fn a_token_locks_each_connection_until_it_authenticates_and_never_leaks() {
    let (_server, addr, plays) = start(Some(TOKEN));
    let mut seen = Vec::new();
    let mut raw = Raw::connect(addr);
    let deck = json!({"deck": "a"});
    let hello = |token: &str| json!({ "token": token });

    // Neither a notification nor a request runs before authenticating.
    raw.send(format!("{PLAY}\n").as_bytes());
    for (id, method) in [(1, "deck.play"), (2, "deck.eject")] {
        let reply = raw.ask(id, method, deck.clone());
        assert_eq!(reply["error"]["code"], UNAUTHORIZED, "{reply}");
        seen.push(reply.to_string());
    }
    assert_eq!(plays.load(Ordering::SeqCst), 0);

    for params in [
        json!({}),
        json!({"token": TOKEN, "extra": 1}),
        json!({"tokn": TOKEN}),
        json!({"token": [TOKEN]}),
        json!([TOKEN, TOKEN]),
    ] {
        let reply = raw.ask(3, "auth.hello", params);
        assert_eq!(reply["error"]["code"], INVALID_PARAMS, "{reply}");
        seen.push(reply.to_string());
    }

    let reply = raw.ask(4, "auth.hello", hello(WRONG));
    assert_eq!(reply["error"]["code"], UNAUTHORIZED, "{reply}");
    seen.push(reply.to_string());
    let reply = raw.ask(5, "auth.hello", hello(TOKEN));
    assert_eq!(reply["result"]["authenticated"], true, "{reply}");
    let reply = raw.ask(6, "deck.play", deck.clone());
    assert!(reply.get("result").is_some(), "{reply}");
    assert_eq!(plays.load(Ordering::SeqCst), 1);

    // Authentication belongs to one connection.
    let mut other = connect(addr, None);
    let params = DeckParams { deck: DeckId::A };
    assert_eq!(rpc_code(other.call::<DeckPlay>(&params)), UNAUTHORIZED);
    let wrong = IpcClient::connect_tcp(addr, Some(WRONG)).map(|_| ());
    seen.push(format!("{wrong:?}"));
    assert_eq!(rpc_code(wrong), UNAUTHORIZED);
    ping(&mut connect(addr, Some(TOKEN))).unwrap();

    // The third wrong token is answered, then nothing else is.
    let mut guesser = Raw::connect(addr);
    for id in 1..=2 {
        let reply = guesser.ask(id, "auth.hello", hello(WRONG));
        assert_eq!(reply["error"]["code"], UNAUTHORIZED, "{reply}");
    }
    let last = request(3, "auth.hello", hello(WRONG)) + &request(4, "auth.hello", hello(TOKEN));
    guesser.send(last.as_bytes());
    let reply = guesser.receive();
    assert_eq!(reply["id"], 3, "{reply}");
    assert_eq!(reply["error"]["code"], UNAUTHORIZED, "{reply}");
    guesser.expect_end();
    assert_eq!(plays.load(Ordering::SeqCst), 1);

    let config = TcpConfig::new(addr, Some(TOKEN));
    seen.push(format!("{config:?} {:?}", IpcTarget::Tcp(config.clone())));
    let auth = AuthParams {
        token: TOKEN.into(),
    };
    seen.push(format!("{auth:?}"));
    for text in seen {
        assert!(!text.contains(TOKEN) && !text.contains(WRONG), "{text}");
    }
}

#[test]
fn refused_tcp_traffic_never_runs_and_still_gets_an_answer() {
    // Http requests are cut off before their body can run.
    {
        let (_server, addr, plays) = start(None);
        let post = format!(
            "POST / HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://example.invalid\r\n\
         Content-Type: text/plain\r\nContent-Length: {}\r\n\r\n{PLAY}\n",
            PLAY.len() + 1
        );
        let pipelined = format!("POST / HTTP/1.1\r\n{PLAY}\n{PLAY}\n");
        for attack in [post, pipelined] {
            let mut raw = Raw::connect(addr);
            raw.send(attack.as_bytes());
            let reply = raw.receive();
            assert_eq!(reply["error"]["code"], PARSE_ERROR, "{reply}");
            raw.expect_end();
        }
        assert_eq!(plays.load(Ordering::SeqCst), 0);
    }
    // Refusals arrive despite unread input and tcp slots are separate.
    {
        let (_server, addr, _) = start(None);

        // A frame that never ends, still being sent while the refusal comes back.
        let mut raw = Raw::connect(addr);
        let mut sender = raw.0.get_ref().try_clone().unwrap();
        let writer = thread::spawn(move || sender.write_all(&vec![b'x'; MAX_FRAME_BYTES * 3]));
        let reply = raw.receive();
        assert_eq!(reply["error"]["code"], INVALID_REQUEST, "{reply}");
        raw.expect_end();
        writer.join().unwrap().unwrap();

        let endpoint = Endpoint::new(&format!("slktr-tcp-it-{}", std::process::id())).unwrap();
        let (handler, _) = counting();
        let _local = IpcServer::start(endpoint.clone(), handler).unwrap();
        // The connection above has ended; its server thread needs a moment to notice.
        thread::sleep(Duration::from_millis(200));
        let mut held: Vec<_> = (0..MAX_CONNECTIONS)
            .map(|_| {
                let mut client = connect(addr, None);
                ping(&mut client).unwrap();
                client
            })
            .collect();

        let mut refused = Raw::connect(addr);
        refused.send(request(1, "app.ping", json!({})).repeat(200).as_bytes());
        let reply = refused.receive();
        assert_eq!(reply["error"]["code"], SERVER_BUSY, "{reply}");
        refused.expect_end();
        assert_eq!(rpc_code(ping(&mut connect(addr, None))), SERVER_BUSY);

        ping(&mut IpcClient::connect(&endpoint).unwrap()).unwrap();
        for client in &mut held {
            ping(client).unwrap();
        }
    }
}

#[test]
fn absent_servers_are_reported_and_shutdown_releases_every_connection() {
    let not_running = |addr: SocketAddr| {
        let started = Instant::now();
        let result = IpcClient::connect_tcp(addr, None);
        assert!(matches!(result, Err(IpcError::NotRunning)));
        let elapsed = started.elapsed();
        assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
    };
    let unused = TcpListener::bind(loopback()).unwrap();
    let addr = unused.local_addr().unwrap();
    drop(unused);
    not_running(addr);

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
    let config = TcpConfig::new(loopback(), Some(TOKEN));
    let mut server = IpcServer::start_tcp(config, handler.clone()).unwrap();
    let addr = server.tcp_addr().unwrap();

    let mut idle = Raw::connect(addr);
    let reply = idle.ask(1, "auth.hello", json!({ "token": TOKEN }));
    assert!(reply.get("result").is_some(), "{reply}");
    let mut stranger = Raw::connect(addr);
    let reply = stranger.ask(1, "app.ping", json!({}));
    assert_eq!(reply["error"]["code"], UNAUTHORIZED, "{reply}");
    let mut busy = connect(addr, Some(TOKEN));
    let call = thread::spawn(move || {
        busy.call::<DeckPlay>(&DeckParams { deck: DeckId::A })
            .map(|_| busy)
    });
    in_handler.recv_timeout(HANG).unwrap();

    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        release.send(()).unwrap();
    });
    let started = Instant::now();
    server.shutdown();
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
    assert_eq!(Arc::strong_count(&handler), 1, "handler threads remain");
    releaser.join().unwrap();

    let mut busy = call.join().unwrap().unwrap();
    assert!(ping(&mut busy).is_err());
    idle.expect_end();
    stranger.expect_end();
    not_running(addr);
}
