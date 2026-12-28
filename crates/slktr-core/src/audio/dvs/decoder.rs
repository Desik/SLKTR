//! Cohesive real-time DVS timecode decoder combining DC removal, software RIAA EQ,
//! quadrature PLL velocity tracking, and LFSR absolute position decoding.

use std::sync::Arc;

use super::dc::{DcBlocker, flush};
use super::formats::TimecodeFormat;
use super::lfsr::{BitstreamDecoder, LfsrTable, LockState};
use super::pll::QuadraturePll;
use super::riaa::{PhonoEq, RiaaEq};
use super::sanitize_lead_in_offset_secs;
use super::telemetry::DvsTelemetryBus;

/// Decimation factor for Lissajous scope points pushed from the audio path.
/// At 48 kHz this emits 6,000 X/Y points/s (~6 points per 1 kHz carrier cycle); at 44.1 kHz
/// it is about 5,500 points/s.
const SCOPE_DECIMATION: u32 = 8;

/// Runtime configuration for [`DvsDecoder`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DvsConfig {
    pub phono_eq: PhonoEq,
    /// Pre-PLL input gain in dB (`-24.0..=48.0`).
    pub input_gain_db: f32,
    /// Signal detection threshold in dBFS (`-72.0..=-12.0`).
    pub threshold_db: f32,
    /// Swap left and right capture channels to fix reversed RCA wiring.
    pub swap_channels: bool,
    /// Lead-in offset subtracted from decoded absolute timecode seconds (`0.0..=120.0`).
    pub lead_in_seconds: f32,
    /// Sticker Lock offset subtracted from decoded absolute timecode seconds (`0.0..=3600.0`).
    pub lead_in_offset_secs: f32,
}

impl Default for DvsConfig {
    fn default() -> Self {
        Self {
            phono_eq: PhonoEq::Line,
            input_gain_db: 0.0,
            threshold_db: -42.0,
            swap_channels: false,
            lead_in_seconds: 0.0,
            lead_in_offset_secs: 0.0,
        }
    }
}

/// Output summary produced for each processed stereo audio block.
#[derive(Clone, Copy, Debug, Default)]
pub struct DvsBlock {
    /// Signed playback velocity (`1.0` = nominal 33.3 RPM forward, `-1.0` = reverse).
    pub velocity: f64,
    /// Decoded absolute position in seconds (with lead-in and Sticker Lock offsets applied), or
    /// `None` when unlocked.
    pub position_seconds: Option<f64>,
    /// Raw absolute record position in seconds, before any lead-in or Sticker Lock offset.
    pub raw_position_seconds: Option<f64>,
    /// Decoded absolute position in audio frames at the decoder's sample rate, or `None`.
    pub position_samples: Option<u64>,
    /// Current bitstream lock state.
    pub lock: LockState,
    /// Carrier & quadrature confidence (`0.0..=1.0`).
    pub confidence: f32,
    /// Bitstream coherence quality (`0.0..=1.0`).
    pub signal_quality: f32,
    /// Carrier phase angle in radians (`[-PI, PI]`).
    pub phase_radians: f32,
    /// Quadrature phase error in radians (`0.0` = ideal 90° stereo).
    pub phase_error: f32,
    /// Left and right RMS levels in dBFS.
    pub level_db: [f32; 2],
    /// `true` if a capture discontinuity was reported since the previous block.
    pub discontinuity: bool,
    /// Total number of needle-drop relocks since `new` or `reset`.
    pub relocks: u64,
}

/// Pure-Rust, allocation-free Digital Vinyl System (DVS) timecode decoder.
pub struct DvsDecoder {
    sample_rate: u32,
    format: TimecodeFormat,
    config: DvsConfig,
    gain_linear: f32,
    dc: DcBlocker,
    riaa: RiaaEq,
    pll: QuadraturePll,
    bitstream: BitstreamDecoder,
    pending_discontinuity: bool,
    scope_counter: u32,
    scope_peak: f64,
    /// Per-frame envelope coefficients for the scope display, matched in time to 48 kHz.
    scope_attack: f64,
    scope_release: f64,
}

impl DvsDecoder {
    /// Creates a decoder with default [`DvsConfig`]. Call off the audio thread.
    pub fn new(sample_rate: u32, format: &TimecodeFormat, table: Arc<LfsrTable>) -> Self {
        Self::with_config(sample_rate, format, table, DvsConfig::default())
    }

    /// Creates a decoder with an explicit [`DvsConfig`]. Call off the audio thread.
    pub fn with_config(
        sample_rate: u32,
        format: &TimecodeFormat,
        table: Arc<LfsrTable>,
        config: DvsConfig,
    ) -> Self {
        let sample_rate = sample_rate.max(8_000);
        let scope_coeff = |base: f64| {
            if sample_rate == 48_000 {
                base
            } else {
                1.0 - (1.0 - base).powf(48_000.0 / f64::from(sample_rate))
            }
        };
        let mut decoder = Self {
            sample_rate,
            format: *format,
            config: DvsConfig::default(),
            gain_linear: 1.0,
            dc: DcBlocker::new(sample_rate),
            riaa: RiaaEq::new(sample_rate),
            pll: QuadraturePll::new(sample_rate, format.carrier_hz),
            bitstream: BitstreamDecoder::with_sample_rate(*format, table, sample_rate),
            pending_discontinuity: false,
            scope_counter: 0,
            scope_peak: 0.0,
            scope_attack: scope_coeff(0.02),
            scope_release: scope_coeff(0.0005),
        };
        decoder.set_config(config);
        decoder
    }

    /// Toggles software RIAA phono de-emphasis (`Line` vs `Riaa`).
    pub fn set_riaa(&mut self, eq: PhonoEq) {
        self.config.phono_eq = eq;
        self.riaa.set_mode(eq);
    }

    /// Updates runtime configuration. Allocation-free and safe to call on the audio thread.
    pub fn set_config(&mut self, config: DvsConfig) {
        let input_gain_db = if config.input_gain_db.is_finite() {
            config.input_gain_db.clamp(-24.0, 48.0)
        } else {
            0.0
        };
        let threshold_db = if config.threshold_db.is_finite() {
            config.threshold_db.clamp(-72.0, -12.0)
        } else {
            -42.0
        };
        let lead_in_seconds = if config.lead_in_seconds.is_finite() {
            config.lead_in_seconds.clamp(0.0, 120.0)
        } else {
            0.0
        };
        let lead_in_offset_secs = sanitize_lead_in_offset_secs(config.lead_in_offset_secs);

        self.config = DvsConfig {
            phono_eq: config.phono_eq,
            input_gain_db,
            threshold_db,
            swap_channels: config.swap_channels,
            lead_in_seconds,
            lead_in_offset_secs,
        };
        self.gain_linear = 10.0_f32.powf(input_gain_db / 20.0);
        self.riaa.set_mode(self.config.phono_eq);
        self.pll.set_threshold_db(threshold_db);
        // Set bitstream minimum carrier amplitude just below the PLL threshold so quiet 0-bits
        // remain decodable whenever the PLL gate is open.
        let min_amp = 10.0_f32.powf((threshold_db - 6.0) / 20.0);
        self.bitstream.set_min_amplitude(min_amp);
    }

    pub fn config(&self) -> DvsConfig {
        self.config
    }

    pub fn format(&self) -> TimecodeFormat {
        self.format
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Resets all DSP and bitstream state while preserving configuration.
    pub fn reset(&mut self) {
        self.dc.reset();
        self.riaa.reset();
        self.pll.reset();
        self.bitstream.reset();
        self.pending_discontinuity = false;
        self.scope_counter = 0;
        self.scope_peak = 0.0;
    }

    /// Records a capture ring overrun/underrun discontinuity before the next block.
    pub fn notify_discontinuity(&mut self) {
        self.pending_discontinuity = true;
        self.bitstream.notify_discontinuity();
    }

    /// Real-time safe stereo block processing (`[L0, R0, L1, R1, ...]`).
    pub fn process_stereo_block(&mut self, interleaved_stereo: &[f32]) -> DvsBlock {
        self.process_stereo_block_with_telemetry(interleaved_stereo, None, None)
    }

    /// Alias for [`Self::process_stereo_block`].
    pub fn process(&mut self, interleaved_stereo: &[f32]) -> DvsBlock {
        self.process_stereo_block(interleaved_stereo)
    }

    /// Real-time safe stereo block processing with optional telemetry publish and Lissajous scope
    /// ring emission. Never allocates, never blocks, and sanitizes all non-finite inputs.
    pub fn process_stereo_block_with_telemetry(
        &mut self,
        interleaved_stereo: &[f32],
        telemetry: Option<&DvsTelemetryBus>,
        mut scope: Option<&mut rtrb::Producer<[f32; 2]>>,
    ) -> DvsBlock {
        let discontinuity = std::mem::take(&mut self.pending_discontinuity);

        for frame in interleaved_stereo.as_chunks::<2>().0 {
            let (raw_l, raw_r) = if self.config.swap_channels {
                (frame[1], frame[0])
            } else {
                (frame[0], frame[1])
            };

            let (dc_l, dc_r) = self.dc.process(raw_l, raw_r);
            let (eq_l, eq_r) = self.riaa.process(dc_l, dc_r);
            let left = clamp_finite(eq_l * self.gain_linear);
            let right = clamp_finite(eq_r * self.gain_linear);

            let pll_out = self.pll.process_sample(left, right);
            let forward = pll_out.velocity >= 0.0;
            self.bitstream.process_carrier_sample(left, right, forward);

            // Track a smooth outer-ring peak envelope for normalised Lissajous scope display.
            let radius = f64::from(left).hypot(f64::from(right));
            let coeff = if radius > self.scope_peak {
                self.scope_attack
            } else {
                self.scope_release
            };
            self.scope_peak = flush(self.scope_peak + coeff * (radius - self.scope_peak));

            self.scope_counter = self.scope_counter.wrapping_add(1);
            if self.scope_counter.is_multiple_of(SCOPE_DECIMATION)
                && let Some(prod) = scope.as_deref_mut()
            {
                let scale = self.scope_peak.max(1.0e-4) as f32;
                let x = (left / scale).clamp(-2.0, 2.0);
                let y = (right / scale).clamp(-2.0, 2.0);
                let _ = prod.push([x, y]);
            }
        }

        let pll_out = self.pll.output();
        let raw_position_seconds = self.bitstream.position_seconds();
        let position_seconds = raw_position_seconds.map(|sec| {
            (sec - f64::from(self.config.lead_in_seconds)
                - f64::from(self.config.lead_in_offset_secs))
            .max(0.0)
        });
        let position_samples =
            position_seconds.map(|sec| (sec * f64::from(self.sample_rate)).round().max(0.0) as u64);

        let block = DvsBlock {
            velocity: pll_out.velocity,
            position_seconds,
            raw_position_seconds,
            position_samples,
            lock: self.bitstream.lock_state(),
            confidence: pll_out.confidence.clamp(0.0, 1.0),
            signal_quality: self.bitstream.signal_quality().clamp(0.0, 1.0),
            phase_radians: pll_out.phase_radians,
            phase_error: pll_out.phase_error,
            level_db: pll_out.level_db,
            discontinuity,
            relocks: self.bitstream.relocks(),
        };

        if let Some(bus) = telemetry {
            bus.publish(&block);
        }

        block
    }
}

#[inline]
fn clamp_finite(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-64.0, 64.0)
    } else {
        0.0
    }
}
