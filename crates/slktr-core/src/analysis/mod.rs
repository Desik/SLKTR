//! Track tag reading and background audio analysis.
//!
//! Phase 1 fills this module with `tags` (lofty tag/Serato frame parsing) and `worker`
//! (tag-first background analysis with stratum-dsp). The Rune UI never links this module
//! directly: `State` submits work and polls results.
//!
//! Both entry points are safe to call off the audio thread. [`read_tags`] is synchronous and
//! runs at scan/import/load boundaries; [`AnalysisWorker`] owns one background thread and a
//! bounded job queue so decoding and DSP never block the UI.

pub mod tags;
pub mod worker;

pub use worker::{AnalysisRequest, AnalysisWorker};
