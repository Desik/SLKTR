//! Opt-in TCP configuration and client target selection.

use crate::{Endpoint, IpcError};
use std::ffi::OsString;
use std::fmt;
use std::net::SocketAddr;

/// `ip:port` to serve or connect to, e.g. `127.0.0.1:9876` or `[::1]:9876`. Unset or empty means
/// no TCP.
pub const TCP_ENV: &str = "SLKTR_IPC_TCP";
/// Shared secret for TCP connections. Unset, empty or blank means none.
pub const TOKEN_ENV: &str = "SLKTR_IPC_TOKEN";

/// Where to serve or reach TCP, and the token to require or present.
///
/// Rules a server applies:
/// - A non-loopback address needs a token, otherwise it does not bind.
/// - With a token, every connection must send `auth.hello` first. Any other request is answered
///   with `UNAUTHORIZED` and any other notification is ignored. Three wrong tokens, or 10 s
///   without authenticating, close the connection.
/// - The first line that is not JSON closes the connection. Otherwise a web page could reach a
///   token-less loopback port by hiding a command in the body of an HTTP request.
/// - After 10 minutes without a request the connection is closed, so clients that vanished from
///   the network do not hold their slot. `app.ping` keeps a connection open.
///
/// Traffic is not encrypted: on an untrusted network the token can be observed.
#[derive(Clone, PartialEq, Eq)]
pub struct TcpConfig {
    addr: SocketAddr,
    token: Option<String>,
}

impl TcpConfig {
    /// A blank token counts as none.
    pub fn new(addr: SocketAddr, token: Option<&str>) -> Self {
        Self {
            addr,
            token: token
                .filter(|token| !token.trim().is_empty())
                .map(str::to_owned),
        }
    }

    /// Reads [`TCP_ENV`] and [`TOKEN_ENV`]. `Ok(None)` when TCP is not configured;
    /// [`IpcError::InvalidEndpoint`] when the address does not parse.
    pub fn from_env() -> Result<Option<Self>, IpcError> {
        Self::select(std::env::var_os(TCP_ENV), std::env::var_os(TOKEN_ENV))
    }

    /// Errors never quote a value: a misplaced token must not end up in a log.
    fn select(addr: Option<OsString>, token: Option<OsString>) -> Result<Option<Self>, IpcError> {
        let unicode = |name: &str, value: OsString| {
            value
                .into_string()
                .map_err(|_| IpcError::InvalidEndpoint(format!("{name} is not valid Unicode")))
        };
        let Some(addr) = addr else {
            return Ok(None);
        };
        let addr = unicode(TCP_ENV, addr)?;
        if addr.trim().is_empty() {
            return Ok(None);
        }
        let addr = addr.trim().parse().map_err(|_| {
            IpcError::InvalidEndpoint(format!(
                "{TCP_ENV} must be ip:port such as 127.0.0.1:9876 or [::1]:9876; \
                 host names are not supported"
            ))
        })?;
        let token = token.map(|token| unicode(TOKEN_ENV, token)).transpose()?;
        Ok(Some(Self::new(addr, token.as_deref())))
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }
}

impl fmt::Debug for TcpConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TcpConfig")
            .field("addr", &self.addr)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// The server a tool should talk to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IpcTarget {
    Local(Endpoint),
    Tcp(TcpConfig),
}

impl IpcTarget {
    /// [`TcpConfig::from_env`] when TCP is configured, else [`Endpoint::resolve`].
    pub fn resolve() -> Result<Self, IpcError> {
        Ok(match TcpConfig::from_env()? {
            Some(config) => Self::Tcp(config),
            None => Self::Local(Endpoint::resolve()?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_is_parsed_without_revealing_the_token() {
        let select =
            |addr: &str, token: &str| TcpConfig::select(Some(addr.into()), Some(token.into()));
        assert!(matches!(
            TcpConfig::select(None, Some("s".into())),
            Ok(None)
        ));
        assert!(matches!(select("  ", "s"), Ok(None)));
        let config = select(" [::1]:9876 ", " s3cret ").unwrap().unwrap();
        assert_eq!(config.addr(), "[::1]:9876".parse().unwrap());
        assert_eq!(config.token(), Some(" s3cret "));
        assert!(!format!("{config:?}").contains("s3cret"));
        assert_eq!(select("127.0.0.1:1", " ").unwrap().unwrap().token(), None);
        for bad in ["localhost:9876", "s3cret"] {
            let error = select(bad, "s3cret").unwrap_err().to_string();
            assert!(
                error.contains(TCP_ENV) && !error.contains("s3cret"),
                "{error}"
            );
        }
    }
}
