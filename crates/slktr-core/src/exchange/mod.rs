//! Exchanging libraries with other DJ programs.
//!
//! Every format is read into one [`LibraryExchange`] and written from one, so formats never deal
//! with each other or with the database. What SLKTR or a format cannot hold becomes a
//! [`Warning`], never a silent loss.
//!
//! An import has three steps. [`read_for_import`] reads the source,
//! [`preview_import`] tells what would happen, and [`import_with_backup`] does it. Nothing is
//! written before the third step, and a failure there changes nothing. [`recognize`] tells the format
//! of a file or folder that the user chose.
//!
//! An export goes from [`export_library`] through [`plan_export`], which writes nothing, to
//! [`run_export`]. [`serato_sqlite`], [`engine_dj`], [`virtual_dj`], [`apple_music`], [`mixxx`] and
//! [`pioneer`] have none.
//! [`plan_marks`] and [`write_file_marks`] put cues into the music files, for Serato.
//!
//! [`detect`] looks where the libraries of other programs usually are, and
//! [`recorded_sources`] tells which imported ones have changed since.
//!
//! Serato keeps cues and loops in the audio files. [`read_for_import`] adds them to the exchange.
//!
//! All of this reads drives. Call it from a worker, never while drawing or on the audio thread.

pub mod apple_music;
mod apply;
mod details;
pub mod detect;
pub mod engine_dj;
pub(crate) mod engine_dj_write;
mod export;
mod file;
mod file_marks;
mod legacy;
mod library;
mod location;
pub mod m3u8;
pub mod mixxx;
mod model;
mod moves;
pub mod pioneer;
mod plan;
mod recognize;
pub mod rekordbox;
pub mod serato;
pub mod serato_sqlite;
mod sqlite;
mod state;
#[cfg(test)]
mod tests;
pub mod traktor;
pub mod virtual_dj;
mod volume;
mod warning;
mod xml;

pub use apply::{apply_import, import_with_backup};
pub use details::Field;
pub(crate) use detect::{mounts_in, output};
pub use export::{ExportPlan, ExportTarget, plan_export, run_export};
pub(crate) use export::{Lists, crates_for_drive, playlists_for_drive};
pub(crate) use file::replace_checked;
pub use file_marks::{MarkJob, MarkOutcome, MarkPlan, MarkResult, plan_marks, write_file_marks};
pub(crate) use legacy::imported_crate;
pub use library::{ExportSelection, export_library};
pub(crate) use location::network_host;
pub use location::{LocationError, parse_location};
pub use model::{
    Blocked, CueKind, ExchangeCue, ExchangeFormat, ExchangePlaylist, ExchangeTrack,
    LibraryExchange, PlayHistory, SavedLoop, SavedLoops, SourceInfo, TempoMarker,
    grid_from_markers, markers_from_grid,
};
pub(crate) use plan::collect_keys;
pub use plan::{
    ImportMode, ImportOptions, ImportPreview, ImportSummary, KeepReason, RemovalBlock, TrackAction,
    TrackChange, library_hosts, preview_import,
};
pub use recognize::recognize;
pub use state::{RecordedSource, SourceStatus, recorded_sources};
pub(crate) use volume::{Drive, drive_at};
pub use volume::{Volume, source_key};
pub use warning::{Warning, WarningKind, Warnings};

use std::path::{Path, PathBuf};

/// What an export wrote and what it had to leave out.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportReport {
    pub path: PathBuf,
    pub tracks: usize,
    pub playlists: usize,
    pub warnings: Warnings,
    /// Where the Serato crates are that this export replaced.
    pub copies: Option<PathBuf>,
}

/// Reads any source. `path` is what the format's own `read` takes. A `.crate` file is a Serato
/// source too.
pub fn read_source(
    format: ExchangeFormat,
    path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<LibraryExchange, String> {
    match format {
        ExchangeFormat::Slktr => Err("SLKTR's own library is not an import source.".into()),
        ExchangeFormat::M3u8 => m3u8::read(path),
        ExchangeFormat::Rekordbox => rekordbox::read(path),
        ExchangeFormat::Serato if path.is_file() => serato::read_crate(path),
        ExchangeFormat::Serato => serato::read(path),
        ExchangeFormat::SeratoSqlite => serato_sqlite::read(path, cancelled),
        ExchangeFormat::Traktor => traktor::read(path),
        ExchangeFormat::EngineDj => engine_dj::read(path, cancelled),
        ExchangeFormat::VirtualDj => virtual_dj::read(path, cancelled),
        ExchangeFormat::AppleMusic => apple_music::read(path, cancelled),
        ExchangeFormat::Mixxx => mixxx::read(path, cancelled),
        ExchangeFormat::PioneerUsb => pioneer::read(path, cancelled),
    }
}

/// Reads a source with everything an import needs: for Serato also the cues in the music files.
/// `trusted_hosts` has the network computers whose files may be opened, see [`library_hosts`].
/// `files` hears how many music files are going to be read. From then on, `cancelled` is asked once
/// for each of them.
pub fn read_for_import(
    format: ExchangeFormat,
    path: &Path,
    trusted_hosts: &[String],
    files: &dyn Fn(usize),
    cancelled: &dyn Fn() -> bool,
) -> Result<LibraryExchange, String> {
    let mut exchange = read_source(format, path, cancelled)?;
    files(crate::serato_tags::unread_files(&exchange));
    let mut hosts = trusted_hosts.to_vec();
    // The user chose the source itself.
    hosts.extend(network_host(path));
    crate::serato_tags::add_file_marks(&mut exchange, &hosts, cancelled)?;
    Ok(exchange)
}

/// Call this before reading, so that a later change is never taken for one that was read.
fn source_info(format: ExchangeFormat, path: &Path) -> SourceInfo {
    // One file must be one source, however the user got to it.
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let state = state::measure(format, &path, &|_| true).ok();
    SourceInfo {
        path,
        modified_unix_ms: state.and_then(|state| state.modified),
        size: state.map(|state| state.size),
        vendor: None,
        vendor_version: None,
        volume: None,
    }
}

/// Refuses a read during which another program wrote to the source: it could hold parts of both.
fn check_unchanged(exchange: &LibraryExchange) -> Result<(), String> {
    let source = &exchange.source;
    let now = state::measure(exchange.format, &source.path, &|_| true).ok();
    if now.map(|now| (Some(now.size), now.modified)) == Some((source.size, source.modified_unix_ms))
    {
        Ok(())
    } else {
        Err(
            "The library changed while it was read. Close the program it belongs to and try again."
                .into(),
        )
    }
}
