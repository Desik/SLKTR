//! Pure-Rust, allocation-free Digital Vinyl System (DVS) timecode decoder.
//!
//! Signal chain:
//! 1. [`DcBlocker`] removes converter and phono-stage DC offset.
//! 2. [`RiaaEq`] optionally applies accurate 20 Hz–20 kHz software RIAA playback de-emphasis.
//! 3. [`QuadraturePll`] tracks signed platter velocity, levels, phase error, and confidence.
//! 4. [`BitstreamDecoder`] extracts LFSR bits from the carrier and resolves absolute position
//!    through a precomputed [`LfsrTable`].
//! 5. [`DvsDecoder`] combines the chain into a real-time safe block processor with lock-free
//!    [`DvsTelemetryBus`] and Lissajous [`ScopeRing`] output.
//! 6. [`DvsMachine`] turns decoded blocks into deck movement for the INT, ABS, REL and THRU modes.

pub mod dc;
pub mod decoder;
pub mod formats;
pub mod lfsr;
pub mod machine;
pub mod pll;
pub mod riaa;
pub mod telemetry;

/// Upper limit for the Sticker Lock lead-in offset, in seconds.
pub const MAX_LEAD_IN_OFFSET_SECS: f32 = 3_600.0;

/// Limits a Sticker Lock offset to `0.0..=MAX_LEAD_IN_OFFSET_SECS`. Non-finite values become 0.
pub fn sanitize_lead_in_offset_secs(seconds: f32) -> f32 {
    if seconds.is_finite() {
        seconds.clamp(0.0, MAX_LEAD_IN_OFFSET_SECS)
    } else {
        0.0
    }
}

pub use dc::DcBlocker;
pub use decoder::{DvsBlock, DvsConfig, DvsDecoder};
pub use formats::{TimecodeFormat, TimecodeId};
pub use lfsr::{BitstreamDecoder, BitstreamUpdate, INVALID_POSITION, LfsrTable, LockState};
pub use machine::{
    DvsCalibrationState, DvsCalibrator, DvsDeckSettings, DvsDriveAction, DvsMachine,
    DvsMachineState, DvsMode, DvsStepInput, SignalLossPolicy,
};
pub use pll::{PllOutput, QuadraturePll};
pub use riaa::{PhonoEq, RiaaEq};
pub use telemetry::{
    DEFAULT_SCOPE_CAPACITY, DvsTelemetryBus, DvsTelemetrySnapshot, ScopeRing, scope_ring,
};
