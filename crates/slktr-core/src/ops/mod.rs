//! Library operations shared by the command line and MCP front ends.
//!
//! Each function opens nothing itself except where noted, prints nothing, and returns a report from
//! [`report`]. Progress goes to a caller-supplied `note`. Telling a running app about a change is
//! the front end's job: every writing operation says whether anything changed.

pub mod analyze;
pub mod catalog;
pub mod crates;
pub mod report;
pub mod scan;
pub mod search;
pub mod tag;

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
