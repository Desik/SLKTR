//! `master.sqlite`, the library of Serato DJ Pro 4 and 5. Read only.
//!
//! Serato does not publish the format. The tables and columns are those that other people have
//! seen in schema versions 202 and 203. Nothing is ever written to the database or its folder:
//! even a read-only connection to the original can create files beside it, so only a private copy
//! is opened. Cues and grids are in the audio files, which are not opened here.

use super::location::parse_location;
use super::location::to_uri;
use super::model::{ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange};
use super::source_info;
use super::warning::{WarningKind, Warnings};
use crate::track_meta::{MusicalKey, is_valid_bpm};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, Row};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Far above a library of 500 000 tracks.
const MAX_FILE: u64 = 4_000_000_000;
const MAX_TRACKS: usize = 2_000_000;
const MAX_ENTRIES: usize = 10_000_000;
const MAX_CONTAINERS: usize = 200_000;
const MAX_LOCATIONS: usize = 10_000;
const MAX_TEXT: usize = 64 * 1024;
const MAX_FOLDER_DEPTH: usize = 64;
const CHUNK: usize = 1024 * 1024;

/// Every table and column this reader uses.
const SCHEMA: [(&str, &[&str]); 9] = [
    ("space", &["id", "name"]),
    (
        "container",
        &["id", "parent_id", "name", "type", "list_order", "space_id"],
    ),
    ("smart_crate_rules", &["container_id"]),
    ("location", &["id"]),
    ("connection", &["location_id", "database_uri"]),
    ("location_container", &["id", "container_id"]),
    (
        "container_asset",
        &["id", "asset_id", "location_container_id", "list_order"],
    ),
    ("space_asset", &["asset_id", "space_id"]),
    (
        "asset",
        &[
            "id",
            "location_id",
            "portable_id",
            "name",
            "artist",
            "album",
            "genre",
            "comments",
            "key",
            "bpm",
            "length_ms",
            "length_sec",
            "rating",
            "color",
            "composer",
            "grouping",
            "remixer",
            "label",
            "year",
            "track_number",
        ],
    ),
];

/// Columns that SLKTR has no field for, in the order of the last columns of the asset query.
const NO_FIELD: [&str; 6] = [
    "composer",
    "grouping",
    "remixer",
    "label",
    "year",
    "track_number",
];

const CANCELLED: &str = "The import was cancelled.";
const IN_USE: &str = "Serato is using this database, or did not close cleanly. Close Serato and \
                      try again. After a crash, open Serato once and close it.";

/// Reads a `master.sqlite`. Missing files stay in it. This does not look for the files.
///
/// Any damage that SQLite notices is an error, never a part of the library.
pub fn read(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<LibraryExchange, String> {
    read_in(path, &std::env::temp_dir(), cancelled)
}

/// [`read`] with its private copy inside `temp`.
pub(super) fn read_in(
    path: &Path,
    temp: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<LibraryExchange, String> {
    let mut exchange = LibraryExchange::new(ExchangeFormat::SeratoSqlite, "Serato Library");
    exchange.source = source_info(path);
    // Sidecars lie beside the real file, not beside a link to it.
    let real = fs::canonicalize(path).map_err(open_error)?;
    let boot = boot_root(&exchange.source.path);
    // Declared before the connection, so that it is removed after the connection is closed.
    let folder = PrivateFolder::new(temp)?;
    let copy = folder.0.join("master.sqlite");
    stable_copy(&real, &copy, cancelled)?;

    // `immutable` keeps SQLite from making files or looking for a WAL: the copy is all there is.
    let uri = to_uri(&copy).ok_or("The temporary folder has no usable path.")?;
    let connection = Connection::open_with_flags(
        format!("{uri}?immutable=1"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(sql_error)?;
    // The file is from elsewhere. Its schema must not run code of its own.
    connection
        .execute_batch("PRAGMA trusted_schema = OFF; PRAGMA cell_size_check = ON; BEGIN;")
        .map_err(sql_error)?;

    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(sql_error)?;
    let program = match version {
        202 => "4",
        203 => "5",
        _ => {
            return Err(format!(
                "This database has version {version}. SLKTR reads version 202 (Serato DJ 4) and \
                 203 (Serato DJ 5) only."
            ));
        }
    };
    exchange.source.vendor = Some("Serato DJ".into());
    exchange.source.vendor_version = Some(program.into());
    check_schema(&connection)?;

    let mut reader = Reader {
        connection: &connection,
        cancelled,
        exchange,
        damaged: false,
    };
    reader.library(&boot)?;
    let Reader {
        mut exchange,
        damaged,
        ..
    } = reader;
    exchange.complete = !damaged
        && [
            WarningKind::UnsupportedLocation,
            WarningKind::UnknownPlaylistTrack,
            WarningKind::DamagedRecord,
            WarningKind::DamagedText,
        ]
        .iter()
        .all(|kind| exchange.warnings.count(*kind) == 0);
    Ok(exchange)
}

fn open_error(error: io::Error) -> String {
    format!("Could not open the Serato database: {error}")
}

fn sql_error(error: rusqlite::Error) -> String {
    format!("Could not read the Serato database, it may be damaged: {error}")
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
                "slktr-serato-{}-{}-{time}",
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

/// A `-wal` or `-journal` holds changes that the main file lacks, and `-shm` says that a program
/// has the database open.
fn check_closed(path: &Path) -> Result<(), String> {
    for (suffix, may_be_empty) in [("-wal", true), ("-journal", true), ("-shm", false)] {
        let mut name = OsString::from(path);
        name.push(suffix);
        match fs::symlink_metadata(PathBuf::from(name)) {
            Ok(found) if may_be_empty && found.is_file() && found.len() == 0 => {}
            Ok(_) => return Err(IN_USE.into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(open_error(error)),
        }
    }
    Ok(())
}

/// Size and time of the source.
fn state(path: &Path) -> Result<(u64, Option<std::time::SystemTime>), String> {
    let found = fs::metadata(path).map_err(open_error)?;
    if !found.is_file() {
        return Err("This is not a Serato database file.".into());
    }
    Ok((found.len(), found.modified().ok()))
}

/// Copies the database, and proves that nothing changed it meanwhile.
fn stable_copy(source: &Path, copy: &Path, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    check_closed(source)?;
    let before = state(source)?;
    if before.0 > MAX_FILE {
        return Err("Could not open the Serato database: the file is too large.".into());
    }
    let copy_error = |error: io::Error| format!("Could not copy the Serato database: {error}");
    let changed = || "The Serato database changed while it was read. Close Serato and try again.";

    let mut header = [0u8; 100];
    File::open(source)
        .map_err(open_error)?
        .read_exact(&mut header)
        .map_err(|_| "This is not a Serato database, or it is cut off.")?;
    check_header(&header, before.0)?;

    let mut from = File::open(source).map_err(open_error)?;
    let mut to = File::create_new(copy).map_err(copy_error)?;
    let mut buffer = vec![0; CHUNK];
    let mut size = 0u64;
    loop {
        if cancelled() {
            return Err(CANCELLED.into());
        }
        let count = from.read(&mut buffer).map_err(open_error)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        if size > before.0 {
            return Err(changed().into());
        }
        to.write_all(&buffer[..count]).map_err(copy_error)?;
    }
    drop(to);
    if size != before.0 || state(source)? != before {
        return Err(changed().into());
    }

    let mut again = File::open(source).map_err(open_error)?;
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
            return Err(changed().into());
        }
        left -= count as u64;
    }
    if again.read(&mut buffer).map_err(open_error)? != 0 || state(source)? != before {
        return Err(changed().into());
    }
    check_closed(source)
}

/// SQLite can read past the end of a cut-off file as if it were empty, so compare the size that
/// the header states.
fn check_header(header: &[u8; 100], size: u64) -> Result<(), String> {
    if !header.starts_with(b"SQLite format 3\0") {
        return Err("This is not a Serato database.".into());
    }
    let number = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap_or_default());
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
        return Err("This Serato database is cut off or damaged.".into());
    }
    Ok(())
}

fn check_schema(connection: &Connection) -> Result<(), String> {
    for (table, columns) in SCHEMA {
        // A view or a virtual table under this name could do anything.
        let plain: i64 = connection
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1 \
                 AND sql NOT LIKE 'CREATE VIRTUAL%'",
                [table],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        if plain != 1 {
            return Err(format!(
                "This is not a Serato library that SLKTR knows: the table {table} is missing. \
                 Choose master.sqlite."
            ));
        }
        let mut statement = connection
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .map_err(sql_error)?;
        let found = statement
            .query_map([table], |row| row.get::<_, String>(0))
            .map_err(sql_error)?
            .collect::<Result<HashSet<_>, _>>()
            .map_err(sql_error)?;
        if let Some(column) = columns.iter().find(|column| !found.contains(**column)) {
            return Err(format!(
                "This is not a Serato library that SLKTR knows: the column {table}.{column} is \
                 missing."
            ));
        }
    }
    Ok(())
}

/// Where the paths of the computer's own drive start.
fn boot_root(database: &Path) -> Option<String> {
    if !cfg!(windows) {
        return Some("/".into());
    }
    let text = database.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let bytes = text.as_bytes();
    (bytes.len() > 1 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| format!("{}\\", &text[..2]))
}

/// What a location's paths start from, going by the database that Serato has open for it.
#[derive(Clone, Debug)]
enum Volume {
    Root(String),
    /// The store of a streaming service or of a remote library.
    Online,
    Unknown,
}

/// A drive has `_Serato_/Library/location.sqlite`. The computer's own drive has `root.sqlite`.
fn volume_of(uri: &str, boot: Option<&str>) -> Volume {
    let text = if uri
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("file:"))
    {
        match parse_location(uri) {
            Ok(path) => path.to_string_lossy().into_owned(),
            Err(_) => return Volume::Unknown,
        }
    } else {
        uri.to_owned()
    };
    let text = text.replace('\\', "/");
    let lower = text.to_ascii_lowercase();
    let (folder, file) = lower.rsplit_once('/').unwrap_or(("", &lower));
    match file {
        "location.sqlite" => match folder.strip_suffix("/_serato_/library") {
            // The cut is at the same byte: lower-casing ASCII keeps every length.
            Some(root) => Volume::Root(format!("{}/", &text[..root.len()])),
            None => Volume::Unknown,
        },
        // A Mac path stays a Mac path. A Windows one is on the drive of the database.
        "root.sqlite" if text.starts_with('/') && !text.starts_with("//") => {
            Volume::Root("/".into())
        }
        "root.sqlite" => boot.map_or(Volume::Unknown, |root| Volume::Root(root.to_owned())),
        "spotify.sqlite" | "remote_libraries.sqlite" => Volume::Online,
        _ => Volume::Unknown,
    }
}

/// `portable_id` is the path from the root of its drive.
fn track_path(root: &str, portable_id: &str) -> Option<PathBuf> {
    let relative = portable_id.trim_start_matches('/');
    if relative.is_empty() {
        return None;
    }
    let windows = !root.starts_with('/') || root.starts_with("//");
    let mut full = format!("{root}{relative}");
    if windows && cfg!(windows) {
        full = full.replace('/', "\\");
    }
    parse_location(&full).ok()
}

/// One row's columns. A value of the wrong kind or size counts as damaged.
struct Columns<'a, 'row> {
    row: &'a Row<'row>,
    warnings: &'a mut Warnings,
}

impl Columns<'_, '_> {
    fn value(&self, index: usize) -> Result<Value, String> {
        use rusqlite::types::ValueRef;
        Ok(match self.row.get_ref(index).map_err(sql_error)? {
            ValueRef::Integer(number) => Value::Integer(number),
            ValueRef::Real(number) => Value::Real(number),
            ValueRef::Text(bytes) if bytes.len() <= MAX_TEXT => match std::str::from_utf8(bytes) {
                Ok(text) => Value::Text(text.to_owned()),
                Err(_) => Value::Blob(Vec::new()),
            },
            ValueRef::Null => Value::Null,
            // Too long, not Unicode, or bytes where none belong.
            ValueRef::Text(_) | ValueRef::Blob(_) => Value::Blob(Vec::new()),
        })
    }

    fn integer(&self, index: usize) -> Result<Option<i64>, String> {
        Ok(match self.value(index)? {
            Value::Integer(number) => Some(number),
            _ => None,
        })
    }

    fn number(&self, index: usize) -> Result<Option<f64>, String> {
        Ok(match self.value(index)? {
            Value::Integer(number) => Some(number as f64),
            Value::Real(number) => Some(number),
            _ => None,
        })
    }

    /// `None` for no text. Damaged text also adds a warning.
    fn text(&mut self, index: usize) -> Result<Option<String>, String> {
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

struct Container {
    parent: Option<i64>,
    name: String,
    kind: i64,
    order: i64,
    space: Option<i64>,
}

/// What became of an asset row, so that crates can refer to it.
enum Asset {
    Track(Box<ExchangeTrack>),
    /// Skipped, and already counted.
    Skipped,
}

struct Reader<'a> {
    connection: &'a Connection,
    cancelled: &'a dyn Fn() -> bool,
    exchange: LibraryExchange,
    /// Something may be missing that no warning kind above stands for.
    damaged: bool,
}

/// The crates and their entries while the tree is built.
struct Tree {
    containers: HashMap<i64, Container>,
    children: HashMap<i64, Vec<i64>>,
    /// Container to `(list_order, row, asset)`.
    entries: HashMap<i64, Vec<(i64, i64, i64)>>,
    smart: HashSet<i64>,
    visited: HashSet<i64>,
}

impl Reader<'_> {
    /// Runs `each` on every row. No query here compares or sorts text: Serato 5 sorts some of its
    /// indexes in a way that only Serato knows.
    fn rows(
        &mut self,
        sql: &str,
        limit: usize,
        mut each: impl FnMut(&mut Columns<'_, '_>) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut statement = self.connection.prepare(sql).map_err(sql_error)?;
        let mut rows = statement.query([]).map_err(sql_error)?;
        let mut count = 0usize;
        while let Some(row) = rows.next().map_err(sql_error)? {
            count += 1;
            if count > limit {
                return Err("The Serato library is too large.".into());
            }
            if count % 1024 == 1 && (self.cancelled)() {
                return Err(CANCELLED.into());
            }
            each(&mut Columns {
                row,
                warnings: &mut self.exchange.warnings,
            })?;
        }
        Ok(())
    }

    fn damage(&mut self, example: &str) {
        self.exchange
            .warnings
            .add(WarningKind::DamagedRecord, example);
    }

    fn library(&mut self, boot: &Option<String>) -> Result<(), String> {
        let mut spaces = Vec::new();
        self.rows("SELECT id, name FROM space", MAX_LOCATIONS, |row| {
            let is_library = row
                .text(1)?
                .is_some_and(|name| name.eq_ignore_ascii_case("Serato Library"));
            if let (true, Some(id)) = (is_library, row.integer(0)?) {
                spaces.push(id);
            }
            Ok(())
        })?;
        let [space] = spaces[..] else {
            return Err("This database has no single Serato Library.".into());
        };

        let mut containers = HashMap::new();
        self.rows(
            "SELECT id, parent_id, name, type, list_order, space_id FROM container",
            MAX_CONTAINERS,
            |row| {
                let container = Container {
                    parent: row.integer(1)?,
                    name: row.text(2)?.unwrap_or_else(|| "Untitled".into()),
                    kind: row.integer(3)?.unwrap_or(-1),
                    order: row.integer(4)?.unwrap_or(0),
                    space: row.integer(5)?,
                };
                if let Some(id) = row.integer(0)? {
                    containers.insert(id, container);
                }
                Ok(())
            },
        )?;
        let mut tree = Tree {
            containers,
            children: HashMap::new(),
            entries: HashMap::new(),
            smart: HashSet::new(),
            visited: HashSet::new(),
        };
        self.rows(
            "SELECT container_id FROM smart_crate_rules",
            MAX_CONTAINERS,
            |row| {
                tree.smart.extend(row.integer(0)?);
                Ok(())
            },
        )?;
        let mut roots = Vec::new();
        for (&id, container) in &tree.containers {
            if container.kind == 0 && container.space == Some(space) {
                roots.push(id);
            } else if let Some(parent) = container.parent {
                tree.children.entry(parent).or_default().push(id);
            }
        }
        let [root] = roots[..] else {
            return Err("This database has no single root for its crates.".into());
        };

        self.rows(
            "SELECT lc.container_id, ca.list_order, ca.id, ca.asset_id FROM container_asset AS ca \
             LEFT JOIN location_container AS lc ON lc.id = ca.location_container_id",
            MAX_ENTRIES,
            |row| {
                match (row.integer(0)?, row.integer(3)?) {
                    (Some(container), Some(asset)) => {
                        let order = row.integer(1)?.unwrap_or(0);
                        let id = row.integer(2)?.unwrap_or(0);
                        tree.entries
                            .entry(container)
                            .or_default()
                            .push((order, id, asset));
                    }
                    _ => row.warnings.add(WarningKind::DamagedRecord, "crate entry"),
                }
                Ok(())
            },
        )?;
        if tree
            .entries
            .keys()
            .any(|id| !tree.containers.contains_key(id))
        {
            self.damage("entries of a missing crate");
        }

        let mut assets = self.assets(space, boot.as_deref(), &tree)?;
        let mut positions = HashMap::new();
        let mut ids: Vec<i64> = assets.keys().copied().collect();
        ids.sort_unstable();
        let mut skipped = HashSet::new();
        for id in ids {
            match assets.remove(&id) {
                Some(Asset::Track(track)) => {
                    positions.insert(id, self.exchange.tracks.len());
                    self.exchange.tracks.push(*track);
                }
                _ => {
                    skipped.insert(id);
                }
            }
        }

        self.exchange.playlists = self.crates(&mut tree, root, 0, &positions, &skipped);
        // A crate of the library that the root does not lead to hangs on a missing parent or
        // turns in a circle.
        let lost = tree.containers.iter().filter(|(id, container)| {
            **id != root && container.space == Some(space) && !tree.visited.contains(*id)
        });
        let lost: Vec<String> = lost.map(|(_, container)| container.name.clone()).collect();
        for name in lost {
            self.damage(&name);
        }
        let orphans = tree.containers.values().any(|container| {
            container.space.is_none()
                && container
                    .parent
                    .is_some_and(|parent| !tree.containers.contains_key(&parent))
        });
        if orphans {
            self.damage("crate without its folder");
        }
        Ok(())
    }

    /// The tracks of the Serato Library, and those that a crate names. Other spaces, such as
    /// iTunes, are not the DJ's library.
    fn assets(
        &mut self,
        space: i64,
        boot: Option<&str>,
        tree: &Tree,
    ) -> Result<HashMap<i64, Asset>, String> {
        let mut volumes: HashMap<i64, Volume> = HashMap::new();
        let mut uris = Vec::new();
        self.rows(
            "SELECT location_id, database_uri FROM connection",
            MAX_LOCATIONS,
            |row| {
                uris.push((row.integer(0)?, row.text(1)?));
                Ok(())
            },
        )?;
        for (id, uri) in uris {
            if let (Some(id), Some(uri)) = (id, uri) {
                volumes.insert(id, volume_of(&uri, boot));
            }
        }
        let mut unconnected = 0;
        self.rows("SELECT id FROM location", MAX_LOCATIONS, |row| {
            if row.integer(0)?.is_none_or(|id| !volumes.contains_key(&id)) {
                unconnected += 1;
            }
            Ok(())
        })?;
        // Serato may leave out some or all tracks of a drive that is not connected.
        if unconnected > 0 {
            self.damaged = true;
            self.exchange.warnings.add_many(
                WarningKind::DamagedRecord,
                unconnected,
                "a drive that is not connected",
            );
        }

        let mut members: HashMap<i64, bool> = HashMap::new();
        self.rows(
            "SELECT asset_id, space_id FROM space_asset",
            MAX_ENTRIES,
            |row| {
                if let Some(asset) = row.integer(0)? {
                    *members.entry(asset).or_default() |= row.integer(1)? == Some(space);
                }
                Ok(())
            },
        )?;
        // The entries of other spaces, such as the Prepare list, bring in no tracks.
        let in_crates: HashSet<i64> = tree
            .entries
            .iter()
            .filter(|(id, _)| {
                tree.containers
                    .get(id)
                    .is_some_and(|container| container.space == Some(space))
            })
            .flat_map(|(_, entries)| entries)
            .map(|(_, _, asset)| *asset)
            .collect();

        let mut assets = HashMap::new();
        // `key` and `grouping` are words of SQL too.
        self.rows(
            "SELECT \"id\", \"location_id\", \"portable_id\", \"name\", \"artist\", \"album\", \
             \"genre\", \"comments\", \"key\", \"bpm\", \"length_ms\", \"length_sec\", \
             \"rating\", \"color\", \"composer\", \"grouping\", \"remixer\", \"label\", \"year\", \
             \"track_number\" FROM asset",
            MAX_TRACKS,
            |row| {
                let Some(id) = row.integer(0)? else {
                    row.warnings.add(WarningKind::DamagedRecord, "track");
                    return Ok(());
                };
                let listed = in_crates.contains(&id);
                match members.get(&id) {
                    Some(true) => {}
                    Some(false) if !listed => return Ok(()),
                    Some(false) => {}
                    None => {
                        // Serato removes a track that is in no space, so something is wrong.
                        row.warnings
                            .add(WarningKind::DamagedRecord, "track in no library");
                    }
                }
                let volume = row
                    .integer(1)?
                    .and_then(|location| volumes.get(&location))
                    .unwrap_or(&Volume::Unknown);
                let asset = read_asset(row, id, volume)?;
                assets.insert(id, asset);
                Ok(())
            },
        )?;
        Ok(assets)
    }

    /// The playlists below one container.
    fn crates(
        &mut self,
        tree: &mut Tree,
        parent: i64,
        depth: usize,
        positions: &HashMap<i64, usize>,
        skipped: &HashSet<i64>,
    ) -> Vec<ExchangePlaylist> {
        let mut ids = tree.children.remove(&parent).unwrap_or_default();
        ids.sort_unstable_by_key(|id| (tree.containers[id].order, *id));
        let mut found = Vec::new();
        for id in ids {
            if !tree.visited.insert(id) {
                continue;
            }
            let name = tree.containers[&id].name.clone();
            if depth >= MAX_FOLDER_DEPTH {
                self.damage(&name);
                continue;
            }
            let smart = tree.smart.contains(&id);
            let kind = tree.containers[&id].kind;
            let mut entries = tree.entries.remove(&id).unwrap_or_default();
            let has_children = tree.children.contains_key(&id);
            let children = self.crates(tree, id, depth + 1, positions, skipped);
            let mut playlist = ExchangePlaylist {
                name,
                children,
                ..ExchangePlaylist::default()
            };
            if smart {
                self.exchange
                    .warnings
                    .add(WarningKind::SmartCrate, playlist.name.clone());
                // Ordinary crates inside it stay.
                if playlist.children.is_empty() {
                    continue;
                }
            } else if kind == 1 {
                entries.sort_unstable();
                for (_, _, asset) in &entries {
                    match positions.get(asset) {
                        Some(&index) => playlist.tracks.push(index),
                        None if skipped.contains(asset) => {}
                        None => self
                            .exchange
                            .warnings
                            .add(WarningKind::UnknownPlaylistTrack, playlist.name.clone()),
                    }
                }
            } else {
                self.exchange.warnings.add(
                    WarningKind::UnsupportedField,
                    format!("crate of an unknown kind: {}", playlist.name),
                );
                self.damaged |= has_children || !entries.is_empty();
                continue;
            }
            playlist.is_folder = smart || (entries.is_empty() && !playlist.children.is_empty());
            found.push(playlist);
        }
        found
    }
}

fn read_asset(row: &mut Columns<'_, '_>, id: i64, volume: &Volume) -> Result<Asset, String> {
    let portable_id = row.text(2)?.unwrap_or_default();
    let title = row.text(3)?;
    let example = || title.clone().unwrap_or_else(|| portable_id.clone());
    if portable_id.starts_with("streaming:") || matches!(volume, Volume::Online) {
        row.warnings.add(WarningKind::Stream, example());
        return Ok(Asset::Skipped);
    }
    let path = match volume {
        Volume::Root(root) => track_path(root, &portable_id),
        _ => None,
    };
    let Some(path) = path else {
        row.warnings
            .add(WarningKind::UnsupportedLocation, example());
        return Ok(Asset::Skipped);
    };
    let milliseconds = row.number(10)?.map(|ms| ms / 1000.0);
    let mut track = ExchangeTrack {
        external_id: Some(id.to_string()),
        path,
        artist: row.text(4)?,
        album: row.text(5)?,
        genre: row.text(6)?,
        comments: row.text(7)?,
        duration: milliseconds
            .or(row.number(11)?)
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0),
        marks_unread: true,
        ..ExchangeTrack::default()
    };
    if let Some(text) = row.text(8)? {
        track.key = MusicalKey::parse(&text);
        if track.key.is_none() {
            row.warnings.add(WarningKind::UnknownKey, text);
        }
    }
    match row.number(9)? {
        Some(bpm) if is_valid_bpm(bpm) => track.bpm = Some(bpm),
        None | Some(0.0) => {}
        Some(bpm) => row.warnings.add(WarningKind::InvalidBpm, bpm.to_string()),
    }
    // The database keeps 0 to 1. Five stars are taken to be steps of 0.2.
    match row.number(12)?.map(|rating| rating * 5.0) {
        None | Some(0.0) => {}
        Some(stars) if (1.0..=5.0).contains(&stars) && (stars - stars.round()).abs() < 0.01 => {
            track.rating = Some(stars.round() as u8);
        }
        Some(_) => row.warnings.add(WarningKind::InvalidRating, ""),
    }
    // How the number stands for a color is not known.
    if row.integer(13)?.is_some_and(|color| color != 0) {
        row.warnings.add(WarningKind::UnsupportedField, "color");
    }
    for (index, name) in NO_FIELD.into_iter().enumerate() {
        if row.text(14 + index)?.is_some_and(|value| value != "0") {
            row.warnings.add(WarningKind::UnsupportedField, name);
        }
    }
    track.title = title;
    Ok(Asset::Track(Box::new(track)))
}
