//! What library commands report. The field names are the `--json` format.

use serde::Serialize;

/// Unknown values are `null`, never omitted.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrackInfo {
    /// Identifies the track in every command.
    pub path_key: String,
    pub path: String,
    pub title: String,
    pub artist: Option<String>,
    pub duration_seconds: Option<f64>,
    /// After the user's half/double correction.
    pub bpm: Option<f64>,
    /// Standard notation, e.g. `Am`.
    pub key: Option<String>,
    pub camelot: Option<String>,
    pub genre: Option<String>,
    pub riddim: Option<String>,
    pub tags: Vec<String>,
}

/// Whether the running app picked up a library change.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Reload {
    /// False when SLKTR is not running, `--no-reload` was given, nothing changed or it failed.
    pub reloaded: bool,
    /// Only for failures other than SLKTR not running. The library change itself is saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reload_error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ScanReport {
    /// Supported audio files found.
    pub found: usize,
    /// Of those, new to the library.
    pub added: usize,
    /// Files and folders that could not be read.
    pub skipped: usize,
    /// A folder was too large or too deep to scan completely.
    pub truncated: bool,
    #[serde(flatten)]
    pub reload: Reload,
}

#[derive(Debug, Serialize)]
pub struct AnalyzeFailure {
    pub path: String,
    pub error: String,
}

#[derive(Debug, Serialize)]
pub struct AnalyzeReport {
    /// In the order they were selected.
    pub analyzed: Vec<TrackInfo>,
    pub failed: Vec<AnalyzeFailure>,
    /// Selected tracks left out by `--limit`.
    pub remaining: usize,
    #[serde(flatten)]
    pub reload: Reload,
}

#[derive(Debug, Serialize)]
pub struct SearchReport {
    /// All matches, before `--limit`.
    pub total: usize,
    pub tracks: Vec<TrackInfo>,
}

#[derive(Debug, Serialize)]
pub struct TagReport {
    pub track: TrackInfo,
    pub changed: bool,
    #[serde(flatten)]
    pub reload: Reload,
}

#[derive(Debug, Serialize)]
pub struct CrateSummary {
    /// Position in the list, starting at 1.
    pub number: usize,
    pub name: String,
    pub tracks: usize,
}

#[derive(Debug, Serialize)]
pub struct CrateList {
    pub crates: Vec<CrateSummary>,
}

#[derive(Debug, Serialize)]
pub struct CrateReport {
    pub name: String,
    pub tracks: Vec<TrackInfo>,
}

#[derive(Debug, Serialize)]
pub struct SmartCrateSummary {
    pub id: String,
    pub name: String,
    pub match_mode: slktr_core::smart_crate::MatchMode,
    pub rules: Vec<slktr_core::smart_crate::SmartCrateRule>,
    /// Matching tracks.
    pub tracks: usize,
}

#[derive(Debug, Serialize)]
pub struct SmartCrateList {
    pub smart_crates: Vec<SmartCrateSummary>,
}

#[derive(Debug, Serialize)]
pub struct SmartCrateReport {
    pub id: String,
    pub name: String,
    /// All matches, before `--limit`.
    pub total: usize,
    pub tracks: Vec<TrackInfo>,
}
