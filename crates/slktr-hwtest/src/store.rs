//! Files of the suite, all in one folder beside SLKTR's settings.

use crate::engine::Session;
use crate::model::{ResultRecord, utc_text};
use crate::undo::UndoEntry;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

const LOCK_FILE: &str = "lock";
const RESULTS_FILE: &str = "results.json";
const SESSION_FILE: &str = "session.json";
const UNDO_FILE: &str = "undo.json";
const COPIES_DIR: &str = "copies";
/// How many safety copies stay in `copies/`.
const KEEP_COPIES: usize = 5;

/// `equipment-tests` in SLKTR's settings folder.
pub fn default_dir() -> PathBuf {
    slktr_core::preset::config_dir().join("equipment-tests")
}

/// Holds the folder's lock while it lives, so two test windows cannot mix their results.
pub struct Store {
    dir: PathBuf,
    /// Kept open for its lock. The lock ends when this file is dropped.
    _lock: File,
    /// `library.db` in normal use; a temporary file in tests.
    library: PathBuf,
}

impl Store {
    /// Fails with a plain message when another test window is open.
    pub fn open(dir: &Path) -> Result<Self, String> {
        Self::open_with_library(dir, &slktr_core::db::LibraryDb::default_path())
    }

    /// As [`Self::open`], for another library database than SLKTR's default.
    pub fn open_with_library(dir: &Path, library: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
        let lock_path = dir.join(LOCK_FILE);
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|error| format!("could not open {}: {error}", lock_path.display()))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(format!(
                    "Another test window is already open in {}. Close it first, then run this again.",
                    dir.display()
                ));
            }
            Err(TryLockError::Error(error)) => {
                return Err(format!(
                    "Could not lock the test folder {}: {error}",
                    dir.display()
                ));
            }
        }
        let store = Self {
            dir: dir.to_path_buf(),
            _lock: lock,
            library: library.to_path_buf(),
        };
        // A damaged file is moved aside and reported before anything can overwrite it.
        store.read_json::<Vec<ResultRecord>>(RESULTS_FILE)?;
        store.read_json::<Session>(SESSION_FILE)?;
        store.read_json::<Vec<UndoEntry>>(UNDO_FILE)?;
        Ok(store)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn library_path(&self) -> &Path {
        &self.library
    }

    /// Reads one JSON file. A missing file is `None`. A damaged file is kept under another name
    /// and reported with a clear message instead of being overwritten later.
    pub(crate) fn read_json<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, String> {
        let path = self.dir.join(name);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("could not read {}: {error}", path.display())),
        };
        match serde_json::from_str(&text) {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                let kept = self.keep_damaged(name)?;
                Err(format!(
                    "{name} is damaged and could not be read ({error}). It was kept as {kept} and was not changed. Rename or remove {kept}, then run again."
                ))
            }
        }
    }

    fn keep_damaged(&self, name: &str) -> Result<String, String> {
        let source = self.dir.join(name);
        let mut kept_name = format!("{name}.damaged");
        let mut count = 1u32;
        while self.dir.join(&kept_name).exists() {
            kept_name = format!("{name}.damaged.{count}");
            count += 1;
        }
        let kept = self.dir.join(&kept_name);
        std::fs::rename(&source, &kept).map_err(|error| {
            format!(
                "{name} is damaged, and could not be kept as {}: {error}",
                kept.display()
            )
        })?;
        Ok(kept_name)
    }

    pub(crate) fn write_json<T: Serialize>(&self, name: &str, value: &T) -> Result<(), String> {
        slktr_core::preset::save_json(&self.dir.join(name), value)
    }

    pub fn session(&self) -> Result<Option<Session>, String> {
        self.read_json::<Session>(SESSION_FILE)
    }

    pub fn save_session(&self, session: Option<&Session>) -> Result<(), String> {
        // A damaged file is reported and kept under another name before anything replaces it.
        self.read_json::<Session>(SESSION_FILE)?;
        match session {
            Some(session) => self.write_json(SESSION_FILE, session),
            None => {
                let path = self.dir.join(SESSION_FILE);
                match std::fs::remove_file(&path) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(format!("could not remove {}: {error}", path.display())),
                }
            }
        }
    }

    /// Newest last. Older results stay.
    pub fn results(&self) -> Result<Vec<ResultRecord>, String> {
        Ok(self
            .read_json::<Vec<ResultRecord>>(RESULTS_FILE)?
            .unwrap_or_default())
    }

    pub fn add_result(&self, result: &ResultRecord) -> Result<(), String> {
        // Read first: a damaged file is reported and kept, never overwritten.
        let mut results = self.results()?;
        results.push(result.clone());
        self.write_json(RESULTS_FILE, &results)
    }

    /// Copies settings, mapping, MIDI presets and the library into a new dated folder, and keeps
    /// the last five. `config_dir` and `library` are given so tests never see the real ones.
    pub fn safety_copy(
        &self,
        config_dir: &Path,
        library: &Path,
        now_ms: u64,
    ) -> Result<PathBuf, String> {
        let copies = self.dir.join(COPIES_DIR);
        std::fs::create_dir_all(&copies)
            .map_err(|error| format!("could not create {}: {error}", copies.display()))?;
        let dest = unique_copy_dir(&copies, now_ms)?;
        std::fs::create_dir(&dest)
            .map_err(|error| format!("could not create {}: {error}", dest.display()))?;

        let filled = (|| -> Result<(), String> {
            for name in ["settings.json", "mapping.json", "preset.json"] {
                let source = config_dir.join(name);
                if source.is_file() {
                    std::fs::copy(&source, dest.join(name))
                        .map_err(|error| format!("could not copy {}: {error}", source.display()))?;
                }
            }
            let midi = config_dir.join("midi");
            if midi.is_dir() {
                copy_folder(&midi, &dest.join("midi"))?;
            }
            if library.is_file() {
                vacuum_copy(library, &dest.join("library.db"))?;
            }
            Ok(())
        })();

        if let Err(error) = filled {
            // Only the folder this call just made, inside copies/.
            let _ = std::fs::remove_dir_all(&dest);
            return Err(error);
        }
        prune_copies(&copies);
        Ok(dest)
    }
}

/// Copies an open or closed SQLite database, including everything in its WAL, into a new file.
fn vacuum_copy(library: &Path, dest: &Path) -> Result<(), String> {
    let conn = rusqlite::Connection::open_with_flags(
        library,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| format!("could not open {} to copy it: {error}", library.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|error| {
            format!(
                "could not set a wait time for {}: {error}",
                library.display()
            )
        })?;
    let quoted = dest.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{quoted}'"))
        .map_err(|error| format!("could not copy the library {}: {error}", library.display()))
}

fn copy_folder(source: &Path, dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest)
        .map_err(|error| format!("could not create {}: {error}", dest.display()))?;
    let entries = std::fs::read_dir(source)
        .map_err(|error| format!("could not read {}: {error}", source.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("could not read {}: {error}", source.display()))?;
        let kind = entry
            .file_type()
            .map_err(|error| format!("could not read {}: {error}", entry.path().display()))?;
        let from = entry.path();
        let to = dest.join(entry.file_name());
        if kind.is_dir() {
            copy_folder(&from, &to)?;
        } else if kind.is_file() {
            std::fs::copy(&from, &to)
                .map_err(|error| format!("could not copy {}: {error}", from.display()))?;
        }
    }
    Ok(())
}

fn copy_base_name(now_ms: u64) -> String {
    // Windows does not allow `:` in a folder name.
    let text = utc_text(now_ms / 1_000).replace(' ', "-").replace(':', "");
    let seconds = (now_ms / 1_000) % 60;
    format!("copy-{text}-{seconds:02}")
}

fn unique_copy_dir(copies: &Path, now_ms: u64) -> Result<PathBuf, String> {
    let base = copy_base_name(now_ms);
    let mut name = base.clone();
    let mut counter = 1u64;
    while copies.join(&name).exists() {
        counter += 1;
        name = format!("{base}-{counter}");
    }
    Ok(copies.join(name))
}

/// Sort key of one of our copy folders: `(date and time, counter)`. `None` for any other name.
fn copy_sort_key(name: &str) -> Option<(String, u64)> {
    let rest = name.strip_prefix("copy-")?;
    let parts: Vec<&str> = rest.split('-').collect();
    if !(parts.len() == 5 || parts.len() == 6) {
        return None;
    }
    let digits =
        |part: &str, len: usize| part.len() == len && part.bytes().all(|b| b.is_ascii_digit());
    if !(digits(parts[0], 4)
        && digits(parts[1], 2)
        && digits(parts[2], 2)
        && digits(parts[3], 4)
        && digits(parts[4], 2))
    {
        return None;
    }
    let counter = match parts.get(5) {
        Some(part) if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) => {
            part.parse().ok()?
        }
        Some(_) => return None,
        None => 1,
    };
    Some((parts[..5].join("-"), counter))
}

/// Deletes only our oldest `copy-...` folders inside `copies/`, never anything else.
fn prune_copies(copies: &Path) {
    let Ok(entries) = std::fs::read_dir(copies) else {
        return;
    };
    let mut found: Vec<(String, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some((base, counter)) = copy_sort_key(&name) else {
            continue;
        };
        found.push((base, counter, entry.path()));
    }
    found.sort_by(|a, b| (a.0.as_str(), a.1).cmp(&(b.0.as_str(), b.1)));
    while found.len() > KEEP_COPIES {
        let (_, _, oldest) = found.remove(0);
        // The path was built from `copies` and a name that passed the copy-folder check.
        if oldest.parent() == Some(copies) {
            let _ = std::fs::remove_dir_all(&oldest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Gear, Outcome, ResultRecord};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "slktr-hwtest-store-{tag}-{}-{id}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn result(id: &str, finished: &str) -> ResultRecord {
        ResultRecord {
            id: id.to_owned(),
            outcome: Outcome::Passed,
            finished: finished.to_owned(),
            gear: Gear::default(),
            steps: Vec::new(),
            note: None,
        }
    }

    #[test]
    fn a_store_is_locked_and_damaged_files_are_kept() {
        // Second lock fails with a clear message and releases on drop.
        {
            let temp = TempDir::new("lock");
            let dir = temp.path().join("tests");
            let first = Store::open(&dir).unwrap();
            let error = Store::open(&dir).err().unwrap();
            assert!(error.contains("Another test window"), "{error}");
            assert!(error.contains("Close it first"), "{error}");
            drop(first);
            let second = Store::open(&dir).unwrap();
            assert_eq!(second.dir(), dir.as_path());
        }
        // Damaged files are reported and kept under another name.
        {
            for name in [RESULTS_FILE, SESSION_FILE, UNDO_FILE] {
                let temp = TempDir::new("damaged");
                let dir = temp.path().join("tests");
                drop(Store::open(&dir).unwrap());
                let original = "{ this is not valid json";
                std::fs::write(dir.join(name), original).unwrap();
                let error = Store::open(&dir).err().unwrap();
                assert!(error.contains(name), "{error}");
                assert!(error.contains("damaged"), "{error}");
                let kept = dir.join(format!("{name}.damaged"));
                assert_eq!(std::fs::read_to_string(&kept).unwrap(), original);
                assert!(!dir.join(name).exists());
                // The next open starts clean and does not overwrite the kept file.
                let store = Store::open(&dir).unwrap();
                assert!(store.results().unwrap().is_empty());
                assert!(store.session().unwrap().is_none());
            }
        }
        // A second damaged file keeps the first kept copy.
        {
            let temp = TempDir::new("damaged-twice");
            let dir = temp.path().join("tests");
            drop(Store::open(&dir).unwrap());
            std::fs::write(dir.join(RESULTS_FILE), "first damage").unwrap();
            assert!(Store::open(&dir).is_err());
            std::fs::write(dir.join(RESULTS_FILE), "second damage").unwrap();
            assert!(Store::open(&dir).is_err());
            assert_eq!(
                std::fs::read_to_string(dir.join("results.json.damaged")).unwrap(),
                "first damage"
            );
            assert_eq!(
                std::fs::read_to_string(dir.join("results.json.damaged.1")).unwrap(),
                "second damage"
            );
        }
    }

    #[test]
    fn results_and_session_round_trip() {
        let temp = TempDir::new("roundtrip");
        let dir = temp.path().join("tests");
        let store = Store::open(&dir).unwrap();
        assert!(store.results().unwrap().is_empty());
        store.add_result(&result("A1", "2026-12-28 21:40")).unwrap();
        store.add_result(&result("A2", "2026-12-28 21:45")).unwrap();
        // Built from JSON so fields the engine adds with serde defaults stay compatible.
        let session: Session = serde_json::from_value(serde_json::json!({
            "tests": ["A1"],
            "current": 0,
            "step": 2,
            "gear": serde_json::to_value(Gear::default()).unwrap(),
            "records": [],
            "finished": []
        }))
        .unwrap();
        store.save_session(Some(&session)).unwrap();
        drop(store);

        let store = Store::open(&dir).unwrap();
        let results = store.results().unwrap();
        assert_eq!(
            results.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["A1", "A2"]
        );
        assert_eq!(store.session().unwrap(), Some(session));
        store.save_session(None).unwrap();
        assert!(store.session().unwrap().is_none());
        assert!(!dir.join(SESSION_FILE).exists());
    }

    #[test]
    fn safety_copies_are_whole_and_only_the_newest_five_stay() {
        // Safety copy copies settings midi and an open wal library whole.
        {
            use slktr_core::crate_list::CrateEntry;
            use slktr_core::db::LibraryDb;

            let temp = TempDir::new("copy");
            let config = temp.path().join("config");
            let store_dir = config.join("equipment-tests");
            std::fs::create_dir_all(config.join("midi")).unwrap();
            std::fs::write(config.join("settings.json"), "{\"settings\":1}").unwrap();
            std::fs::write(config.join("mapping.json"), "{\"mapping\":1}").unwrap();
            std::fs::write(config.join("preset.json"), "{\"preset\":1}").unwrap();
            std::fs::write(config.join("midi").join("mine.json"), "{\"midi\":1}").unwrap();

            let library = config.join("library.db");
            let mut db = LibraryDb::open(&library).unwrap();
            let first = CrateEntry::from_path(PathBuf::from("C:/music/first.wav")).unwrap();
            db.import_tracks(std::slice::from_ref(&first)).unwrap();

            // A second connection is an open WAL writer: one committed row stays in the WAL and
            // one uncommitted row is only in that writer.
            let writer = rusqlite::Connection::open(&library).unwrap();
            writer
                .busy_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            writer
            .execute_batch(
                "INSERT INTO tracks (path_key, path, in_library, title)
                 VALUES ('c:/music/second.wav', 'C:/music/second.wav', 1, 'Second');
                 BEGIN IMMEDIATE;
                 INSERT INTO tracks (path_key, path, in_library, title)
                 VALUES ('c:/music/uncommitted.wav', 'C:/music/uncommitted.wav', 1, 'Uncommitted');",
            )
            .unwrap();

            let store = Store::open_with_library(&store_dir, &library).unwrap();
            let copy = store
                .safety_copy(&config, &library, 1_798_502_340_000)
                .unwrap();
            assert!(copy.starts_with(store_dir.join("copies")));
            assert_eq!(
                std::fs::read_to_string(copy.join("settings.json")).unwrap(),
                "{\"settings\":1}"
            );
            assert_eq!(
                std::fs::read_to_string(copy.join("mapping.json")).unwrap(),
                "{\"mapping\":1}"
            );
            assert_eq!(
                std::fs::read_to_string(copy.join("preset.json")).unwrap(),
                "{\"preset\":1}"
            );
            assert_eq!(
                std::fs::read_to_string(copy.join("midi").join("mine.json")).unwrap(),
                "{\"midi\":1}"
            );

            let copied = LibraryDb::open(&copy.join("library.db")).unwrap();
            let snapshot = copied.load().unwrap();
            let paths: Vec<String> = snapshot
                .library
                .entries
                .iter()
                .map(|entry| entry.path.to_string_lossy().into_owned())
                .collect();
            assert_eq!(paths.len(), 2, "{paths:?}");
            assert!(paths.iter().any(|p| p.ends_with("first.wav")), "{paths:?}");
            assert!(paths.iter().any(|p| p.ends_with("second.wav")), "{paths:?}");
            assert!(
                !paths.iter().any(|p| p.ends_with("uncommitted.wav")),
                "{paths:?}"
            );
            drop(copied);
            drop(writer);
            drop(db);
            drop(store);
        }
        // Safety copy keeps the newest five and deletes nothing else.
        {
            let temp = TempDir::new("prune");
            let config = temp.path().join("config");
            let store_dir = config.join("equipment-tests");
            std::fs::create_dir_all(&config).unwrap();
            std::fs::write(config.join("settings.json"), "{}").unwrap();
            let library = config.join("library.db");
            let store = Store::open_with_library(&store_dir, &library).unwrap();

            let copies = store_dir.join("copies");
            std::fs::create_dir_all(copies.join("keep-me")).unwrap();
            std::fs::write(copies.join("keep-me").join("note.txt"), "keep").unwrap();
            std::fs::write(copies.join("loose.txt"), "keep").unwrap();
            let outside = config.join("outside.txt");
            std::fs::write(&outside, "keep").unwrap();

            let mut made = Vec::new();
            for step in 0..7u64 {
                let now = 1_798_502_340_000 + step * 60_000;
                made.push(store.safety_copy(&config, &library, now).unwrap());
            }
            let kept: Vec<PathBuf> = (0..7)
                .filter(|step| made[*step as usize].exists())
                .map(|step| made[step as usize].clone())
                .collect();
            assert_eq!(kept.len(), KEEP_COPIES, "{kept:?}");
            assert!(!made[0].exists());
            assert!(!made[1].exists());
            assert!(made[2].exists());
            assert!(made[6].exists());
            assert!(copies.join("keep-me").join("note.txt").exists());
            assert!(copies.join("loose.txt").exists());
            assert!(outside.exists());
        }
    }
}
