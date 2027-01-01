//! Library operations shared by the command line and MCP front ends.
//!
//! Each function opens nothing itself except where noted, prints nothing, and returns a report from
//! [`report`]. Progress goes to a caller-supplied `note`. Telling a running app about a change is
//! the front end's job: every writing operation says whether anything changed.

pub mod analyze;
pub mod care;
pub mod catalog;
pub mod crates;
pub mod report;
pub mod scan;
pub mod search;
pub mod tag;
pub mod transfer;
pub mod usb;

use crate::db::{LibraryDb, LibrarySnapshot};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpError {
    /// The request itself makes no sense, e.g. an unknown key notation.
    Invalid(String),
    /// Database, file or lookup failure.
    Failed(String),
}

pub type OpResult<T> = Result<T, OpError>;

impl OpError {
    pub fn message(&self) -> &str {
        match self {
            Self::Invalid(message) | Self::Failed(message) => message,
        }
    }
}

impl From<String> for OpError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

/// Opens a database that must already exist, so a mistyped path never creates an empty one. Only
/// [`scan::run`] creates databases.
pub fn open_existing(path: &Path) -> OpResult<(LibraryDb, LibrarySnapshot)> {
    if !path.is_file() {
        return Err(OpError::Failed(format!(
            "no library database at {}; scanning a folder creates one",
            path.display()
        )));
    }
    let db = LibraryDb::open(path)?;
    let snapshot = db.load()?;
    Ok((db, snapshot))
}

/// The folder of a library that backups can be made of.
fn config_dir(db: &Path) -> OpResult<&Path> {
    if !db.is_file() {
        return Err(OpError::Failed(format!(
            "no library database at {}",
            db.display()
        )));
    }
    db.parent()
        .filter(|parent| {
            let named = db.file_name().is_some_and(|name| name == "library.db");
            named && !parent.as_os_str().is_empty()
        })
        .ok_or_else(|| OpError::Failed("the database must be a file named library.db".into()))
}

/// SLKTR's setting for the number of automatic backups to keep. The usual one if it is not known.
fn backups_to_keep(config_dir: &Path) -> u32 {
    let settings = std::fs::read(config_dir.join("settings.json")).unwrap_or_default();
    serde_json::from_slice::<serde_json::Value>(&settings)
        .ok()
        .and_then(|settings| settings["automatic_backups"].as_u64())
        .and_then(|keep| u32::try_from(keep).ok())
        .unwrap_or(10)
}

/// Some changes need SLKTR closed: it would keep working with what was removed, and only SLKTR
/// knows which files are on a deck. `app_open` is what the front end found out through IPC. An app
/// that does not answer there still has its library open.
///
/// Call this before opening the library, which would count too.
fn needs_app_closed(db: &Path, app_open: bool, what: &str) -> OpResult<()> {
    if app_open || LibraryDb::is_open_elsewhere(db)? {
        return Err(OpError::Failed(format!(
            "close SLKTR first: {what} is not possible while it has the library open"
        )));
    }
    Ok(())
}
