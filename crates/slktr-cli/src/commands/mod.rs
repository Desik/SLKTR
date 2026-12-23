pub mod library;
pub mod live;

use crate::cli::Global;
use crate::output::Output;
use slktr_ipc::IpcTarget;

/// Everything a command needs besides its own arguments.
pub struct Context {
    pub global: Global,
    /// The app to talk to, resolved once at startup. An error means the IPC environment is broken;
    /// only commands that work without the app get to see it.
    pub target: Result<IpcTarget, String>,
    pub out: Output,
}
