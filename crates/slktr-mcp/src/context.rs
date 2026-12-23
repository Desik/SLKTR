//! What every tool and resource needs.

use slktr_ipc::IpcTarget;
use std::path::PathBuf;

pub struct Context {
    /// Opened anew for each request, so changes by the app and the CLI are always seen.
    pub db: PathBuf,
    /// An error means the IPC environment is broken. The server still starts: library tools work,
    /// and live tools report this message.
    pub target: Result<IpcTarget, String>,
    pub no_reload: bool,
}
