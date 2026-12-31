//! Exchanging libraries with other DJ programs.
//!
//! Every format is read into one [`LibraryExchange`] and written from one, so formats never deal
//! with each other or with the database. What SLKTR or a format cannot hold becomes a
//! [`Warning`], never a silent loss.
//!
//! An import has three steps. The `read` function of a format reads the source,
//! [`preview_import`] tells what would happen, and [`import_with_backup`] does it. Nothing is
//! written before the third step, and a failure there changes nothing. An export goes from
//! [`export_library`] to the `write` function of a format. [`serato_sqlite`] has none.
//!
//! Serato keeps cues and loops in the audio files. [`crate::serato_tags::add_file_marks`] adds
//! them to an exchange before the preview.
//!
//! All of this reads drives. Call it from a worker, never while drawing or on the audio thread.

mod apply;
mod details;
mod file;
mod legacy;
mod library;
mod location;
pub mod m3u8;
mod model;
mod plan;
pub mod rekordbox;
pub mod serato;
pub mod serato_sqlite;
#[cfg(test)]
mod tests;
pub mod traktor;
mod warning;
mod xml;

pub use apply::{apply_import, import_with_backup};
pub use details::Field;
pub(crate) use file::replace_checked;
pub(crate) use legacy::imported_crate;
pub use library::{ExportSelection, export_library};
pub(crate) use location::network_host;
pub use location::{LocationError, parse_location};
pub use model::{
    CueKind, ExchangeCue, ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange,
    SavedLoop, SavedLoops, SourceInfo, TempoMarker, grid_from_markers, markers_from_grid,
};
pub use plan::{
    ImportMode, ImportOptions, ImportPreview, ImportSummary, KeepReason, RemovalBlock, TrackAction,
    TrackChange, preview_import,
};
pub use warning::{Warning, WarningKind, Warnings};

use crate::track_meta::FileFingerprint;
use std::path::{Path, PathBuf};

/// What an export wrote and what it had to leave out.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportReport {
    pub path: PathBuf,
    pub tracks: usize,
    pub playlists: usize,
    pub warnings: Warnings,
}

fn source_info(path: &Path) -> SourceInfo {
    // One file must be one source, however the user got to it.
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let fingerprint = FileFingerprint::from_path(&path).unwrap_or_default();
    SourceInfo {
        path,
        modified_unix_ms: fingerprint.modified_unix_ms,
        size: Some(fingerprint.size),
        vendor: None,
        vendor_version: None,
    }
}
