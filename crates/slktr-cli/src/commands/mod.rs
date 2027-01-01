pub mod audio;
pub mod dvs;
pub mod library;
pub mod live;
pub mod midi;
pub mod settings;
pub mod test;
pub mod usb;

use crate::cli::Global;
use crate::error::{CliError, CliResult};
use crate::output::Output;
use slktr_ipc::protocol::Method;
use slktr_ipc::{IpcClient, IpcTarget};

/// Everything a command needs besides its own arguments.
pub struct Context {
    pub global: Global,
    /// The app to talk to, resolved once at startup. An error means the IPC environment is broken;
    /// only commands that work without the app get to see it.
    pub target: Result<IpcTarget, String>,
    pub out: Output,
}

impl Context {
    /// A connection to the app, for several calls in a row.
    fn connect(&self) -> CliResult<IpcClient> {
        let target = self
            .target
            .as_ref()
            .map_err(|problem| CliError::Usage(problem.clone()))?;
        Ok(IpcClient::connect_target(target)?)
    }

    fn call<M: Method>(&self, params: &M::Params) -> CliResult<M::Output> {
        Ok(self.connect()?.call::<M>(params)?)
    }
}
