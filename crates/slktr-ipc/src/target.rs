//! Choosing the app to talk to from command line flags and environment variables, identically for
//! every companion tool.

use crate::{ENDPOINT_ENV, Endpoint, IpcTarget, TCP_ENV, TOKEN_ENV, TcpConfig};
use std::ffi::OsString;

/// Where the connection settings can come from. Blank values count as unset.
#[derive(Default)]
pub struct TargetSettings {
    /// Only when typed by the user, not when a flag was filled from the environment.
    pub tcp_flag: Option<String>,
    pub endpoint_flag: Option<String>,
    pub token_flag: Option<String>,
    pub tcp_env: Option<OsString>,
    pub endpoint_env: Option<OsString>,
    pub token_env: Option<OsString>,
}

/// The message never quotes a value that could be a misplaced token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetError {
    /// A typed flag is wrong: a usage error.
    Arguments(String),
    /// The environment is wrong. Work that does not need the app can go on.
    Environment(String),
}

impl TargetSettings {
    /// The given flags plus the process environment.
    pub fn with_env(
        tcp_flag: Option<String>,
        endpoint_flag: Option<String>,
        token_flag: Option<String>,
    ) -> Self {
        Self {
            tcp_flag,
            endpoint_flag,
            token_flag,
            tcp_env: std::env::var_os(TCP_ENV),
            endpoint_env: std::env::var_os(ENDPOINT_ENV),
            token_env: std::env::var_os(TOKEN_ENV),
        }
    }

    /// `--tcp`, `--endpoint`, `SLKTR_IPC_TCP`, `SLKTR_IPC_ENDPOINT`, then the default endpoint.
    pub fn resolve(self) -> Result<IpcTarget, TargetError> {
        use TargetError::{Arguments, Environment};
        let tcp_flag = self.tcp_flag.filter(|value| set(value));
        let endpoint_flag = self.endpoint_flag.filter(|value| set(value));
        let token_flag = self.token_flag.filter(|value| set(value));
        if tcp_flag.is_some() && endpoint_flag.is_some() {
            return Err(Arguments(
                "--tcp and --endpoint cannot be used together".into(),
            ));
        }

        // (value, the name to blame, whether it was typed)
        let mut tcp = tcp_flag.map(|value| (value, "--tcp", true));
        let mut endpoint = endpoint_flag.map(|value| (value, "--endpoint", true));
        if tcp.is_none() && endpoint.is_none() {
            tcp = variable(TCP_ENV, self.tcp_env)?.map(|value| (value, TCP_ENV, false));
            if tcp.is_none() {
                endpoint = variable(ENDPOINT_ENV, self.endpoint_env)?
                    .map(|value| (value, ENDPOINT_ENV, false));
            }
        }
        if tcp.is_none() && token_flag.is_some() {
            return Err(Arguments(format!(
                "--token only applies to TCP; give --tcp or set {TCP_ENV}"
            )));
        }
        let blame = |typed: bool, message: String| {
            if typed {
                Arguments(message)
            } else {
                Environment(message)
            }
        };

        if let Some((address, name, typed)) = tcp {
            let address = address.trim().parse().map_err(|_| {
                blame(
                    typed,
                    format!(
                        "{name} must be ip:port such as 127.0.0.1:9876 or [::1]:9876; \
                         host names are not supported"
                    ),
                )
            })?;
            let token = match token_flag {
                Some(token) => Some(token),
                None => variable(TOKEN_ENV, self.token_env)?,
            };
            return Ok(IpcTarget::Tcp(TcpConfig::new(address, token.as_deref())));
        }
        match endpoint {
            Some((address, name, typed)) => Endpoint::new(&address)
                .map(IpcTarget::Local)
                .map_err(|error| blame(typed, format!("{name}: {error}"))),
            None => Endpoint::resolve()
                .map(IpcTarget::Local)
                .map_err(|error| Environment(error.to_string())),
        }
    }
}

fn set(value: &str) -> bool {
    !value.trim().is_empty()
}

fn variable(name: &str, value: Option<OsString>) -> Result<Option<String>, TargetError> {
    match value.map(OsString::into_string) {
        Some(Ok(value)) => Ok(Some(value).filter(|value| set(value))),
        Some(Err(_)) => Err(TargetError::Environment(format!(
            "{name} is not valid Unicode"
        ))),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_priority() {
        let settings = |tcp_flag: &str, endpoint_flag: &str, tcp_env: &str| TargetSettings {
            tcp_flag: Some(tcp_flag.into()),
            endpoint_flag: Some(endpoint_flag.into()),
            tcp_env: Some(tcp_env.into()),
            endpoint_env: Some("from-env".into()),
            token_env: Some("s".into()),
            ..TargetSettings::default()
        };
        let tcp =
            |port: u16| IpcTarget::Tcp(TcpConfig::new(([127, 0, 0, 1], port).into(), Some("s")));
        let local = |name: &str| IpcTarget::Local(Endpoint::new(name).unwrap());
        for (given, expected) in [
            (settings("127.0.0.1:1", "", "127.0.0.1:2"), tcp(1)),
            (settings(" ", "typed", "127.0.0.1:2"), local("typed")),
            (settings("", "", "127.0.0.1:2"), tcp(2)),
            (settings("", "", " "), local("from-env")),
        ] {
            assert_eq!(given.resolve().unwrap(), expected);
        }
        assert!(matches!(
            settings("127.0.0.1:1", "typed", "").resolve(),
            Err(TargetError::Arguments(_))
        ));
        assert!(matches!(
            settings("", "", "localhost:1").resolve(),
            Err(TargetError::Environment(_))
        ));
    }
}
