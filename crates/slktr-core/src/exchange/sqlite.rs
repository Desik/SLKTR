//! Databases of other programs, read from a private copy.
//!
//! Nothing is ever written to the original or its folder: even a read-only connection can create
//! files beside it, so only a copy is opened. A database that a program has open is refused.

use super::location::to_uri;
use super::warning::{WarningKind, Warnings};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, Row};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Far above a library of 500 000 tracks.
const MAX_FILE: u64 = 4_000_000_000;
const MAX_TEXT: usize = 64 * 1024;
const CHUNK: usize = 1024 * 1024;

pub(super) const CANCELLED: &str = "The import was cancelled.";
/// What can lie beside a database: changes that the main file lacks, and a sign that a program has
/// it open.
pub(super) const SIDECARS: [&str; 3] = ["-wal", "-journal", "-shm"];

/// The program that a database belongs to, for messages.
#[derive(Clone, Copy)]
pub(super) struct Vendor(pub &'static str);

/// An open private copy.
pub(super) struct PrivateCopy {
    // Dropped in this order: the folder can only go once the file is closed.
    pub connection: Connection,
    _folder: PrivateFolder,
}

impl Vendor {
    fn in_use(self) -> String {
        format!(
            "{0} is using this database, or did not close cleanly. Close {0} and try again. After \
             a crash, open {0} once and close it.",
            self.0
        )
    }

    fn open_error(self, error: io::Error) -> String {
        format!("Could not open the {} database: {error}", self.0)
    }

    pub(super) fn sql_error(self, error: rusqlite::Error) -> String {
        format!(
            "Could not read the {} database, it may be damaged: {error}",
            self.0
        )
    }

    /// Copies the database at `path` into `temp` and opens the copy.
    pub(super) fn open(
        self,
        path: &Path,
        temp: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PrivateCopy, String> {
        // Sidecars lie beside the real file, not beside a link to it.
        let real = fs::canonicalize(path).map_err(|error| self.open_error(error))?;
        let folder = PrivateFolder::new(temp)?;
        let copy = folder.0.join("copy.sqlite");
        self.stable_copy(&real, &copy, cancelled)?;
        // `immutable` keeps SQLite from making files or looking for a WAL: the copy is all there
        // is.
        let uri = to_uri(&copy).ok_or("The temporary folder has no usable path.")?;
        let connection = Connection::open_with_flags(
            format!("{uri}?immutable=1"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|error| self.sql_error(error))?;
        // The file is from elsewhere. Its schema must not run code of its own.
        connection
            .execute_batch("PRAGMA trusted_schema = OFF; PRAGMA cell_size_check = ON; BEGIN;")
            .map_err(|error| self.sql_error(error))?;
        Ok(PrivateCopy {
            connection,
            _folder: folder,
        })
    }

    fn check_closed(self, path: &Path) -> Result<(), String> {
        for (suffix, may_be_empty) in SIDECARS.map(|suffix| (suffix, suffix != "-shm")) {
            let mut name = OsString::from(path);
            name.push(suffix);
            match fs::symlink_metadata(PathBuf::from(name)) {
                Ok(found) if may_be_empty && found.is_file() && found.len() == 0 => {}
                Ok(_) => return Err(self.in_use()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(self.open_error(error)),
            }
        }
        Ok(())
    }

    /// Size and time of the source.
    fn state(self, path: &Path) -> Result<(u64, Option<std::time::SystemTime>), String> {
        let found = fs::metadata(path).map_err(|error| self.open_error(error))?;
        if !found.is_file() {
            return Err(format!("This is not a database file of {}.", self.0));
        }
        Ok((found.len(), found.modified().ok()))
    }

    /// Copies the database, and proves that nothing changed it meanwhile.
    fn stable_copy(
        self,
        source: &Path,
        copy: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        self.check_closed(source)?;
        let before = self.state(source)?;
        if before.0 > MAX_FILE {
            return Err(format!(
                "Could not open the {} database: the file is too large.",
                self.0
            ));
        }
        let copy_error =
            |error: io::Error| format!("Could not copy the {} database: {error}", self.0);
        let changed = || {
            format!(
                "The {0} database changed while it was read. Close {0} and try again.",
                self.0
            )
        };

        let mut header = [0u8; 100];
        File::open(source)
            .map_err(|error| self.open_error(error))?
            .read_exact(&mut header)
            .map_err(|_| format!("This is not a {} database, or it is cut off.", self.0))?;
        self.check_header(&header, before.0)?;

        let mut from = File::open(source).map_err(|error| self.open_error(error))?;
        let mut to = File::create_new(copy).map_err(copy_error)?;
        let mut buffer = vec![0; CHUNK];
        let mut size = 0u64;
        loop {
            if cancelled() {
                return Err(CANCELLED.into());
            }
            let count = from
                .read(&mut buffer)
                .map_err(|error| self.open_error(error))?;
            if count == 0 {
                break;
            }
            size += count as u64;
            if size > before.0 {
                return Err(changed());
            }
            to.write_all(&buffer[..count]).map_err(copy_error)?;
        }
        drop(to);
        if size != before.0 || self.state(source)? != before {
            return Err(changed());
        }

        let mut again = File::open(source).map_err(|error| self.open_error(error))?;
        let mut copied = File::open(copy).map_err(copy_error)?;
        let mut other = vec![0; CHUNK];
        let mut left = size;
        while left > 0 {
            if cancelled() {
                return Err(CANCELLED.into());
            }
            let count = left.min(CHUNK as u64) as usize;
            again
                .read_exact(&mut buffer[..count])
                .map_err(|_| changed())?;
            copied.read_exact(&mut other[..count]).map_err(copy_error)?;
            if buffer[..count] != other[..count] {
                return Err(changed());
            }
            left -= count as u64;
        }
        if again
            .read(&mut buffer)
            .map_err(|error| self.open_error(error))?
            != 0
            || self.state(source)? != before
        {
            return Err(changed());
        }
        self.check_closed(source)
    }

    /// SQLite can read past the end of a cut-off file as if it were empty, so compare the size that
    /// the header states.
    fn check_header(self, header: &[u8; 100], size: u64) -> Result<(), String> {
        if !header.starts_with(b"SQLite format 3\0") {
            return Err(format!("This is not a {} database.", self.0));
        }
        let number =
            |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap_or_default());
        let page = match u16::from_be_bytes([header[16], header[17]]) {
            1 => 65_536,
            page => u64::from(page),
        };
        // The page count only counts when the last writer kept it up to date.
        let pages = if number(24) == number(92) {
            u64::from(number(28))
        } else {
            0
        };
        if page == 0 || !size.is_multiple_of(page) || size < page * pages {
            return Err(format!("This {} database is cut off or damaged.", self.0));
        }
        Ok(())
    }

    /// Checks that these are plain tables with these columns. A view or a virtual table under such a
    /// name could do anything.
    pub(super) fn check_schema(
        self,
        connection: &Connection,
        schema: &[(&str, &[&str])],
        choose: &str,
    ) -> Result<(), String> {
        for (table, columns) in schema {
            let plain: i64 = connection
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1 \
                 AND sql NOT LIKE 'CREATE VIRTUAL%'",
                    [table],
                    |row| row.get(0),
                )
                .map_err(|error| self.sql_error(error))?;
            if plain != 1 {
                return Err(format!(
                    "This is not a {} library that SLKTR knows: the table {table} is missing. {choose}",
                    self.0
                ));
            }
            let mut statement = connection
                .prepare("SELECT name FROM pragma_table_info(?1)")
                .map_err(|error| self.sql_error(error))?;
            let found = statement
                .query_map([table], |row| row.get::<_, String>(0))
                .map_err(|error| self.sql_error(error))?
                .collect::<Result<HashSet<_>, _>>()
                .map_err(|error| self.sql_error(error))?;
            if let Some(column) = columns.iter().find(|column| !found.contains(**column)) {
                return Err(format!(
                    "This is not a {} library that SLKTR knows: the column {table}.{column} is missing.",
                    self.0
                ));
            }
        }
        Ok(())
    }
}

/// A folder that only this user can read, removed with everything in it.
struct PrivateFolder(PathBuf);

impl PrivateFolder {
    fn new(parent: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let failed = |error: io::Error| format!("Could not make a temporary folder: {error}");
        let parent = std::path::absolute(parent).map_err(failed)?;
        let time = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |since| since.as_nanos());
        loop {
            let path = parent.join(format!(
                "slktr-import-{}-{}-{time}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            // Only Unix changes the builder.
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(failed(error)),
            }
        }
    }
}

impl Drop for PrivateFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One row's columns. A value of the wrong kind or size counts as damaged.
pub(super) struct Columns<'a, 'row> {
    pub row: &'a Row<'row>,
    pub warnings: &'a mut Warnings,
    pub vendor: Vendor,
}

impl Columns<'_, '_> {
    pub(super) fn value(&self, index: usize) -> Result<Value, String> {
        use rusqlite::types::ValueRef;
        Ok(
            match self
                .row
                .get_ref(index)
                .map_err(|error| self.vendor.sql_error(error))?
            {
                ValueRef::Integer(number) => Value::Integer(number),
                ValueRef::Real(number) => Value::Real(number),
                ValueRef::Text(bytes) if bytes.len() <= MAX_TEXT => {
                    match std::str::from_utf8(bytes) {
                        Ok(text) => Value::Text(text.to_owned()),
                        Err(_) => Value::Blob(Vec::new()),
                    }
                }
                ValueRef::Null => Value::Null,
                // Too long, not Unicode, or bytes where none belong.
                ValueRef::Text(_) | ValueRef::Blob(_) => Value::Blob(Vec::new()),
            },
        )
    }

    pub(super) fn integer(&self, index: usize) -> Result<Option<i64>, String> {
        Ok(match self.value(index)? {
            Value::Integer(number) => Some(number),
            _ => None,
        })
    }

    pub(super) fn number(&self, index: usize) -> Result<Option<f64>, String> {
        Ok(match self.value(index)? {
            Value::Integer(number) => Some(number as f64),
            Value::Real(number) => Some(number),
            _ => None,
        })
    }

    /// `None` for no text. Damaged text also adds a warning.
    pub(super) fn text(&mut self, index: usize) -> Result<Option<String>, String> {
        Ok(match self.value(index)? {
            Value::Text(text) => Some(text).filter(|text| !text.is_empty()),
            Value::Blob(_) => {
                self.warnings.add(WarningKind::DamagedText, "");
                None
            }
            _ => None,
        })
    }
}
