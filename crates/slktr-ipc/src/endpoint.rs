//! Where the bus lives.
//!
//! - Windows: named pipe `slktr-ipc-<user>`; pipe names are machine-wide, so the user name keeps
//!   two signed-in users apart. Remote clients are rejected.
//! - Unix: `$XDG_RUNTIME_DIR/slktr-ipc.sock`, else `<temp>/slktr-<uid>/slktr-ipc.sock` in a
//!   directory that must belong to the user with mode 0700.
//!
//! [`ENDPOINT_ENV`] overrides both: a pipe name on Windows, a socket path on Unix.

use crate::IpcError;
use std::ffi::OsString;

pub const ENDPOINT_ENV: &str = "SLKTR_IPC_ENDPOINT";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// Pipe name without the `\\.\pipe\` prefix, or absolute socket path.
    address: String,
}

impl Endpoint {
    /// The override from [`ENDPOINT_ENV`] when set and not blank, else the user's default.
    pub fn resolve() -> Result<Self, IpcError> {
        Self::select(std::env::var_os(ENDPOINT_ENV))
    }

    fn select(configured: Option<OsString>) -> Result<Self, IpcError> {
        match configured.filter(|value| !value.to_string_lossy().trim().is_empty()) {
            Some(value) => Self::new(
                value
                    .to_str()
                    .ok_or_else(|| invalid(format!("{ENDPOINT_ENV} is not valid Unicode")))?,
            ),
            None => default_endpoint(),
        }
    }

    /// An explicit endpoint. Windows accepts a pipe name with or without the `\\.\pipe\` prefix.
    /// On Unix an absolute path is used as is and a bare name becomes `<name>.sock` in the
    /// default directory. Works with the same bare name on every platform (used by tests).
    pub fn new(address: &str) -> Result<Self, IpcError> {
        if address.contains('\0') {
            return Err(invalid("name contains a NUL byte".into()));
        }
        parse(address).map(|address| Self { address })
    }

    pub fn address(&self) -> &str {
        &self.address
    }
}

fn invalid(message: String) -> IpcError {
    IpcError::InvalidEndpoint(message)
}

#[cfg(windows)]
fn parse(address: &str) -> Result<String, IpcError> {
    const PREFIX: &str = r"\\.\pipe\";
    // Windows limits the whole pipe path to 256 characters.
    const MAX_NAME: usize = 256 - PREFIX.len();
    let name = match address.get(..PREFIX.len()) {
        Some(start) if start.eq_ignore_ascii_case(PREFIX) => &address[PREFIX.len()..],
        _ => address,
    };
    if name.is_empty() || name.contains('\\') || name.encode_utf16().count() > MAX_NAME {
        return Err(invalid(format!("{address:?} is not a pipe name")));
    }
    Ok(name.into())
}

#[cfg(windows)]
fn default_endpoint() -> Result<Endpoint, IpcError> {
    let user = std::env::var_os("USERNAME").unwrap_or_default();
    Endpoint::new(&default_name(&user.to_string_lossy()))
}

#[cfg(windows)]
fn default_name(user: &str) -> String {
    let user: String = user
        .chars()
        .take(64)
        .map(|c| match c {
            c if c.is_alphanumeric() || "-_.".contains(c) => c,
            _ => '_',
        })
        .collect::<String>()
        .to_lowercase();
    let user = if user.is_empty() { "user" } else { &user };
    format!("slktr-ipc-{user}")
}

#[cfg(unix)]
fn parse(address: &str) -> Result<String, IpcError> {
    // `sun_path` size including the terminating NUL.
    const SUN_PATH: usize = if cfg!(any(target_os = "linux", target_os = "android")) {
        108
    } else {
        104
    };
    let path = if address.starts_with('/') {
        address.to_owned()
    } else if address.is_empty() || address.contains('/') {
        return Err(invalid(format!(
            "{address:?} is neither an absolute path nor a bare name"
        )));
    } else {
        in_default_dir(&format!("{address}.sock"))?
    };
    if path.len() >= SUN_PATH {
        return Err(invalid(format!("socket path {path:?} is too long")));
    }
    Ok(path)
}

#[cfg(unix)]
fn default_endpoint() -> Result<Endpoint, IpcError> {
    Endpoint::new(&in_default_dir("slktr-ipc.sock")?)
}

#[cfg(unix)]
fn in_default_dir(file: &str) -> Result<String, IpcError> {
    use std::path::PathBuf;

    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute() && dir.is_dir());
    let dir = match runtime {
        Some(dir) => dir,
        None => private_temp_dir()?,
    };
    dir.join(file)
        .into_os_string()
        .into_string()
        .map_err(|_| invalid("socket directory is not valid Unicode".into()))
}

/// `<temp>/slktr-<uid>`, refused unless only this user can use it.
#[cfg(unix)]
fn private_temp_dir() -> Result<std::path::PathBuf, IpcError> {
    use std::io::ErrorKind;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT: AtomicU32 = AtomicU32::new(0);

    let temp = std::env::temp_dir();
    // The owner of a file we create is our uid, which std does not otherwise expose.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    // Threads can read the same time: macOS clocks tick in microseconds.
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let probe = temp.join(format!("slktr-uid-{}-{nanos}-{n}", std::process::id()));
    let uid = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .and_then(|file| file.metadata())
        .map(|meta| meta.uid());
    // Best effort: an empty leftover in the temp directory is harmless.
    let _ = std::fs::remove_file(&probe);
    let uid = uid.map_err(IpcError::Io)?;

    let dir = temp.join(format!("slktr-{uid}"));
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(IpcError::Io(error)),
        _ => {}
    }
    let meta = std::fs::symlink_metadata(&dir).map_err(IpcError::Io)?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(invalid(format!(
            "{} is not a private directory of this user",
            dir.display()
        )));
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_names_and_override() {
        let named = Endpoint::select(Some("slktr-test".into())).unwrap();
        assert_eq!(named, Endpoint::new("slktr-test").unwrap());
        assert!(Endpoint::new("").is_err());
        #[cfg(windows)]
        {
            assert_eq!(named.address(), "slktr-test");
            assert_eq!(Endpoint::new(r"\\.\PIPE\slktr-test").unwrap(), named);
            assert!(Endpoint::new(r"\\.\pipe\").is_err());
            assert!(Endpoint::new(r"a\b").is_err());
            assert_eq!(default_name(r"Dom\Jo Doe"), "slktr-ipc-dom_jo_doe");
        }
        #[cfg(unix)]
        {
            assert!(named.address().ends_with("/slktr-test.sock"));
            assert!(Endpoint::new("relative/path").is_err());
            assert!(Endpoint::new(&"/x".repeat(80)).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn threads_can_look_up_the_private_directory_at_once() {
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| (0..200).for_each(|_| drop(private_temp_dir().unwrap())));
            }
        });
    }
}
