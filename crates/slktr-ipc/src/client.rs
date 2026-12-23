use crate::protocol::{
    AuthHello, AuthParams, JSONRPC_VERSION, Method, Request, RequestId, RpcError,
};
use crate::transport::{FrameError, Framed, Limit, Stream};
use crate::{Endpoint, IpcError, IpcTarget, MAX_FRAME_BYTES};
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

/// Added to a method's timeout so the app's own `APP_TIMEOUT` answer arrives first.
const TIMEOUT_MARGIN: Duration = Duration::from_secs(2);
/// How long to look for the server's explanation after it stopped taking our request.
const REFUSAL_WAIT: Duration = Duration::from_millis(200);

/// A blocking connection for sequential calls. After a transport error (anything but
/// [`IpcError::Rpc`]) the connection is closed and later calls return
/// [`IpcError::Disconnected`]; connect again. A request too large to send fails with
/// [`IpcError::FrameTooLarge`] before anything is written and leaves the connection usable.
pub struct IpcClient {
    /// `None` once the connection is unusable.
    connection: Option<Framed>,
    next_id: i64,
}

impl IpcClient {
    /// Connects to [`IpcTarget::resolve`]: TCP when configured, else the local socket.
    pub fn connect_default() -> Result<Self, IpcError> {
        Self::connect_target(&IpcTarget::resolve()?)
    }

    pub fn connect_target(target: &IpcTarget) -> Result<Self, IpcError> {
        match target {
            IpcTarget::Local(endpoint) => Self::connect(endpoint),
            IpcTarget::Tcp(config) => Self::connect_tcp(config.addr(), config.token()),
        }
    }

    /// Connects over TCP and, when `token` is given, authenticates before returning. A wrong
    /// token is an [`IpcError::Rpc`] with [`crate::protocol::UNAUTHORIZED`]. Without a token a
    /// server that needs one refuses the first call with the same code. An unspecified address
    /// (`0.0.0.0`, `::`) means this machine, so server and client can share one setting.
    pub fn connect_tcp(addr: SocketAddr, token: Option<&str>) -> Result<Self, IpcError> {
        let mut addr = addr;
        if addr.ip().is_unspecified() {
            addr.set_ip(match addr {
                SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
                SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
            });
        }
        let mut client = Self::over(Stream::connect_tcp(addr)?);
        if let Some(token) = token.filter(|token| !token.trim().is_empty()) {
            client.call::<AuthHello>(&AuthParams {
                token: token.into(),
            })?;
        }
        Ok(client)
    }

    /// Fails quickly with [`IpcError::NotRunning`] when nothing listens.
    pub fn connect(endpoint: &Endpoint) -> Result<Self, IpcError> {
        Stream::connect(endpoint).map(Self::over)
    }

    fn over(stream: Stream) -> Self {
        Self {
            connection: Some(Framed::new(stream)),
            next_id: 1,
        }
    }

    /// Typed call, e.g. `client.call::<DeckStatus>(&DeckParams { deck: DeckId::A })`. Waits for
    /// `M::TIMEOUT` plus a small margin.
    pub fn call<M: Method>(&mut self, params: &M::Params) -> Result<M::Output, IpcError> {
        let params = serde_json::to_value(params)
            .map_err(|error| IpcError::Protocol(format!("cannot encode params: {error}")))?;
        let result = self.call_raw(M::NAME, params, M::TIMEOUT + TIMEOUT_MARGIN)?;
        serde_json::from_value(result).map_err(|error| {
            self.connection = None;
            IpcError::Protocol(format!("unexpected {} result: {error}", M::NAME))
        })
    }

    /// Untyped call for tools that forward methods. `timeout` covers the whole exchange.
    pub fn call_raw(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, IpcError> {
        let Some(connection) = self.connection.as_mut() else {
            return Err(IpcError::Disconnected);
        };
        let id = self.next_id;
        let request = Request {
            jsonrpc: JSONRPC_VERSION.into(),
            id: Some(RequestId::Number(id)),
            method: method.into(),
            params: (!params.is_null()).then_some(params),
        };
        let mut frame = serde_json::to_vec(&request)
            .map_err(|error| IpcError::Protocol(format!("cannot encode request: {error}")))?;
        if frame.len() > MAX_FRAME_BYTES {
            return Err(IpcError::FrameTooLarge);
        }
        frame.push(b'\n');
        self.next_id += 1;

        let outcome = exchange(connection, &frame, id, timeout);
        if !matches!(outcome, Ok(_) | Err(IpcError::Rpc(_))) {
            self.connection = None;
        }
        outcome
    }
}

fn exchange(
    connection: &mut Framed,
    frame: &[u8],
    id: i64,
    timeout: Duration,
) -> Result<Value, IpcError> {
    // `None` (no deadline) only for timeouts too large to represent.
    let limit = Limit {
        deadline: Instant::now().checked_add(timeout),
        stop: None,
    };
    let failed = |error| match error {
        FrameError::Closed | FrameError::Stopped => IpcError::Disconnected,
        FrameError::TooLarge => IpcError::FrameTooLarge,
        FrameError::TimedOut => IpcError::Timeout(timeout),
        FrameError::Io(error) => IpcError::Io(error),
    };
    if let Err(error) = connection.write_frame(frame, limit) {
        if !matches!(error, FrameError::TimedOut) {
            // A server that refused us says why before closing.
            let wait = Limit {
                deadline: Some(Instant::now() + REFUSAL_WAIT),
                stop: None,
            };
            if let Ok(reply) = connection.read_frame(wait)
                && let Err(refusal @ IpcError::Rpc(_)) = parse_response(&reply, id)
            {
                return Err(refusal);
            }
        }
        return Err(failed(error));
    }
    let reply = connection.read_frame(limit).map_err(failed)?;
    parse_response(&reply, id)
}

fn parse_response(frame: &[u8], id: i64) -> Result<Value, IpcError> {
    let invalid = |reason: &str| IpcError::Protocol(reason.into());
    let Ok(Value::Object(mut response)) = serde_json::from_slice(frame) else {
        return Err(invalid("response is not a JSON object"));
    };
    if response.get("jsonrpc").and_then(Value::as_str) != Some(JSONRPC_VERSION) {
        return Err(invalid("response is not JSON-RPC 2.0"));
    }
    // Looked up by presence: a `null` result is still a result.
    let answered = response.remove("id");
    let ours = answered.as_ref().and_then(Value::as_i64) == Some(id);
    match (response.remove("result"), response.remove("error")) {
        (Some(result), None) if ours => Ok(result),
        // A `null` id is how the server answers a request it could not read.
        (None, Some(error)) if ours || answered == Some(Value::Null) => {
            let error: RpcError =
                serde_json::from_value(error).map_err(|_| invalid("malformed error object"))?;
            Err(IpcError::Rpc(error))
        }
        (Some(_), None) | (None, Some(_)) => Err(invalid("response id does not match")),
        _ => Err(invalid("expected exactly one of result and error")),
    }
}
