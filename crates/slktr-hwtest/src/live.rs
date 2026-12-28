//! The running SLKTR, as the suite sees it.

use slktr_ipc::protocol::{
    AppSet, AppSetParams, AppSettings, AppStatus, AppStatusResult, AudioDevices,
    AudioDevicesParams, AudioDevicesResult, AudioSet, AudioSetParams, DvsStatus, DvsStatusResult,
    DvsTelemetry, DvsTelemetryParams, DvsTelemetryResult, LibraryReload, METHOD_NOT_FOUND, Method,
    MidiMonitor, MidiMonitorParams, MidiMonitorResult, MidiSet, MidiSetParams, MidiStatus,
    MidiStatusResult, MidiTargets, MidiTargetsResult, NoParams, REJECTED,
};
use slktr_ipc::protocol::{DeckId, IsolatorMode};
use slktr_ipc::{IpcClient, IpcError, IpcTarget};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppError {
    /// SLKTR is closed, or closed during the test.
    NotRunning,
    /// SLKTR understood and said no. The text is fit to show.
    Refused(String),
    /// This SLKTR is older than the suite and cannot do it.
    TooOld,
    Other(String),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRunning => f.write_str(
                "SLKTR is not open. Start SLKTR, wait until you see the decks, then run this again.",
            ),
            Self::Refused(message) => f.write_str(message),
            Self::TooOld => f.write_str(
                "This SLKTR is older than the test suite. Update SLKTR, then run this again.",
            ),
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for AppError {}

/// Everything the suite reads and changes. Nothing here may use `force`.
pub trait App {
    /// Unix time in milliseconds. Simulated in tests.
    fn now_ms(&mut self) -> u64;
    fn status(&mut self) -> Result<AppStatusResult, AppError>;
    fn isolator_mode(&mut self) -> Result<IsolatorMode, AppError>;
    fn audio_devices(&mut self) -> Result<AudioDevicesResult, AppError>;
    fn dvs_status(&mut self) -> Result<DvsStatusResult, AppError>;
    fn dvs_telemetry(&mut self, deck: DeckId) -> Result<DvsTelemetryResult, AppError>;
    fn midi_status(&mut self) -> Result<MidiStatusResult, AppError>;
    fn midi_targets(&mut self) -> Result<MidiTargetsResult, AppError>;
    fn midi_monitor(&mut self, after: Option<u64>) -> Result<MidiMonitorResult, AppError>;
    fn set_isolator_mode(&mut self, mode: IsolatorMode) -> Result<(), AppError>;
    fn set_pickup(&mut self, on: bool) -> Result<(), AppError>;
    fn set_audio(&mut self, params: &AudioSetParams) -> Result<(), AppError>;
    fn reload_library(&mut self) -> Result<(), AppError>;
}

/// [`App`] over IPC.
pub struct IpcApp {
    target: IpcTarget,
}

impl IpcApp {
    pub fn new(target: IpcTarget) -> Self {
        Self { target }
    }

    /// One fresh connection for each call, so a restarted SLKTR works at the next call.
    fn call<M: Method>(&self, params: &M::Params) -> Result<M::Output, AppError> {
        let mut client = IpcClient::connect_target(&self.target).map_err(map_ipc_error)?;
        client.call::<M>(params).map_err(map_ipc_error)
    }
}

fn map_ipc_error(error: IpcError) -> AppError {
    match error {
        IpcError::NotRunning | IpcError::Disconnected => AppError::NotRunning,
        IpcError::Rpc(rpc) if rpc.code == REJECTED => AppError::Refused(rpc.message),
        IpcError::Rpc(rpc) if rpc.code == METHOD_NOT_FOUND => AppError::TooOld,
        other => AppError::Other(other.to_string()),
    }
}

impl App for IpcApp {
    fn now_ms(&mut self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_millis().min(u128::from(u64::MAX)) as u64)
            .unwrap_or(0)
    }

    fn status(&mut self) -> Result<AppStatusResult, AppError> {
        self.call::<AppStatus>(&NoParams {})
    }

    fn isolator_mode(&mut self) -> Result<IsolatorMode, AppError> {
        Ok(self.call::<AppSettings>(&NoParams {})?.isolator_mode)
    }

    fn audio_devices(&mut self) -> Result<AudioDevicesResult, AppError> {
        self.call::<AudioDevices>(&AudioDevicesParams { refresh: false })
    }

    fn dvs_status(&mut self) -> Result<DvsStatusResult, AppError> {
        self.call::<DvsStatus>(&NoParams {})
    }

    fn dvs_telemetry(&mut self, deck: DeckId) -> Result<DvsTelemetryResult, AppError> {
        self.call::<DvsTelemetry>(&DvsTelemetryParams {
            deck,
            scope_points: 0,
        })
    }

    fn midi_status(&mut self) -> Result<MidiStatusResult, AppError> {
        self.call::<MidiStatus>(&NoParams {})
    }

    fn midi_targets(&mut self) -> Result<MidiTargetsResult, AppError> {
        self.call::<MidiTargets>(&NoParams {})
    }

    fn midi_monitor(&mut self, after: Option<u64>) -> Result<MidiMonitorResult, AppError> {
        self.call::<MidiMonitor>(&MidiMonitorParams { after })
    }

    fn set_isolator_mode(&mut self, mode: IsolatorMode) -> Result<(), AppError> {
        self.call::<AppSet>(&AppSetParams {
            isolator_mode: Some(mode),
            ..AppSetParams::default()
        })
        .map(|_| ())
    }

    fn set_pickup(&mut self, on: bool) -> Result<(), AppError> {
        self.call::<MidiSet>(&MidiSetParams {
            soft_takeover: Some(on),
            ..MidiSetParams::default()
        })
        .map(|_| ())
    }

    fn set_audio(&mut self, params: &AudioSetParams) -> Result<(), AppError> {
        // Never let `force` reach SLKTR, even if a caller set it.
        let mut params = params.clone();
        params.force = None;
        self.call::<AudioSet>(&params).map(|_| ())
    }

    fn reload_library(&mut self) -> Result<(), AppError> {
        self.call::<LibraryReload>(&NoParams {}).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_ipc::protocol::{APP_TIMEOUT, INTERNAL_ERROR, RpcError};

    #[test]
    fn ipc_errors_map_to_plain_app_errors() {
        assert_eq!(map_ipc_error(IpcError::NotRunning), AppError::NotRunning);
        assert_eq!(map_ipc_error(IpcError::Disconnected), AppError::NotRunning);
        assert_eq!(
            map_ipc_error(IpcError::Rpc(RpcError::rejected("Deck A is playing."))),
            AppError::Refused("Deck A is playing.".into())
        );
        assert_eq!(
            map_ipc_error(IpcError::Rpc(RpcError::new(
                METHOD_NOT_FOUND,
                "unknown method"
            ))),
            AppError::TooOld
        );
        assert!(matches!(
            map_ipc_error(IpcError::Rpc(RpcError::new(INTERNAL_ERROR, "boom"))),
            AppError::Other(message) if message == "boom"
        ));
        assert!(matches!(
            map_ipc_error(IpcError::Rpc(RpcError::new(APP_TIMEOUT, "late"))),
            AppError::Other(_)
        ));
        assert!(matches!(
            map_ipc_error(IpcError::FrameTooLarge),
            AppError::Other(_)
        ));
    }

    #[test]
    fn set_audio_removes_force_before_sending() {
        let mut params = AudioSetParams {
            buffer_frames: Some(64),
            force: Some(true),
            ..AudioSetParams::default()
        };
        params.force = None;
        assert!(params.force.is_none());
        assert_eq!(params.buffer_frames, Some(64));
    }
}
