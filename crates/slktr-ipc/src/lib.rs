//! Local IPC bus between the SLKTR desktop app and its companion tools (`slktr-cli`, `slktr-mcp`).
//!
//! JSON-RPC 2.0, one UTF-8 JSON object per `\n`-terminated line, over a user-local named pipe
//! (Windows) or Unix domain socket. Blocking threads only; there is no async runtime.
//!
//! The desktop app hosts an [`IpcServer`] and answers through a [`RequestHandler`]. Tools use
//! [`IpcClient`] and get [`IpcError::NotRunning`] when no app is listening.
//!
//! The local socket is the primary bus. The same protocol can additionally be served over TCP
//! ([`IpcServer::start_tcp`]) for WSL2, scripts and LAN remotes; see [`TcpConfig`] for its rules.
#![forbid(unsafe_code)]

mod client;
mod endpoint;
pub mod protocol;
mod redact;
mod server;
mod target;
mod tcp;
mod transport;

pub use client::IpcClient;
pub use endpoint::{ENDPOINT_ENV, Endpoint};
pub use redact::Redactor;
pub use server::{IpcServer, MAX_CONNECTIONS, RequestHandler};
pub use target::{TargetError, TargetSettings};
pub use tcp::{IpcTarget, TCP_ENV, TOKEN_ENV, TcpConfig};

use protocol::RpcError;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::time::Duration;

/// Largest accepted frame in either direction, excluding the newline.
pub const MAX_FRAME_BYTES: usize = 256 * 1024;

#[derive(Debug)]
pub enum IpcError {
    /// No desktop app is listening on the endpoint, possibly because it is still starting.
    NotRunning,
    /// Another live process already serves the endpoint.
    AlreadyRunning,
    /// The peer did not answer in time. The connection is unusable afterwards.
    Timeout(Duration),
    /// The peer closed the connection.
    Disconnected,
    FrameTooLarge,
    /// The peer sent something that is not a valid response to the request.
    Protocol(String),
    /// The app received the request and refused it.
    Rpc(RpcError),
    InvalidEndpoint(String),
    /// Refused to serve TCP beyond this machine without a token.
    TokenRequired(SocketAddr),
    /// Something already listens on the TCP address.
    AddressInUse(SocketAddr),
    Io(io::Error),
}

impl IpcError {
    /// Stable identifier companion tools report: `not_running`, `refused`, `timeout`, `busy`,
    /// `unauthorized`, `config` or `ipc`.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::NotRunning => "not_running",
            Self::Timeout(_) => "timeout",
            Self::InvalidEndpoint(_) => "config",
            Self::Rpc(error) => match error.code {
                protocol::REJECTED => "refused",
                protocol::APP_TIMEOUT => "timeout",
                protocol::SERVER_BUSY => "busy",
                protocol::UNAUTHORIZED => "unauthorized",
                protocol::APP_CLOSING => "not_running",
                _ => "ipc",
            },
            _ => "ipc",
        }
    }
}

impl fmt::Display for IpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRunning => f.write_str("SLKTR is not running (or is still starting)"),
            Self::AlreadyRunning => {
                f.write_str("another SLKTR instance already serves this endpoint")
            }
            Self::Timeout(after) => write!(f, "SLKTR did not answer within {after:?}"),
            Self::Disconnected => f.write_str("SLKTR closed the connection"),
            Self::FrameTooLarge => write!(f, "message exceeds {MAX_FRAME_BYTES} bytes"),
            Self::Protocol(message) => write!(f, "invalid IPC message: {message}"),
            Self::Rpc(error) => f.write_str(&error.message),
            Self::InvalidEndpoint(message) => write!(f, "invalid IPC endpoint: {message}"),
            Self::TokenRequired(addr) => write!(
                f,
                "{addr} is reachable from the network; set {TOKEN_ENV} to a secret token first"
            ),
            Self::AddressInUse(addr) => write!(f, "{addr} is already in use"),
            Self::Io(error) => write!(f, "IPC I/O error: {error}"),
        }
    }
}

impl std::error::Error for IpcError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
