//! The size and time of everything a source consists of, to notice a change without reading it.

use super::model::ExchangeFormat;
use super::volume::{Volume, source_key, stored_volume};
use super::{pioneer, serato, sqlite, virtual_dj};
use crate::db::{LibraryDb, query};
use crate::track_meta::FileFingerprint;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// All files of a source taken together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct State {
    /// The sum.
    pub size: u64,
    /// The latest, in Unix milliseconds.
    pub modified: Option<u64>,
}

impl State {
    fn add(&mut self, metadata: &fs::Metadata) {
        let found = FileFingerprint::from_metadata(metadata);
        if metadata.is_file() {
            self.size = self.size.saturating_add(found.size);
        }
        self.modified = self.modified.max(found.modified_unix_ms);
    }
}

/// Looks at every file of a source and opens none. An error when the source itself is not there.
///
/// A folder of lists counts with its own time, which changes when a list is added, renamed or
/// deleted. A part that `stays_here` turns down is not touched, and the answer is an error.
pub(super) fn measure(
    format: ExchangeFormat,
    path: &Path,
    stays_here: &dyn Fn(&Path) -> bool,
) -> io::Result<State> {
    let elsewhere = || io::Error::from(io::ErrorKind::PermissionDenied);
    let main = fs::metadata(path)?;
    let mut state = State::default();
    let mut parts: Vec<PathBuf> = Vec::new();
    match format {
        ExchangeFormat::Serato if main.is_dir() => {
            parts.push(path.join("database V2"));
            let crates = path.join("Subcrates");
            if !stays_here(&crates) {
                return Err(elsewhere());
            }
            if let Ok((files, _)) = serato::files(&crates, "crate") {
                parts.extend(files.into_iter().map(|(_, file)| file));
            }
            parts.push(crates);
        }
        ExchangeFormat::SeratoSqlite | ExchangeFormat::EngineDj | ExchangeFormat::Mixxx => {
            state.add(&main);
            // Sidecars lie beside the real file, not beside a link to it.
            let real = fs::canonicalize(path)?;
            for suffix in sqlite::SIDECARS {
                let mut name = OsString::from(&real);
                name.push(suffix);
                // An empty one is what a clean close can leave, and `-shm` holds no data.
                let name = PathBuf::from(name);
                if suffix == "-shm" {
                    continue;
                }
                if !stays_here(&name) {
                    return Err(elsewhere());
                }
                if fs::metadata(&name).is_ok_and(|found| found.len() > 0) {
                    parts.push(name);
                }
            }
        }
        ExchangeFormat::VirtualDj => {
            state.add(&main);
            parts = virtual_dj::list_parts(path, stays_here).ok_or_else(elsewhere)?;
        }
        ExchangeFormat::PioneerUsb => {
            state.add(&main);
            let analysis = path.parent().and_then(Path::parent);
            if analysis.is_some_and(|pioneer| !stays_here(&pioneer.join("USBANLZ"))) {
                return Err(elsewhere());
            }
            for file in pioneer::analysis_files(path) {
                state.add(&file);
            }
        }
        _ => state.add(&main),
    }
    for part in parts {
        if !stays_here(&part) {
            return Err(elsewhere());
        }
        if let Ok(found) = fs::metadata(part) {
            state.add(&found);
        }
    }
    Ok(state)
}

/// Whether a source that was imported earlier has changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceStatus {
    Unchanged,
    /// Another import would find something new.
    Updated,
    /// It is gone or its drive is not connected. This says nothing about what was in it, so it is
    /// never a reason to remove anything.
    NotFound,
    /// It is on a network, which is never contacted without the user, it may not be read, or its
    /// drive did not answer in time.
    NotChecked,
}

/// A source as the last import left it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedSource {
    pub format: ExchangeFormat,
    pub path: PathBuf,
    /// Unix milliseconds.
    pub imported_unix_ms: Option<u64>,
    /// Whether the last import was a Mirror.
    pub mirrored: bool,
    /// See [`super::SourceInfo::volume`].
    pub volume: Option<Volume>,
    pub(super) state: State,
}

impl RecordedSource {
    /// Its drive has another letter now.
    pub(super) fn move_to(&mut self, path: PathBuf) {
        if let Some(volume) = self.volume.take() {
            self.volume = stored_volume(&source_key(&self.path, Some(&volume)), &path);
        }
        self.path = path;
    }

    /// Looks at the drive. [`super::detect::check_sources`] does this with a time limit and stays
    /// off the network.
    pub(super) fn status(&self, stays_here: &dyn Fn(&Path) -> bool) -> SourceStatus {
        match measure(self.format, &self.path, stays_here) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => SourceStatus::NotFound,
            Err(_) => SourceStatus::NotChecked,
            Ok(state) if state == self.state => SourceStatus::Unchanged,
            Ok(_) => SourceStatus::Updated,
        }
    }
}

/// Every source that something was imported from. Reads the library only.
pub fn recorded_sources(db: &LibraryDb) -> Result<Vec<RecordedSource>, String> {
    let unsigned = |value: Option<i64>| value.and_then(|value| u64::try_from(value).ok());
    let rows = query(
        &db.conn,
        "SELECT format, source_path, last_mtime, last_size, last_sync_at, mode, source_path_key
         FROM import_sources
         ORDER BY last_sync_at DESC, id DESC",
        |row| {
            let path = PathBuf::from(row.get::<_, String>(1)?);
            Ok((
                row.get::<_, String>(0)?,
                RecordedSource {
                    format: ExchangeFormat::Slktr,
                    volume: stored_volume(&row.get::<_, String>(6)?, &path),
                    path,
                    state: State {
                        modified: unsigned(row.get(2)?),
                        size: unsigned(row.get(3)?).unwrap_or_default(),
                    },
                    imported_unix_ms: unsigned(row.get(4)?),
                    mirrored: row.get::<_, String>(5)? == "mirror",
                },
            ))
        },
    )?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, source)| {
            // A format that only a newer SLKTR knows.
            let format = ExchangeFormat::from_id(&id)?;
            Some(RecordedSource { format, ..source })
        })
        .collect())
}
