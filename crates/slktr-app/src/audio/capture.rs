//! What a deck's capture stream is doing, and where capture streams come from.

use rune::{AudioInputConfig, AudioInputDevice, AudioInputStream};
use std::fmt;

/// One deck's capture stream. Everything but `Off` and `Open` ends LIVE mode for the deck.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CaptureState {
    #[default]
    Off,
    Open {
        device: String,
        /// The other deck listens to the same stream.
        shared: bool,
        /// The chosen device is missing and the default stands in for it.
        fallback: bool,
    },
    NoDevice,
    /// The device refused to open.
    Failed(String),
    /// An open stream stopped by itself.
    Lost(String),
}

impl CaptureState {
    pub fn is_failure(&self) -> bool {
        matches!(self, Self::NoDevice | Self::Failed(_) | Self::Lost(_))
    }

    /// The device being captured, if the stream is open.
    pub fn device(&self) -> Option<&str> {
        match self {
            Self::Open { device, .. } => Some(device),
            _ => None,
        }
    }
}

impl fmt::Display for CaptureState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Off => f.write_str("Input off"),
            Self::Open {
                device,
                shared,
                fallback,
            } => {
                write!(f, "Input: {device}")?;
                if *shared {
                    f.write_str(" (shared)")?;
                }
                if *fallback {
                    f.write_str(" (fallback)")?;
                }
                Ok(())
            }
            Self::NoDevice => f.write_str("No audio input devices"),
            Self::Failed(error) => write!(f, "Input error: {error}"),
            Self::Lost(reason) => write!(f, "Input lost: {reason}"),
        }
    }
}

type OpenStream = dyn FnMut(AudioInputConfig) -> Result<AudioInputStream, String> + Send;

/// Lists and opens capture devices.
pub struct CaptureHost {
    pub(super) list: Box<dyn Fn() -> Vec<AudioInputDevice> + Send>,
    pub(super) open: Box<OpenStream>,
}

impl CaptureHost {
    #[cfg(not(test))]
    pub fn system() -> Self {
        Self {
            list: Box::new(rune::list_audio_input_devices),
            open: Box::new(|config| {
                AudioInputStream::open(config).map_err(|error| error.to_string())
            }),
        }
    }

    /// Tests never open a real microphone: one silent device that always works.
    #[cfg(test)]
    pub fn system() -> Self {
        Self {
            list: Box::new(|| vec![AudioInputDevice::new("test", "Test Input", true, 2, 48_000)]),
            open: Box::new(|config| {
                AudioInputStream::open_synthetic(config)
                    .map(|(stream, _)| stream)
                    .map_err(|error| error.to_string())
            }),
        }
    }
}
