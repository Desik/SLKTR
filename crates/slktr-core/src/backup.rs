//! Portable library snapshots. All operations block and belong off the audio thread.

mod archive;
mod database;
mod files;
mod recent;
#[cfg(test)]
mod tests;

pub use recent::{BackupFile, recent};

use crate::portable::read_portable_file;
use crate::preset::{AppSettings, SETTINGS_SCHEMA_VERSION};
use files::{Context, Stage, copy_file, plain_file};
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};

const DATABASE: &str = "library.db";
const SETTINGS: &str = "settings.json";
const PORTABLE_SETTINGS: &str = "slktr-settings.json";
/// Name of the backups SLKTR makes by itself, which it may also delete.
const AUTOMATIC: &str = "SLKTR-auto-backup";
/// Name of the backups the user makes.
const USER_MADE: &str = "SLKTR-backup";
/// Name of the folders with crates that an export to Serato replaced.
const SERATO_CRATES: &str = "SLKTR-serato-crates";
const DB_LIMIT: u64 = 2 * 1024 * 1024 * 1024;
const JSON_LIMIT: u64 = 16 * 1024 * 1024;

/// Contents of a validated backup, for display before restore.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupPreview {
    /// Tracks in the collection. Excludes paths referenced only by other library features.
    pub track_count: u64,
    /// Folders configured as library roots. Excludes deck and excluded folders.
    pub folder_count: u64,
    /// Whether the backup contains app settings, including custom keybinds.
    pub has_settings: bool,
    /// Local date and time when the backup file was last written, when known.
    pub saved_at: Option<String>,
}

/// Validates a backup and reads its contents without changing the source or live config.
/// Uses a temporary folder to validate the same staged bytes that an actual restore uses.
pub fn preview(source: &Path) -> Result<BackupPreview, String> {
    let stage = Stage::new(&std::env::temp_dir())?;
    let input = stage_input(source, &stage)?;
    let db = database::open_snapshot(&input.join(DATABASE))?;
    let has_settings = stage_settings(&input)?;
    let count = |sql: &str, action: &str| {
        db.query_row(sql, [], |row| row.get::<_, i64>(0))
            .map(i64::unsigned_abs)
            .context(action)
    };
    let track_count = count(
        "SELECT count(*) FROM tracks WHERE in_library != 0",
        "count tracks in backup",
    )?;
    let folder_count = count(
        "SELECT count(*) FROM library_roots WHERE scope = 'library'",
        "count library folders in backup",
    )?;
    Ok(BackupPreview {
        track_count,
        folder_count,
        has_settings,
        saved_at: files::modified_unix_secs(source)
            .and_then(|seconds| local_time(&db, "%Y-%m-%d %H:%M", seconds).ok()),
    })
}

/// The local date and time, such as `2026-12-31 14:32`.
pub fn local_now() -> Option<String> {
    let clock = rusqlite::Connection::open_in_memory().ok()?;
    let format = "SELECT strftime('%Y-%m-%d %H:%M', 'now', 'localtime')";
    clock.query_row(format, [], |row| row.get(0)).ok()
}

fn local_time(db: &rusqlite::Connection, format: &str, unix_secs: i64) -> Result<String, String> {
    db.query_row(
        "SELECT strftime(?1, ?2, 'unixepoch', 'localtime')",
        rusqlite::params![format, unix_secs],
        |row| row.get(0),
    )
    .context("read local time")
}

/// Takes a safety copy in `backups` before a library change, then deletes the oldest automatic
/// ones so that `keep` remain. `0` keeps them all. Backups the user made are never deleted.
pub fn automatic_snapshot(config_dir: &Path, keep: u32) -> Result<PathBuf, String> {
    let folder = config_dir.join("backups");
    let saved = publish(config_dir, &folder, false, AUTOMATIC)?;
    if keep > 0 {
        delete_old_automatic(&folder, &saved, keep as usize);
    }
    Ok(saved)
}

/// The new backup is already safe, so one that cannot be deleted waits for the next time.
fn delete_old_automatic(folder: &Path, newest: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut older: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path != newest)
        .filter_map(|path| Some((automatic_order(&path)?, path)))
        .collect();
    older.sort_unstable_by(|a, b| b.cmp(a));
    for (_, path) in older.into_iter().skip(keep - 1) {
        let _ = fs::remove_dir_all(path);
    }
}

/// When an automatic backup was made, and its number within that second. `None` for anything
/// else, including a backup folder that holds files SLKTR did not put there.
fn automatic_order(path: &Path) -> Option<(String, u32)> {
    let name = path.file_name()?.to_str()?;
    let order = stamp(name.strip_prefix(AUTOMATIC)?.strip_prefix('-')?)?;
    files::check_directory(path).ok()?;
    let ours = fs::read_dir(path).ok()?.all(|entry| {
        entry.is_ok_and(|entry| {
            [DATABASE, SETTINGS, PORTABLE_SETTINGS]
                .iter()
                .any(|name| entry.file_name() == *name)
        })
    });
    ours.then_some(order)
}

/// Splits `2026-12-31-235959-2` into its time and its number within that second.
fn stamp(name: &str) -> Option<(String, u32)> {
    let (time, rest) = name.split_at_checked("2026-12-31-235959".len())?;
    let dated = time.bytes().enumerate().all(|(at, byte)| match at {
        4 | 7 | 10 => byte == b'-',
        _ => byte.is_ascii_digit(),
    });
    let copy = if rest.is_empty() {
        1
    } else {
        rest.strip_prefix('-')?.parse().ok()?
    };
    dated.then(|| (time.to_owned(), copy))
}

/// Publishes a standalone snapshot in `destination_dir` as a folder or a stored ZIP.
/// The database is consistent with its WAL even while other SQLite connections are open.
/// Settings (including keybinds) are captured separately. Flush pending settings saves first
/// when the database and settings need to reflect the same app operation.
pub fn snapshot(
    config_dir: &Path,
    destination_dir: &Path,
    zipped: bool,
) -> Result<PathBuf, String> {
    publish(config_dir, destination_dir, zipped, USER_MADE)
}

fn publish(
    config_dir: &Path,
    destination_dir: &Path,
    zipped: bool,
    prefix: &str,
) -> Result<PathBuf, String> {
    files::check_directory(config_dir)?;
    let _lock = files::lock(config_dir)?;
    fs::create_dir_all(destination_dir).context("create backup destination")?;
    files::check_directory(destination_dir)?;
    let stage = Stage::new(destination_dir)?;
    let payload = stage.path.join("payload");
    fs::create_dir(&payload).context("create snapshot staging folder")?;
    database::snapshot(config_dir, &payload.join(DATABASE))?;

    let settings_name = if plain_file(&config_dir.join(SETTINGS))?.is_some() {
        SETTINGS
    } else {
        PORTABLE_SETTINGS
    };
    let settings = config_dir.join(settings_name);
    if plain_file(&settings)?.is_some() {
        let copy = payload.join(settings_name);
        copy_file(&settings, &copy, JSON_LIMIT)?;
        if settings_name == SETTINGS {
            validate_settings(&copy)?;
        } else {
            read_portable_settings(&copy)?;
        }
    }
    files::sync_directory(&payload)?;

    let clock = rusqlite::Connection::open_in_memory().context("read local time")?;
    let time = local_time(&clock, "%Y-%m-%d-%H%M%S", stage.unix_secs)?;
    let (staged, extension) = if zipped {
        let zip = stage.path.join("snapshot.zip");
        archive::write(&payload, &zip)?;
        (zip, ".zip")
    } else {
        (payload, "")
    };
    let destination = free_path(destination_dir, &format!("{prefix}-{time}"), extension)?;
    fs::rename(staged, &destination).context("publish backup")?;
    files::sync_directory(destination_dir)?;
    Ok(destination)
}

/// Two backups can finish within the same second. Never replace an earlier one.
fn free_path(folder: &Path, name: &str, extension: &str) -> Result<PathBuf, String> {
    let mut copy = 1;
    loop {
        let suffix = if copy == 1 {
            String::new()
        } else {
            format!("-{copy}")
        };
        let path = folder.join(format!("{name}{suffix}{extension}"));
        if files::metadata(&path)?.is_none() {
            return Ok(path);
        }
        copy += 1;
    }
}

/// Copies Serato crates into a new dated folder in `folder`, before an export replaces them.
/// Compares every copy with its crate. On an error no copy stays. Nothing deletes the copies
/// later: their name is not one of an automatic backup.
pub(crate) fn copy_crates(folder: &Path, crates: &[&Path], limit: u64) -> Result<PathBuf, String> {
    fs::create_dir_all(folder).context("create backup folder")?;
    files::check_directory(folder)?;
    let stage = Stage::new(folder)?;
    let copies = stage.path.join("crates");
    fs::create_dir(&copies).context("create backup folder")?;
    for path in crates {
        let name = path
            .file_name()
            .ok_or_else(|| format!("{} is not a file", path.display()))?;
        let copy = copies.join(name);
        copy_file(path, &copy, limit)?;
        let same = fs::read(path)
            .and_then(|old| Ok(old == fs::read(&copy)?))
            .map_err(|error| format!("Read {}: {error}", path.display()))?;
        if !same {
            return Err(format!("The copy of {} is not the same", path.display()));
        }
    }
    files::sync_directory(&copies)?;
    let clock = rusqlite::Connection::open_in_memory().context("read local time")?;
    let time = local_time(&clock, "%Y-%m-%d-%H%M%S", stage.unix_secs)?;
    let destination = free_path(folder, &format!("{SERATO_CRATES}-{time}"), "")?;
    fs::rename(copies, &destination).context("publish crate copies")?;
    files::sync_directory(folder)?;
    Ok(destination)
}

/// Restores the database and any enclosed settings. Pause library and settings writers first
/// and reload their in-memory state after success. Keep them paused through rollback on error.
/// SQLite replaces the live database transactionally. The database and settings are then reopened
/// before rollback copies are removed. A process interruption between the two replacements can
/// leave a mixed state. The staging folder retains the original files in that case.
pub fn restore(config_dir: &Path, source: &Path) -> Result<(), String> {
    fs::create_dir_all(config_dir).context("create configuration folder")?;
    files::check_directory(config_dir)?;
    let _lock = files::lock(config_dir)?;
    let mut stage = Stage::new(config_dir)?;
    let input = stage_input(source, &stage)?;
    let database_path = input.join(DATABASE);
    let source_db = database::open_snapshot(&database_path)?;
    let replace_settings = stage_settings(&input)?;
    let target_db = database::open_target(config_dir)?;

    let had_db = target_db.is_some();
    let original_db = stage.path.join("original-library.db");
    if had_db {
        database::snapshot(config_dir, &original_db)?;
    }
    let target_settings = config_dir.join(SETTINGS);
    let original_settings = stage.path.join("original-settings.json");
    let had_settings = replace_settings && plain_file(&target_settings)?.is_some();
    if had_settings {
        copy_file(&target_settings, &original_settings, JSON_LIMIT)?;
    }
    files::sync_directory(&stage.path)?;
    if replace_settings {
        fs::rename(input.join(SETTINGS), &target_settings).context("replace app settings")?;
    }

    let mut db_committed = false;
    let result = (|| {
        files::sync_directory(config_dir)?;
        database::restore(source_db, target_db, &database_path, config_dir)?;
        db_committed = true;
        database::verify_target(config_dir)?;
        if replace_settings {
            validate_settings(&target_settings)?;
        }
        files::sync_directory(config_dir)
    })();
    let Err(error) = result else {
        return Ok(());
    };

    let mut failures = Vec::new();
    if db_committed
        && let Err(rollback) = database::rollback(config_dir, had_db.then_some(&original_db))
    {
        failures.push(rollback);
    }
    let settings_rollback = if had_settings {
        // Keep the original until the entire rollback succeeds.
        let staged = stage.path.join("rollback-settings.json");
        copy_file(&original_settings, &staged, JSON_LIMIT)
            .and_then(|()| fs::rename(staged, &target_settings).context("roll back app settings"))
    } else if replace_settings {
        fs::remove_file(&target_settings).context("remove newly restored settings")
    } else {
        Ok(())
    };
    if let Err(rollback) = settings_rollback {
        failures.push(rollback);
    }
    if let Err(sync) = files::sync_directory(config_dir) {
        failures.push(sync);
    }
    if failures.is_empty() {
        return Err(error);
    }
    stage.keep = true;
    Err(format!(
        "{error}. Rollback failed: {}. Recovery folder: {}",
        failures.join(", "),
        stage.path.display()
    ))
}

fn stage_input(source: &Path, stage: &Stage) -> Result<PathBuf, String> {
    let source_meta = files::metadata(source)?
        .ok_or_else(|| format!("Backup does not exist at {}", source.display()))?;
    let input = stage.path.join("input");
    fs::create_dir(&input).context("create restore staging folder")?;
    if source_meta.is_dir() {
        archive::stage_folder(source, &input)?;
    } else if source_meta.is_file() {
        archive::stage_zip(source, &input)?;
    } else {
        return Err(format!("Invalid backup source {}", source.display()));
    }
    Ok(input)
}

fn stage_settings(input: &Path) -> Result<bool, String> {
    let staged_settings = input.join(SETTINGS);
    let portable = input.join(PORTABLE_SETTINGS);
    if plain_file(&staged_settings)?.is_some() {
        validate_settings(&staged_settings)?;
    } else if plain_file(&portable)?.is_some() {
        let json = read_portable_settings(&portable)?;
        let mut file = files::create_file(&staged_settings)?;
        serde_json::to_writer(&mut file, &json).context("stage portable settings")?;
        file.sync_all().context("sync staged settings")?;
        validate_settings(&staged_settings)?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

fn read_portable_settings(path: &Path) -> Result<serde_json::Value, String> {
    read_portable_file(path)
        .context("validate portable settings")?
        .settings
        .ok_or_else(|| "The portable settings file contains no app settings".into())
}

fn validate_settings(path: &Path) -> Result<(), String> {
    let reader = BufReader::new(File::open(path).context("open app settings")?);
    let mut settings: AppSettings =
        serde_json::from_reader(reader).context("validate app settings")?;
    if !(1..=SETTINGS_SCHEMA_VERSION).contains(&settings.schema_version) {
        return Err(format!(
            "Unsupported settings schema version {}",
            settings.schema_version
        ));
    }
    settings.sync_legacy_routing_fields();
    settings.audio_routing.validate()
}
