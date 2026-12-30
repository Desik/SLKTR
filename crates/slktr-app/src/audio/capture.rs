//! What a deck's capture stream is doing, and where capture streams come from.

use slktr_core::audio::routing::ChannelPair;
use std::fmt;

use super::cpal_input::{CaptureRequest, OpenCapture};
use super::input::InputDeviceInfo;
use super::track::ENGINE_RATE;

/// What one capture slot's stream is doing. A LIVE deck whose running stream is lost stays LIVE,
/// silent, and reconnects by itself when its device returns. A deck returns to FILE only when a
/// failure leaves nothing to wait for, such as an input that never opened.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CaptureState {
    #[default]
    Off,
    Open {
        device: String,
        device_id: Option<String>,
        /// The device channels this slot listens to.
        pair: ChannelPair,
        /// The device's own rate, before any conversion to the engine rate.
        sample_rate: u32,
        /// Another slot listens to the same stream.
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
    /// An open stream on channels 1/2 at the engine rate, for previews and tests.
    #[allow(dead_code)]
    pub fn open(device: impl Into<String>, shared: bool, fallback: bool) -> Self {
        Self::Open {
            device: device.into(),
            device_id: None,
            pair: ChannelPair::CH_1_2,
            sample_rate: ENGINE_RATE,
            shared,
            fallback,
        }
    }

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
                pair,
                shared,
                fallback,
                ..
            } => {
                write!(f, "Input: {device}")?;
                if *pair != ChannelPair::CH_1_2 {
                    write!(f, " {pair}")?;
                }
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

#[cfg(test)]
pub(crate) type TestCallback =
    std::sync::Arc<std::sync::Mutex<Option<super::cpal_input::CaptureProcessor>>>;

type OpenStream = dyn FnMut(&CaptureRequest) -> Result<OpenCapture, String> + Send;

/// Lists and opens capture devices.
pub struct CaptureHost {
    pub(super) list: Box<dyn Fn() -> Vec<InputDeviceInfo> + Send>,
    pub(super) open: Box<OpenStream>,
}

impl CaptureHost {
    #[cfg(not(test))]
    pub fn system() -> Self {
        Self {
            list: Box::new(super::cpal_input::list_input_devices),
            open: Box::new(super::cpal_input::open_capture),
        }
    }

    /// One stereo device whose callbacks the test runs itself, on the processor it left behind.
    #[cfg(test)]
    pub(crate) fn driven_by_test() -> (Self, TestCallback) {
        use super::cpal_input::{CaptureFormat, CaptureProcessor};
        let callback = TestCallback::default();
        let opened = callback.clone();
        let host = Self {
            open: Box::new(move |request| {
                let (processor, control) = CaptureProcessor::new(CaptureFormat {
                    sample_rate: {
                        let rate = request.engine_rate;
                        if rate == 0 { ENGINE_RATE } else { rate }
                    },
                    channels: 2,
                });
                *opened.lock().unwrap() = Some(processor);
                Ok(OpenCapture {
                    stream: Box::new(()),
                    control,
                })
            }),
            ..Self::system()
        };
        (host, callback)
    }

    /// Tests never open a real microphone: one silent device that always works.
    #[cfg(test)]
    pub fn system() -> Self {
        use super::cpal_input::{CaptureFormat, CaptureProcessor};
        Self {
            list: Box::new(|| {
                vec![InputDeviceInfo {
                    name: "Test Input".into(),
                    is_default: true,
                    id: Some("test".into()),
                    channels: 2,
                    sample_rate: ENGINE_RATE,
                }]
            }),
            open: Box::new(|request| {
                let (processor, control) = CaptureProcessor::new(CaptureFormat {
                    sample_rate: {
                        let rate = request.engine_rate;
                        if rate == 0 { ENGINE_RATE } else { rate }
                    },
                    channels: 2,
                });
                Ok(OpenCapture {
                    stream: Box::new(processor),
                    control,
                })
            }),
        }
    }
}

/// A controllable simulated capture device for engine hot-plug tests: the device list and the
/// format each open gets can change between calls, and the current stream can be ended on demand.
#[cfg(test)]
pub(crate) struct TestCaptureDevices {
    devices: std::sync::Arc<std::sync::Mutex<Vec<InputDeviceInfo>>>,
    callback: TestCallback,
    health:
        std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<super::cpal_input::StreamHealth>>>>,
    opens: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(test)]
impl TestCaptureDevices {
    pub(crate) fn new(devices: Vec<InputDeviceInfo>) -> Self {
        Self {
            devices: std::sync::Arc::new(std::sync::Mutex::new(devices)),
            callback: TestCallback::default(),
            health: std::sync::Arc::new(std::sync::Mutex::new(None)),
            opens: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    pub(crate) fn set_devices(&self, devices: Vec<InputDeviceInfo>) {
        *self.devices.lock().unwrap() = devices;
    }

    pub(crate) fn callback(&self) -> TestCallback {
        self.callback.clone()
    }

    pub(crate) fn opens(&self) -> usize {
        self.opens.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Ends the current stream as a disconnected device would.
    pub(crate) fn lose_stream(&self) {
        if let Some(health) = self.health.lock().unwrap().as_ref() {
            health.record(slktr_core::audio::routing::StreamErrorKind::DeviceNotAvailable);
        }
    }

    pub(crate) fn host(&self) -> CaptureHost {
        use super::cpal_input::{CaptureFormat, CaptureProcessor};
        let devices = self.devices.clone();
        let callback = self.callback.clone();
        let health = self.health.clone();
        let opens = self.opens.clone();
        CaptureHost {
            list: Box::new({
                let devices = devices.clone();
                move || devices.lock().unwrap().clone()
            }),
            open: Box::new(move |request| {
                let (sample_rate, channels) = {
                    let devices = devices.lock().unwrap();
                    devices
                        .iter()
                        .find(|device| {
                            device.id.as_deref() == Some(request.device_id.as_str())
                                || device.name == request.device_id
                        })
                        .map(|device| (device.sample_rate, device.channels))
                        .unwrap_or((request.engine_rate.max(1), 2))
                };
                let (processor, control) = CaptureProcessor::new(CaptureFormat {
                    sample_rate: sample_rate.max(1),
                    channels: channels.max(2),
                });
                *callback.lock().unwrap() = Some(processor);
                *health.lock().unwrap() = Some(control.health.clone());
                opens.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(OpenCapture {
                    stream: Box::new(TestCaptureStream(callback.clone())),
                    control,
                })
            }),
        }
    }
}

#[cfg(test)]
struct TestCaptureStream(TestCallback);

#[cfg(test)]
impl Drop for TestCaptureStream {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = None;
    }
}
