use super::files::{Context, create_file, plain_file};
use super::{DATABASE, DB_LIMIT};
use crate::db::{LibraryDb, SCHEMA_VERSION};
use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(5);

fn check_sidecars(dir: &Path) -> Result<bool, String> {
    let mut present = false;
    for suffix in ["library.db-wal", "library.db-shm", "library.db-journal"] {
        present |= plain_file(&dir.join(suffix))?.is_some();
    }
    Ok(present)
}

fn open(path: &Path, mode: OpenFlags) -> Result<Connection, String> {
    let db = Connection::open_with_flags(path, mode | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|error| format!("Open {}: {error}", path.display()))?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
        .context("disable trusted SQLite schema")?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .context("enable SQLite defensive mode")?;
    db.busy_timeout(WAIT).context("set SQLite busy timeout")?;
    Ok(db)
}

fn copy(source: &Connection, target: &mut Connection) -> Result<(), String> {
    let backup = Backup::new(source, target).context("start SQLite backup")?;
    let start = Instant::now();
    loop {
        // A single step holds one read snapshot, including committed WAL pages.
        match backup.step(-1).context("copy SQLite database")? {
            StepResult::Done => return Ok(()),
            StepResult::Busy | StepResult::Locked if start.elapsed() < WAIT => {
                std::thread::sleep(Duration::from_millis(25));
            }
            step => return Err(format!("SQLite backup could not complete ({step:?})")),
        }
    }
}

pub(super) fn snapshot(config_dir: &Path, destination: &Path) -> Result<(), String> {
    let path = config_dir.join(DATABASE);
    let metadata = plain_file(&path)?.ok_or("There is no library.db to back up")?;
    if metadata.len() > DB_LIMIT {
        return Err(format!(
            "Library database exceeds the {DB_LIMIT}-byte backup limit"
        ));
    }
    check_sidecars(config_dir)?;
    let source = open(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    drop(create_file(destination)?);
    let mut target = open(destination, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    copy(&source, &mut target)?;
    let mode: String = target
        .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
        .context("set standalone backup journal mode")?;
    if mode != "delete" {
        return Err(format!(
            "Could not make a standalone backup (journal mode {mode})"
        ));
    }
    target
        .close()
        .map_err(|(_, error)| error)
        .context("close SQLite backup")?;
    drop(open_snapshot(destination)?);
    OpenOptions::new()
        .write(true)
        .open(destination)
        .and_then(|file| file.sync_all())
        .context("sync SQLite backup")
}

/// Opens a staged private copy, never the file the user picked.
pub(super) fn open_snapshot(path: &Path) -> Result<Connection, String> {
    let meta = plain_file(path)?.ok_or("Backup is missing library.db")?;
    if !(100..=DB_LIMIT).contains(&meta.len()) {
        return Err("Backup database has an invalid size".into());
    }
    let mut header = [0; 20];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .context("read backup database header")?;
    if &header[..16] != b"SQLite format 3\0" || header[18..20] != [1, 1] {
        return Err("Backup database must be a standalone SQLite file".into());
    }
    let conn = open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    validate(&conn)?;
    Ok(conn)
}

type SchemaRow = (String, String, String, Option<String>);

fn schema(db: &Connection) -> Result<Vec<SchemaRow>, String> {
    let mut statement = db
        .prepare(
            "SELECT type, name, tbl_name, sql FROM main.sqlite_schema
         ORDER BY type, name LIMIT 64",
        )
        .context("read SQLite schema")?;
    statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .context("read SQLite schema rows")?
        .collect::<Result<_, _>>()
        .context("read SQLite schema entries")
}

/// Needs a writable connection. SQLite ignores CHECK constraints on a read-only one, and so does
/// its integrity check.
fn validate(db: &Connection) -> Result<(), String> {
    let version: i64 = db
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .context("read library schema version")?;
    if !(1..=SCHEMA_VERSION).contains(&version) {
        return Err(format!("Unsupported library schema version {version}"));
    }
    let reference = LibraryDb::open_in_memory()?;
    let mut expected = schema(&reference.conn)?;
    if version == 1 {
        // SQLite appends ALTER TABLE columns to the original CREATE TABLE text. Remove the
        // contiguous v2 additions from the trusted schema to check a pre-migration copy.
        expected.retain(|(_, _, table, _)| table != "import_sources");
        let sql = expected
            .iter_mut()
            .find(|(kind, name, _, _)| kind == "table" && name == "tracks")
            .and_then(|(_, _, _, sql)| sql.as_mut())
            .ok_or("Could not find the reference tracks schema")?;
        let first = sql
            .find(", saved_loops_json TEXT")
            .ok_or("Missing first v2 column")?;
        let last_column = ", deep_audit_json TEXT";
        let last = sql.find(last_column).ok_or("Missing last v2 column")? + last_column.len();
        sql.replace_range(first..last, "");
    }
    if schema(db)? != expected {
        return Err(format!(
            "Backup database does not match the SLKTR v{version} schema"
        ));
    }
    let integrity: String = db
        .query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))
        .context("check library integrity")?;
    if integrity != "ok" {
        return Err(format!("Library integrity check failed: {integrity}"));
    }
    if db
        .query_row("PRAGMA foreign_key_check", [], |_| Ok(()))
        .optional()
        .context("check library foreign keys")?
        .is_some()
    {
        return Err("Library database contains broken references".into());
    }
    Ok(())
}

pub(super) fn open_target(config_dir: &Path) -> Result<Option<Connection>, String> {
    let path = config_dir.join(DATABASE);
    let sidecars = check_sidecars(config_dir)?;
    if plain_file(&path)?.is_some() {
        let db = open(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.pragma_update(None, "synchronous", "FULL")
            .context("set restore SQLite sync mode")?;
        Ok(Some(db))
    } else if sidecars {
        Err("Found SQLite sidecar files without a live library database".into())
    } else {
        Ok(None)
    }
}

pub(super) fn restore(
    source: Connection,
    target: Option<Connection>,
    staged: &Path,
    config_dir: &Path,
) -> Result<(), String> {
    if let Some(mut target) = target {
        return copy(&source, &mut target);
    }
    drop(source);
    let destination = config_dir.join(DATABASE);
    if plain_file(&destination)?.is_some() || check_sidecars(config_dir)? {
        return Err("A live library appeared during restore".into());
    }
    fs::rename(staged, &destination).context("publish restored library")
}

pub(super) fn verify_target(config_dir: &Path) -> Result<(), String> {
    validate(&open(
        &config_dir.join(DATABASE),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?)
}

pub(super) fn rollback(config_dir: &Path, original: Option<&Path>) -> Result<(), String> {
    if let Some(original) = original {
        let source = open_snapshot(original)?;
        let mut target =
            open_target(config_dir)?.ok_or("Live database disappeared during rollback")?;
        copy(&source, &mut target)?;
        return verify_target(config_dir);
    }
    if check_sidecars(config_dir)? {
        return Err("Could not remove the new library while SQLite sidecars are present".into());
    }
    fs::remove_file(config_dir.join(DATABASE)).context("remove newly restored library")
}
