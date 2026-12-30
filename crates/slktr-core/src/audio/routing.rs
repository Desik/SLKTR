//! Multi-channel audio routing data types, validated output plans, and hot-plug states.
//!
//! All types in this module are pure data with zero dependency on `cpal` or OS audio APIs.
//! Settings types derive `Eq` (avoiding `f32` fields) so `AppSettings` remains `Eq`.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

/// Minimum booth gain in tenths of a dB (-60.0 dB, treated as silent).
pub const BOOTH_GAIN_MIN_TENTH_DB: i16 = -600;
/// Maximum booth gain in tenths of a dB (+6.0 dB).
pub const BOOTH_GAIN_MAX_TENTH_DB: i16 = 60;

/// Zero-based stereo channel pair on an audio interface.
///
/// `first = 0` represents physical channels `"1/2"`, `first = 2` represents `"3/4"`, etc.
/// Serializes as a 1-based label string (`"1/2"`, `"3/4"`, ...) in JSON.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChannelPair {
    pub first: u16,
}

impl ChannelPair {
    pub const CH_1_2: Self = Self { first: 0 };
    pub const CH_3_4: Self = Self { first: 2 };
    pub const CH_5_6: Self = Self { first: 4 };

    pub const fn new(first: u16) -> Self {
        Self { first }
    }

    pub const fn second(self) -> Option<u16> {
        self.first.checked_add(1)
    }

    /// Returns `true` when both channels of this pair fit within `channels`.
    pub const fn fits(self, channels: u16) -> bool {
        match self.first.checked_add(1) {
            Some(second) => second < channels,
            None => false,
        }
    }

    /// Returns `true` when this pair shares at least one physical channel with `other`.
    pub const fn overlaps(self, other: Self) -> bool {
        let a0 = self.first as u32;
        let a1 = a0 + 1;
        let b0 = other.first as u32;
        let b1 = b0 + 1;
        a0 <= b1 && b0 <= a1
    }

    /// Minimum channel count required to host this pair.
    pub const fn required_channels(self) -> u16 {
        self.first.saturating_add(2)
    }

    /// Human-readable 1-based label such as `"1/2"` or `"3/4"`.
    pub fn label(self) -> String {
        let left = u32::from(self.first) + 1;
        let right = left + 1;
        format!("{left}/{right}")
    }

    /// Parses `"1/2"`, `"3/4"`, or `"off"` / `"none"` (case-insensitive).
    pub fn parse_optional(raw: &str) -> Result<Option<Self>, String> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("off") || trimmed.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        Self::from_str(trimmed).map(Some)
    }
}

impl fmt::Display for ChannelPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let left = u32::from(self.first) + 1;
        let right = left + 1;
        write!(f, "{left}/{right}")
    }
}

impl FromStr for ChannelPair {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        let (left_str, right_str) = trimmed
            .split_once('/')
            .ok_or_else(|| format!("invalid channel pair '{trimmed}': expected 'N/M'"))?;
        let left: u32 = left_str
            .trim()
            .parse()
            .map_err(|_| format!("invalid channel pair '{trimmed}': bad left channel"))?;
        let right: u32 = right_str
            .trim()
            .parse()
            .map_err(|_| format!("invalid channel pair '{trimmed}': bad right channel"))?;
        if left == 0 || right != left + 1 {
            return Err(format!(
                "invalid channel pair '{trimmed}': channels must be consecutive 1-based integers"
            ));
        }
        let first = u16::try_from(left - 1)
            .map_err(|_| format!("invalid channel pair '{trimmed}': channel index out of range"))?;
        Ok(Self { first })
    }
}

impl Serialize for ChannelPair {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.label())
    }
}

impl<'de> Deserialize<'de> for ChannelPair {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum RawPair {
            Label(String),
            Object { first: u16 },
        }

        match RawPair::deserialize(deserializer)? {
            RawPair::Label(label) => Self::from_str(&label).map_err(serde::de::Error::custom),
            RawPair::Object { first } => Ok(Self { first }),
        }
    }
}

/// Identifies a host audio endpoint by stable device ID first, falling back to display name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeviceRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
}

impl DeviceRef {
    pub fn from_name(name: impl Into<String>) -> Self {
        Self {
            id: None,
            name: name.into(),
        }
    }

    pub fn with_id(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: Some(id.into()),
            name: name.into(),
        }
    }

    /// Matches against a live device's `(id, name)` pair, preferring stable ID when both are known.
    pub fn matches(&self, id: Option<&str>, name: &str) -> bool {
        if let (Some(wanted_id), Some(actual_id)) = (self.id.as_deref(), id)
            && !wanted_id.is_empty()
            && !actual_id.is_empty()
        {
            return wanted_id == actual_id;
        }
        self.name == name
    }
}

/// Logical output buses. Master, Cue, and Booth are active in v0.2.0; the 4-band variants are
/// reserved for future discrete multi-out routing without breaking serialization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputBus {
    Master,
    Cue,
    Booth,
    Sub,
    Bass,
    Mids,
    Tops,
}

/// Device and stereo channel-pair assignment for an output bus.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputAssignment {
    /// `None` means System Default (for master) or same device as master (for cue/booth).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceRef>,
    #[serde(default)]
    pub pair: ChannelPair,
}

/// How a stereo capture input feeds a deck or mic channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    #[default]
    Live,
    Thru,
    Dvs,
}

/// Device, stereo channel-pair, and mode assignment for a capture slot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputAssignment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceRef>,
    #[serde(default)]
    pub pair: ChannelPair,
    #[serde(default)]
    pub mode: InputMode,
}

/// Persisted multi-channel audio routing configuration (`wanted` state).
///
/// Hot-plug fallback never overwrites this struct; active runtime state is tracked separately.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioRoutingConfig {
    #[serde(default)]
    pub master: OutputAssignment,
    /// `None` means cue is off or split-mono on the master pair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue: Option<OutputAssignment>,
    /// `None` means booth output is disabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub booth: Option<OutputAssignment>,
    /// Booth output trim in tenths of a dB (`-600..=60`, `0` = unity).
    #[serde(default)]
    pub booth_gain_tenth_db: i16,
    /// Requested sample rate in Hz: `44_100` or `48_000` (`None` = 48,000 Hz, the default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    /// Requested hardware buffer size in frames (`None` = host default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_frames: Option<u32>,
    #[serde(default)]
    pub decks: [InputAssignment; 2],
    #[serde(default)]
    pub mic: InputAssignment,
}

impl Default for AudioRoutingConfig {
    fn default() -> Self {
        Self {
            master: OutputAssignment {
                device: None,
                pair: ChannelPair::CH_1_2,
            },
            cue: None,
            booth: None,
            booth_gain_tenth_db: 0,
            sample_rate: None,
            buffer_frames: None,
            decks: [
                InputAssignment {
                    device: None,
                    pair: ChannelPair::CH_1_2,
                    mode: InputMode::Live,
                },
                InputAssignment {
                    device: None,
                    pair: ChannelPair::CH_3_4,
                    mode: InputMode::Live,
                },
            ],
            mic: InputAssignment {
                device: None,
                pair: ChannelPair::CH_1_2,
                mode: InputMode::Live,
            },
        }
    }
}

impl AudioRoutingConfig {
    /// Booth gain trim in dB (`-60.0..=+6.0`).
    pub fn booth_gain_db(&self) -> f32 {
        f32::from(
            self.booth_gain_tenth_db
                .clamp(BOOTH_GAIN_MIN_TENTH_DB, BOOTH_GAIN_MAX_TENTH_DB),
        ) / 10.0
    }

    /// Sets booth gain trim in dB, clamped to `-60.0..=+6.0` and rounded to 0.1 dB.
    pub fn set_booth_gain_db(&mut self, db: f32) {
        let clamped = if db.is_finite() {
            db.clamp(-60.0, 6.0)
        } else {
            0.0
        };
        self.booth_gain_tenth_db = (clamped * 10.0).round() as i16;
    }

    /// Linear booth gain multiplier (`0.0` at or below `-60.0 dB`).
    pub fn booth_gain_linear(&self) -> f32 {
        let tenths = self
            .booth_gain_tenth_db
            .clamp(BOOTH_GAIN_MIN_TENTH_DB, BOOTH_GAIN_MAX_TENTH_DB);
        if tenths <= BOOTH_GAIN_MIN_TENTH_DB {
            0.0
        } else {
            10.0_f32.powf((f32::from(tenths) / 10.0) / 20.0)
        }
    }

    /// Returns `true` when `other_device` targets the same physical output as `self.master`.
    pub fn is_same_output_as_master(&self, other_device: Option<&DeviceRef>) -> bool {
        match (self.master.device.as_ref(), other_device) {
            (_, None) => true,
            (Some(master), Some(other)) => master.matches(other.id.as_deref(), &other.name),
            (None, Some(_)) => false,
        }
    }

    /// Validates that no two output buses assigned to the same device have overlapping channel pairs.
    pub fn validate(&self) -> Result<(), String> {
        let master_pair = self.master.pair;
        if let Some(cue) = self.cue.as_ref()
            && self.is_same_output_as_master(cue.device.as_ref())
            && master_pair.overlaps(cue.pair)
        {
            return Err(format!(
                "master pair {} overlaps cue pair {} on the same output device",
                master_pair, cue.pair
            ));
        }
        if let Some(booth) = self.booth.as_ref() {
            if self.is_same_output_as_master(booth.device.as_ref())
                && master_pair.overlaps(booth.pair)
            {
                return Err(format!(
                    "master pair {} overlaps booth pair {} on the same output device",
                    master_pair, booth.pair
                ));
            }
            if let Some(cue) = self.cue.as_ref() {
                let same_device = match (cue.device.as_ref(), booth.device.as_ref()) {
                    (None, None) => true,
                    (Some(c), Some(b)) => c.matches(b.id.as_deref(), &b.name),
                    (None, Some(b)) => self.is_same_output_as_master(Some(b)),
                    (Some(c), None) => self.is_same_output_as_master(Some(c)),
                };
                if same_device && cue.pair.overlaps(booth.pair) {
                    return Err(format!(
                        "cue pair {} overlaps booth pair {} on the same output device",
                        cue.pair, booth.pair
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Validated, fixed-size routing plan sent lock-free to the output audio callback.
///
/// Every channel pair stored inside `OutputPlan` is guaranteed to fit within `channels` (or
/// fall back safely to stereo split-mono when only 2 channels are available).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputPlan {
    pub channels: u16,
    pub master: ChannelPair,
    /// Dedicated cue pair on the main output device (`None` when cue is off, split-mono, or on a
    /// separate device via `cue_ring`).
    pub cue: Option<ChannelPair>,
    /// Dedicated booth pair on the main output device (`None` when booth is off or on a separate
    /// device via `booth_ring`).
    pub booth: Option<ChannelPair>,
    /// When `true`, the main callback also writes stereo cue frames into the separate-device cue ring.
    pub cue_ring: bool,
    /// When `true`, the main callback also writes stereo booth frames into the separate-device booth ring.
    pub booth_ring: bool,
    /// When `true` and no dedicated cue route is active, master output uses split-mono (L=cue, R=master).
    pub split_mono: bool,
}

impl Default for OutputPlan {
    fn default() -> Self {
        Self::stereo_default()
    }
}

impl OutputPlan {
    pub const fn stereo_default() -> Self {
        Self {
            channels: 2,
            master: ChannelPair::CH_1_2,
            cue: None,
            booth: None,
            cue_ring: false,
            booth_ring: false,
            split_mono: false,
        }
    }

    /// Builds a validated `OutputPlan` for a device opened with `channels` output channels.
    ///
    /// - If `master` does not fit in `channels`, falls back to `ChannelPair::CH_1_2`.
    /// - If `cue` on the main device does not fit in `channels` or overlaps `master`, drops
    ///   main-device cue and falls back to `split_mono` (unless `cue_ring` is active).
    /// - If `booth` on the main device does not fit in `channels` or overlaps `master`/`cue`,
    ///   drops main-device booth cleanly.
    pub const fn build(
        channels: u16,
        master: ChannelPair,
        cue: Option<ChannelPair>,
        booth: Option<ChannelPair>,
        cue_ring: bool,
        booth_ring: bool,
        split_mono: bool,
    ) -> Self {
        let master = if master.fits(channels) {
            master
        } else {
            ChannelPair::CH_1_2
        };

        let cue = match cue {
            Some(pair) if !cue_ring && pair.fits(channels) && !pair.overlaps(master) => Some(pair),
            _ => None,
        };

        let booth = match booth {
            Some(pair) if !booth_ring && pair.fits(channels) && !pair.overlaps(master) => match cue
            {
                Some(cue_pair) if pair.overlaps(cue_pair) => None,
                _ => Some(pair),
            },
            _ => None,
        };

        let has_dedicated_cue = cue.is_some() || cue_ring;
        let effective_split_mono = split_mono && !has_dedicated_cue;

        Self {
            channels,
            master,
            cue,
            booth,
            cue_ring,
            booth_ring,
            split_mono: effective_split_mono,
        }
    }

    pub const fn has_dedicated_cue(self) -> bool {
        self.cue.is_some() || self.cue_ring
    }

    pub const fn has_booth(self) -> bool {
        self.booth.is_some() || self.booth_ring
    }

    /// Minimum channel count needed on the main output stream for this plan.
    pub const fn required_channels(self) -> u16 {
        let mut req = self.master.required_channels();
        if let Some(cue) = self.cue {
            let cue_req = cue.required_channels();
            if cue_req > req {
                req = cue_req;
            }
        }
        if let Some(booth) = self.booth {
            let booth_req = booth.required_channels();
            if booth_req > req {
                req = booth_req;
            }
        }
        req
    }
}

/// Hardware capabilities of one host audio device (input, output, or full-duplex).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCapabilities {
    pub id: String,
    pub name: String,
    pub host: String,
    pub input_channels: u16,
    pub output_channels: u16,
    pub default_input: bool,
    pub default_output: bool,
    pub sample_rates: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_frames_min: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_frames_max: Option<u32>,
}

/// Current hot-plug / recovery state of the audio I/O subsystem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotplugState {
    #[default]
    Ready,
    Fallback,
    Lost,
    Recovering,
}

/// Lock-free classification of `cpal::StreamError` stored atomically by audio error callbacks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum StreamErrorKind {
    #[default]
    None = 0,
    Xrun = 1,
    RealtimeDenied = 2,
    DeviceChanged = 3,
    DeviceNotAvailable = 4,
    StreamInvalidated = 5,
    Backend = 6,
}

impl StreamErrorKind {
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::Xrun,
            2 => Self::RealtimeDenied,
            3 => Self::DeviceChanged,
            4 => Self::DeviceNotAvailable,
            5 => Self::StreamInvalidated,
            6 => Self::Backend,
            _ => Self::None,
        }
    }

    /// Fatal errors require stream teardown and hot-plug recovery; non-fatal errors keep the
    /// stream running and increment counters or trigger an async device-list refresh.
    pub const fn is_fatal(self) -> bool {
        matches!(
            self,
            Self::DeviceNotAvailable | Self::StreamInvalidated | Self::Backend
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing_pairs_fall_back_and_detect_collisions() {
        {
            // Channel pair parses formats and checks bounds.
            assert_eq!("1/2".parse::<ChannelPair>().unwrap(), ChannelPair::CH_1_2);
            assert_eq!("3/4".parse::<ChannelPair>().unwrap(), ChannelPair::CH_3_4);
            assert_eq!("5/6".parse::<ChannelPair>().unwrap(), ChannelPair::CH_5_6);
            assert_eq!(ChannelPair::CH_3_4.label(), "3/4");
            assert_eq!(ChannelPair::parse_optional("off").unwrap(), None);
            assert_eq!(
                ChannelPair::parse_optional("7/8").unwrap(),
                Some(ChannelPair::new(6))
            );
            assert!("0/1".parse::<ChannelPair>().is_err());
            assert!("1/3".parse::<ChannelPair>().is_err());
            assert!("bad".parse::<ChannelPair>().is_err());

            assert!(ChannelPair::CH_1_2.fits(2));
            assert!(!ChannelPair::CH_3_4.fits(2));
            assert!(ChannelPair::CH_3_4.fits(4));
            assert!(ChannelPair::new(1).overlaps(ChannelPair::CH_1_2));
            assert!(!ChannelPair::CH_1_2.overlaps(ChannelPair::CH_3_4));
        }
        {
            // Output plan falls back gracefully on stereo and prevents cue leak.
            // 2-channel device with cue requested on 3/4 falls back cleanly to split-mono.
            let plan = OutputPlan::build(
                2,
                ChannelPair::CH_1_2,
                Some(ChannelPair::CH_3_4),
                Some(ChannelPair::CH_5_6),
                false,
                false,
                true,
            );
            assert_eq!(plan.master, ChannelPair::CH_1_2);
            assert_eq!(plan.cue, None);
            assert_eq!(plan.booth, None);
            assert!(plan.split_mono);

            // Separate cue device (`cue_ring = true`) must never also assign main ch 3/4.
            let plan = OutputPlan::build(
                6,
                ChannelPair::CH_1_2,
                Some(ChannelPair::CH_3_4),
                Some(ChannelPair::CH_3_4),
                true,
                false,
                true,
            );
            assert_eq!(plan.cue, None);
            assert!(plan.cue_ring);
            assert_eq!(plan.booth, Some(ChannelPair::CH_3_4));
            assert!(!plan.split_mono);
        }
        {
            // Routing config detects same device pair collisions.
            let mut cfg = AudioRoutingConfig::default();
            assert!(cfg.validate().is_ok());

            cfg.cue = Some(OutputAssignment {
                device: None,
                pair: ChannelPair::CH_1_2,
            });
            assert!(cfg.validate().is_err());

            cfg.cue = Some(OutputAssignment {
                device: None,
                pair: ChannelPair::CH_3_4,
            });
            cfg.booth = Some(OutputAssignment {
                device: None,
                pair: ChannelPair::CH_3_4,
            });
            assert!(cfg.validate().is_err());

            cfg.booth = Some(OutputAssignment {
                device: None,
                pair: ChannelPair::CH_5_6,
            });
            assert!(cfg.validate().is_ok());
        }
    }
}
