use crate::protocol::{
    AuthHello, AuthParams, AuthResult, Command, INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST,
    JSONRPC_VERSION, Method, PARSE_ERROR, Reply, RequestId, Response, RpcError, SERVER_BUSY,
    UNAUTHORIZED,
};
use crate::transport::{Backoff, FrameError, Framed, Limit, Listener, Stream, Unlink};
use crate::{Endpoint, IpcError, MAX_FRAME_BYTES, TcpConfig};
use serde_json::Value;
use std::hint::black_box;
use std::io;
use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Connections served at once. Further clients get `SERVER_BUSY` and are closed.
pub const MAX_CONNECTIONS: usize = 16;

/// Answers validated commands. Called from connection threads, possibly several at once, and may
/// block; it must return within [`Command::timeout`]. A panic becomes an internal error.
pub trait RequestHandler: Send + Sync + 'static {
    fn handle(&self, command: Command) -> Result<Reply, RpcError>;
}

impl<F> RequestHandler for F
where
    F: Fn(Command) -> Result<Reply, RpcError> + Send + Sync + 'static,
{
    fn handle(&self, command: Command) -> Result<Reply, RpcError> {
        self(command)
    }
}

/// How long a response may wait for a client that is not reading.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Turning a client away happens on the accept thread, so it must be brief.
const BUSY_TIMEOUT: Duration = Duration::from_millis(100);
/// How long an oversized request may keep arriving after it was refused.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
/// Pause after an unexpected accept failure so a persistent one cannot spin a core.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);
/// Wrong tokens a TCP connection may send before it is closed.
const MAX_WRONG_TOKENS: u32 = 3;

/// The TCP timeouts documented on [`TcpConfig`], replaceable by tests.
#[derive(Clone, Copy)]
struct Rules {
    /// Counted from accept.
    auth_timeout: Duration,
    /// Counted from the last complete request.
    idle_timeout: Duration,
}

const TCP_RULES: Rules = Rules {
    auth_timeout: Duration::from_secs(10),
    idle_timeout: Duration::from_secs(10 * 60),
};

/// What sets TCP connections apart. Local connections have none of this.
struct TcpPolicy {
    token: Option<String>,
    rules: Rules,
}

/// A running server. Dropping it is the same as [`IpcServer::shutdown`].
pub struct IpcServer {
    endpoint: Option<Endpoint>,
    tcp_addr: Option<SocketAddr>,
    stop: Arc<AtomicBool>,
    unlink: Option<Unlink>,
    accept: Option<JoinHandle<()>>,
}

impl IpcServer {
    /// Serves the same protocol over TCP, with its own [`MAX_CONNECTIONS`] slots so remote clients
    /// can never starve the local socket. Port 0 picks a free port; see [`IpcServer::tcp_addr`].
    /// Fails with [`IpcError::TokenRequired`] or [`IpcError::AddressInUse`]. [`TcpConfig`] lists
    /// the connection rules.
    pub fn start_tcp(
        config: TcpConfig,
        handler: Arc<dyn RequestHandler>,
    ) -> Result<Self, IpcError> {
        Self::start_tcp_with(config, handler, TCP_RULES)
    }

    fn start_tcp_with(
        config: TcpConfig,
        handler: Arc<dyn RequestHandler>,
        rules: Rules,
    ) -> Result<Self, IpcError> {
        let addr = config.addr();
        let token = config.token().map(str::to_owned);
        if !addr.ip().is_loopback() && token.is_none() {
            return Err(IpcError::TokenRequired(addr));
        }
        let (listener, bound) = Listener::bind_tcp(addr)?;
        let stop = Arc::new(AtomicBool::new(false));
        let policy = Some(Arc::new(TcpPolicy { token, rules }));
        let accept = spawn_accept("slktr-ipc-tcp-accept", listener, policy, handler, &stop)
            .map_err(IpcError::Io)?;
        Ok(Self {
            endpoint: None,
            tcp_addr: Some(bound),
            stop,
            unlink: None,
            accept: Some(accept),
        })
    }

    /// The address actually bound, or `None` for a local socket server.
    pub fn tcp_addr(&self) -> Option<SocketAddr> {
        self.tcp_addr
    }

    /// Binds the endpoint and starts the `slktr-ipc-accept` thread. Fails with
    /// [`IpcError::AlreadyRunning`] when a live server owns it; a stale Unix socket file is
    /// replaced, and any other kind of file is never removed.
    pub fn start(endpoint: Endpoint, handler: Arc<dyn RequestHandler>) -> Result<Self, IpcError> {
        let listener = Listener::bind(&endpoint)?;
        let unlink = listener.unlinker();
        let stop = Arc::new(AtomicBool::new(false));
        let listener = Listener::Local(listener);
        let accept =
            spawn_accept("slktr-ipc-accept", listener, None, handler, &stop).map_err(|error| {
                unlink.run();
                IpcError::Io(error)
            })?;
        Ok(Self {
            endpoint: Some(endpoint),
            tcp_addr: None,
            stop,
            unlink: Some(unlink),
            accept: Some(accept),
        })
    }

    /// The local endpoint, or `None` for a TCP server.
    pub fn endpoint(&self) -> Option<&Endpoint> {
        self.endpoint.as_ref()
    }

    /// Stops accepting, closes every connection and joins all threads. Idle connections end
    /// within ~50 ms. A handler call in progress is waited for, so the host must first make its
    /// handler return. Idempotent.
    pub fn shutdown(&mut self) {
        let Some(accept) = self.accept.take() else {
            return;
        };
        // Unlink while still listening: afterwards the path may belong to a successor.
        if let Some(unlink) = &self.unlink {
            unlink.run();
        }
        self.stop.store(true, Ordering::Release);
        // A panicked thread has nothing left to clean up.
        let _ = accept.join();
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn spawn_accept(
    name: &str,
    listener: Listener,
    tcp: Option<Arc<TcpPolicy>>,
    handler: Arc<dyn RequestHandler>,
    stop: &Arc<AtomicBool>,
) -> io::Result<JoinHandle<()>> {
    let stop = Arc::clone(stop);
    thread::Builder::new()
        .name(name.into())
        .spawn(move || accept_loop(&listener, &tcp, &handler, &stop))
}

fn accept_loop(
    listener: &Listener,
    tcp: &Option<Arc<TcpPolicy>>,
    handler: &Arc<dyn RequestHandler>,
    stop: &Arc<AtomicBool>,
) {
    let name = match tcp {
        Some(_) => "slktr-ipc-tcp-conn",
        None => "slktr-ipc-conn",
    };
    let mut connections: Vec<JoinHandle<()>> = Vec::with_capacity(MAX_CONNECTIONS);
    let mut backoff = Backoff::new();
    while !stop.load(Ordering::Acquire) {
        connections.retain(|connection| !connection.is_finished());
        match listener.accept() {
            Ok(stream) => {
                let accepted = Instant::now();
                backoff.reset();
                if connections.len() >= MAX_CONNECTIONS {
                    refuse(stream, stop);
                    continue;
                }
                let tcp = tcp.clone();
                let handler = Arc::clone(handler);
                let stop = Arc::clone(stop);
                // Without a thread the stream is dropped, which the client sees as a close.
                if let Ok(connection) = thread::Builder::new().name(name.into()).spawn(move || {
                    let session = Session::new(tcp.as_deref(), accepted);
                    serve(Framed::new(stream), session, &*handler, &stop);
                }) {
                    connections.push(connection);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => backoff.sleep(),
            Err(_) => thread::sleep(ACCEPT_RETRY),
        }
    }
    for connection in connections {
        let _ = connection.join();
    }
}

fn refuse(stream: Stream, stop: &AtomicBool) {
    let busy = RpcError::new(SERVER_BUSY, "too many open connections");
    let mut connection = Framed::new(stream);
    // One deadline for both steps keeps the accept thread's total wait short.
    let brief = limit(Some(BUSY_TIMEOUT), stop);
    // The connection is closed either way, so a failed write changes nothing.
    let _ = connection.write_frame(&encode(failure(None, busy)), brief);
    connection.finish(brief);
}

fn limit(timeout: Option<Duration>, stop: &AtomicBool) -> Limit<'_> {
    Limit {
        deadline: timeout.map(|timeout| Instant::now() + timeout),
        stop: Some(stop),
    }
}

/// Authentication state and remaining patience for one connection.
struct Session<'a> {
    tcp: Option<&'a TcpPolicy>,
    authenticated: bool,
    wrong_tokens: u32,
    accepted: Instant,
    last_request: Instant,
    /// Set when the connection must end after the current answer.
    closing: bool,
}

impl<'a> Session<'a> {
    fn new(tcp: Option<&'a TcpPolicy>, accepted: Instant) -> Self {
        Self {
            tcp,
            authenticated: tcp.is_none_or(|tcp| tcp.token.is_none()),
            wrong_tokens: 0,
            accepted,
            last_request: accepted,
            closing: false,
        }
    }

    /// When to give up waiting for the next request. Never, on a local connection.
    fn deadline(&self) -> Option<Instant> {
        self.tcp.map(|tcp| {
            if self.authenticated {
                self.last_request + tcp.rules.idle_timeout
            } else {
                self.accepted + tcp.rules.auth_timeout
            }
        })
    }

    fn hello(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params = params.unwrap_or_else(|| Value::Object(Default::default()));
        // The decoder's own message would quote the value, which may be the token.
        let AuthParams { token } = serde_json::from_value(params).map_err(|_| {
            RpcError::new(
                INVALID_PARAMS,
                format!(
                    "invalid params for {}: expected a string `token`",
                    AuthHello::NAME
                ),
            )
        })?;
        if let Some(expected) = self.tcp.and_then(|tcp| tcp.token.as_deref())
            && !same_secret(expected.as_bytes(), token.as_bytes())
        {
            self.authenticated = false;
            self.wrong_tokens += 1;
            self.closing |= self.wrong_tokens >= MAX_WRONG_TOKENS;
            return Err(RpcError::new(UNAUTHORIZED, "wrong token"));
        }
        self.authenticated = true;
        serde_json::to_value(AuthResult {
            authenticated: true,
        })
        .map_err(|error| RpcError::internal(error.to_string()))
    }
}

/// Compares without stopping at the first difference. Only the length can leak through timing.
fn same_secret(expected: &[u8], given: &[u8]) -> bool {
    expected.len() == given.len()
        && black_box(
            expected
                .iter()
                .zip(given)
                .fold(0, |differences, (a, b)| black_box(differences | (a ^ b))),
        ) == 0
}

fn serve(
    mut connection: Framed,
    mut session: Session<'_>,
    handler: &dyn RequestHandler,
    stop: &AtomicBool,
) {
    loop {
        let wait = Limit {
            deadline: session.deadline(),
            stop: Some(stop),
        };
        let response = match connection.read_frame(wait) {
            Ok(frame) => dispatch(&frame, &mut session, handler),
            Err(FrameError::TooLarge) => {
                let error = RpcError::new(
                    INVALID_REQUEST,
                    format!("request exceeds the {MAX_FRAME_BYTES} byte limit"),
                );
                let frame = encode(failure(None, error));
                if connection
                    .write_frame(&frame, limit(Some(WRITE_TIMEOUT), stop))
                    .is_ok()
                {
                    connection.end_output();
                    connection.drain(limit(Some(DRAIN_TIMEOUT), stop));
                }
                return;
            }
            // Earlier answers may still be on their way.
            Err(FrameError::TimedOut) => {
                connection.finish(limit(Some(DRAIN_TIMEOUT), stop));
                return;
            }
            Err(_) => return,
        };
        if let Some(response) = response {
            let mut write = limit(Some(WRITE_TIMEOUT), stop);
            // Not reading must not extend the time allowed for authenticating.
            if !session.authenticated {
                write.deadline = write.deadline.min(session.deadline());
            }
            if connection.write_frame(&encode(response), write).is_err() {
                return;
            }
        }
        if session.closing {
            connection.finish(limit(Some(DRAIN_TIMEOUT), stop));
            return;
        }
        // Taken afterwards, so time spent in the handler does not count as idle.
        session.last_request = Instant::now();
    }
}

fn failure(id: Option<RequestId>, error: RpcError) -> Response {
    Response {
        jsonrpc: JSONRPC_VERSION.into(),
        id,
        result: None,
        error: Some(error),
    }
}

/// Runs one frame. `None` means the request was a notification.
fn dispatch(
    frame: &[u8],
    session: &mut Session<'_>,
    handler: &dyn RequestHandler,
) -> Option<Response> {
    let value: Value = match serde_json::from_slice(frame) {
        Ok(value) => value,
        Err(error) => {
            // Over TCP this may be HTTP from a web page, with a command in the body.
            session.closing = session.tcp.is_some();
            let error = RpcError::new(PARSE_ERROR, format!("parse error: {error}"));
            return Some(failure(None, error));
        }
    };
    let invalid = |id, reason: &str| {
        let error = RpcError::new(INVALID_REQUEST, format!("invalid request: {reason}"));
        Some(failure(id, error))
    };
    let Value::Object(mut request) = value else {
        return invalid(None, "expected a single request object");
    };
    // Outer `None` is a notification; `Some(None)` is an explicit `"id": null`.
    let id: Option<Option<RequestId>> = match request.remove("id") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(id) => match serde_json::from_value(id) {
            Ok(id) => Some(Some(id)),
            Err(_) => return invalid(None, "id must be a string or an integer"),
        },
    };
    let reply_id = || id.clone().flatten();
    if request.get("jsonrpc").and_then(Value::as_str) != Some(JSONRPC_VERSION) {
        return invalid(reply_id(), "jsonrpc must be \"2.0\"");
    }
    let Some(Value::String(method)) = request.remove("method") else {
        return invalid(reply_id(), "method must be a string");
    };
    let params = request.remove("params");
    if !matches!(params, None | Some(Value::Object(_) | Value::Array(_))) {
        return invalid(reply_id(), "params must be an object or an array");
    }

    let outcome = if method == AuthHello::NAME {
        session.hello(params)
    } else if session.authenticated {
        Command::parse(&method, params).and_then(|command| run(command, handler))
    } else {
        Err(RpcError::new(
            UNAUTHORIZED,
            format!("authenticate with {} first", AuthHello::NAME),
        ))
    };
    let id = id?;
    Some(match outcome {
        Ok(result) => Response {
            jsonrpc: JSONRPC_VERSION.into(),
            id,
            result: Some(result),
            error: None,
        },
        Err(error) => failure(id, error),
    })
}

fn run(command: Command, handler: &dyn RequestHandler) -> Result<Value, RpcError> {
    let method = command.method();
    let reply: Reply = catch_unwind(AssertUnwindSafe(|| handler.handle(command)))
        .map_err(|_| RpcError::new(INTERNAL_ERROR, format!("{method} failed unexpectedly")))??;
    serde_json::to_value(reply).map_err(|error| RpcError::internal(error.to_string()))
}

/// Serializes a response as one frame, replacing one that would break the size limit.
fn encode(response: Response) -> Vec<u8> {
    let fits = |response: &Response| {
        serde_json::to_vec(response)
            .ok()
            .filter(|frame| frame.len() <= MAX_FRAME_BYTES)
    };
    let too_large = || RpcError::internal("response too large");
    let mut frame = fits(&response)
        .or_else(|| fits(&failure(response.id, too_large())))
        // Only a huge request id can still not fit.
        .or_else(|| fits(&failure(None, too_large())))
        .unwrap_or_default();
    frame.push(b'\n');
    frame
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;
    use std::sync::atomic::AtomicUsize;

    /// A loopback server that counts handler calls, and one raw client of it.
    fn open(token: Option<&str>, rules: Rules) -> (IpcServer, TcpStream, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&calls);
        let handler = move |_: Command| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(Reply::ACK)
        };
        let config = TcpConfig::new(([127, 0, 0, 1], 0).into(), token);
        let server = IpcServer::start_tcp_with(config, Arc::new(handler), rules).unwrap();
        let client = TcpStream::connect(server.tcp_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        (server, client, calls)
    }

    /// Everything the server sends before it closes. A reset fails the test.
    fn rest(mut client: TcpStream) -> String {
        let mut text = String::new();
        client.read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn a_command_hidden_in_an_http_request_never_runs() {
        let (_server, mut client, calls) = open(None, TCP_RULES);
        let attack = concat!(
            "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain\r\n\r\n",
            r#"{"jsonrpc":"2.0","method":"deck.play","params":{"deck":"a"}}"#,
            "\n"
        );
        client.write_all(attack.as_bytes()).unwrap();
        let answer = rest(client);
        assert_eq!(answer.lines().count(), 1, "{answer}");
        assert!(answer.contains("-32700"), "{answer}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn silent_and_idle_connections_are_closed() {
        let ping = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"app.ping\"}\n";

        // Activity does not postpone the authentication deadline: keep asking until it closes.
        let rules = Rules {
            auth_timeout: Duration::from_secs(1),
            ..TCP_RULES
        };
        let (_server, client, calls) = open(Some("s"), rules);
        let started = Instant::now();
        let mut answers = BufReader::new(client);
        let mut refused = 0;
        loop {
            // Writing or reading may fail once the server has closed.
            let mut answer = String::new();
            if answers.get_mut().write_all(ping).is_err()
                || answers.read_line(&mut answer).unwrap_or(0) == 0
            {
                break;
            }
            assert!(answer.contains("-32003"), "{answer}");
            refused += 1;
            assert!(started.elapsed() < Duration::from_secs(10), "still open");
            thread::sleep(Duration::from_millis(20));
        }
        assert!(started.elapsed() >= rules.auth_timeout);
        assert!(refused > 0);
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // Each request postpones the idle deadline. The gaps are short enough for a slow machine.
        let rules = Rules {
            idle_timeout: Duration::from_millis(1500),
            ..TCP_RULES
        };
        let (_server, mut client, calls) = open(None, rules);
        let started = Instant::now();
        for _ in 0..5 {
            thread::sleep(Duration::from_millis(400));
            client.write_all(ping).unwrap();
        }
        assert_eq!(rest(client).lines().count(), 5);
        assert!(started.elapsed() >= Duration::from_millis(3500));
        assert_eq!(calls.load(Ordering::SeqCst), 5);
    }
}
