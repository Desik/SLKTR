//! Failures and their exit codes.

use slktr_core::ops::OpError;
use slktr_ipc::protocol::UNAUTHORIZED;
use slktr_ipc::{IpcError, TOKEN_ENV};

pub const EXIT_ERROR: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_NOT_RUNNING: u8 = 3;
pub const EXIT_REFUSED: u8 = 4;

#[derive(Debug)]
pub enum CliError {
    /// Wrong arguments or settings that the grammar alone cannot catch. Exit 2.
    Usage(String),
    /// File, database, analysis or lookup failure. Exit 1.
    Failed(String),
    /// Talking to the app failed. Exit 3 for `NotRunning`; 4 when it refused (-32000), timed out
    /// (-32001 or no answer), had no free connection (-32002) or rejected the token (-32003);
    /// 2 for an invalid endpoint; otherwise 1.
    Ipc(IpcError),
    /// A guided test stopped before it began, with a message fit for the DJ. Printed on stdout
    /// without an `error:` prefix, never with `--json`.
    Friendly { message: String, exit_code: u8 },
}

pub type CliResult<T = ()> = Result<T, CliError>;

impl From<IpcError> for CliError {
    fn from(error: IpcError) -> Self {
        Self::Ipc(error)
    }
}

/// `slktr-core` reports errors as text.
impl From<String> for CliError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<OpError> for CliError {
    fn from(error: OpError) -> Self {
        match error {
            OpError::Invalid(message) => Self::Usage(message),
            OpError::Failed(message) => Self::Failed(message),
        }
    }
}

impl CliError {
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Friendly { exit_code, .. } => *exit_code,
            _ => match self.kind() {
                "usage" => EXIT_USAGE,
                "not_running" => EXIT_NOT_RUNNING,
                "refused" | "timeout" | "busy" | "unauthorized" => EXIT_REFUSED,
                _ => EXIT_ERROR,
            },
        }
    }

    /// Stable identifier for `--json`: `usage`, `failed`, `not_running`, `refused`, `timeout`,
    /// `busy`, `unauthorized` or `ipc`.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Usage(_) | Self::Ipc(IpcError::InvalidEndpoint(_)) => "usage",
            Self::Failed(_) => "failed",
            Self::Friendly { exit_code, .. } if *exit_code == EXIT_NOT_RUNNING => "not_running",
            Self::Friendly { .. } => "failed",
            Self::Ipc(error) => error.kind(),
        }
    }

    /// What went wrong, without an `error:` prefix.
    pub fn message(&self) -> String {
        match self {
            Self::Friendly { message, .. } => message.clone(),
            Self::Usage(message) | Self::Failed(message) => message.clone(),
            // The app's text stays on one line so it cannot pose as further output.
            Self::Ipc(IpcError::Rpc(error)) => {
                let message = error.message.replace(['\r', '\n'], " ");
                if error.code == UNAUTHORIZED {
                    format!("{message} (check --token or {TOKEN_ENV})")
                } else {
                    message
                }
            }
            Self::Ipc(error) => error.to_string(),
        }
    }

    /// The app's error code, when it answered with one.
    pub fn rpc_code(&self) -> Option<i32> {
        match self {
            Self::Ipc(IpcError::Rpc(error)) => Some(error.code),
            _ => None,
        }
    }

    /// True when `main` should print [`Self::message`] to stdout without the `error:` prefix.
    pub fn friendly(&self) -> bool {
        matches!(self, Self::Friendly { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_ipc::protocol::{
        APP_CLOSING, APP_TIMEOUT, INTERNAL_ERROR, REJECTED, RpcError, SERVER_BUSY,
    };
    use std::time::Duration;

    #[test]
    fn exit_codes_and_kinds() {
        let rpc = |code| CliError::Ipc(IpcError::Rpc(RpcError::new(code, "no")));
        for (error, exit, kind) in [
            (CliError::Usage("u".into()), 2, "usage"),
            (CliError::Failed("f".into()), 1, "failed"),
            (IpcError::InvalidEndpoint("e".into()).into(), 2, "usage"),
            (IpcError::NotRunning.into(), 3, "not_running"),
            (IpcError::Timeout(Duration::ZERO).into(), 4, "timeout"),
            (IpcError::Disconnected.into(), 1, "ipc"),
            (rpc(REJECTED), 4, "refused"),
            (rpc(APP_TIMEOUT), 4, "timeout"),
            (rpc(SERVER_BUSY), 4, "busy"),
            (rpc(UNAUTHORIZED), 4, "unauthorized"),
            (rpc(APP_CLOSING), 3, "not_running"),
            (rpc(INTERNAL_ERROR), 1, "ipc"),
        ] {
            assert_eq!((error.exit_code(), error.kind()), (exit, kind), "{error:?}");
        }
    }
}
