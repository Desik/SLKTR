use crate::protocol::{
    Command, INTERNAL_ERROR, INVALID_REQUEST, JSONRPC_VERSION, PARSE_ERROR, Reply, RequestId,
    Response, RpcError, SERVER_BUSY,
};
use crate::transport::{Backoff, FrameError, Framed, Limit, Listener, Stream, Unlink};
use crate::{Endpoint, IpcError, MAX_FRAME_BYTES};
use serde_json::Value;
use std::io;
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

/// A running server. Dropping it is the same as [`IpcServer::shutdown`].
pub struct IpcServer {
    endpoint: Endpoint,
    stop: Arc<AtomicBool>,
    unlink: Unlink,
    accept: Option<JoinHandle<()>>,
}

impl IpcServer {
    /// Binds the endpoint and starts the `slktr-ipc-accept` thread. Fails with
    /// [`IpcError::AlreadyRunning`] when a live server owns it; a stale Unix socket file is
    /// replaced, and any other kind of file is never removed.
    pub fn start(endpoint: Endpoint, handler: Arc<dyn RequestHandler>) -> Result<Self, IpcError> {
        let listener = Listener::bind(&endpoint)?;
        let unlink = listener.unlinker();
        let stop = Arc::new(AtomicBool::new(false));
        let accept = thread::Builder::new()
            .name("slktr-ipc-accept".into())
            .spawn({
                let stop = Arc::clone(&stop);
                move || accept_loop(&listener, &handler, &stop)
            })
            .map_err(|error| {
                unlink.run();
                IpcError::Io(error)
            })?;
        Ok(Self {
            endpoint,
            stop,
            unlink,
            accept: Some(accept),
        })
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Stops accepting, closes every connection and joins all threads. Idle connections end
    /// within ~50 ms. A handler call in progress is waited for, so the host must first make its
    /// handler return. Idempotent.
    pub fn shutdown(&mut self) {
        let Some(accept) = self.accept.take() else {
            return;
        };
        // Unlink while still listening: afterwards the path may belong to a successor.
        self.unlink.run();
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

fn accept_loop(listener: &Listener, handler: &Arc<dyn RequestHandler>, stop: &Arc<AtomicBool>) {
    let mut connections: Vec<JoinHandle<()>> = Vec::with_capacity(MAX_CONNECTIONS);
    let mut backoff = Backoff::new();
    while !stop.load(Ordering::Acquire) {
        connections.retain(|connection| !connection.is_finished());
        match listener.accept() {
            Ok(stream) => {
                backoff.reset();
                if connections.len() >= MAX_CONNECTIONS {
                    refuse(stream, stop);
                    continue;
                }
                let handler = Arc::clone(handler);
                let stop = Arc::clone(stop);
                // Without a thread the stream is dropped, which the client sees as a close.
                if let Ok(connection) = thread::Builder::new()
                    .name("slktr-ipc-conn".into())
                    .spawn(move || serve(Framed::new(stream), &*handler, &stop))
                {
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
    // The connection is closed either way, so a failed write changes nothing.
    let _ = Framed::new(stream).write_frame(
        &encode(failure(None, busy)),
        limit(Some(BUSY_TIMEOUT), stop),
    );
}

fn limit(timeout: Option<Duration>, stop: &AtomicBool) -> Limit<'_> {
    Limit {
        deadline: timeout.map(|timeout| Instant::now() + timeout),
        stop: Some(stop),
    }
}

fn serve(mut connection: Framed, handler: &dyn RequestHandler, stop: &AtomicBool) {
    loop {
        let response = match connection.read_frame(limit(None, stop)) {
            Ok(frame) => dispatch(&frame, handler),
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
                    connection.drain(limit(Some(DRAIN_TIMEOUT), stop));
                }
                return;
            }
            Err(_) => return,
        };
        if let Some(response) = response
            && connection
                .write_frame(&encode(response), limit(Some(WRITE_TIMEOUT), stop))
                .is_err()
        {
            return;
        }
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
fn dispatch(frame: &[u8], handler: &dyn RequestHandler) -> Option<Response> {
    let value: Value = match serde_json::from_slice(frame) {
        Ok(value) => value,
        Err(error) => {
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

    let outcome = Command::parse(&method, params).and_then(|command| run(command, handler));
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
