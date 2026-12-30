//! Stops a crashing ASIO driver from trapping SLKTR in a crash loop at launch.
//!
//! ASIO drivers run inside this process. Before a saved driver is loaded at launch, it is written
//! to a small start file, which is removed once the driver really plays. If the file is still
//! there at the next launch, that driver never got so far. SLKTR then records it as skipped and
//! starts on System Default, at this launch and every later one, until the user applies an output.
//!
//! The start file stays locked while the driver starts. The system releases the lock when a
//! process ends, however it ends, so a second SLKTR that is just starting is not mistaken for a
//! crash.

use slktr_core::audio::routing::DeviceRef;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const START_FILE: &str = "asio_starting.lock";
const SKIPPED_FILE: &str = "asio_skipped.lock";
/// Sound the driver must have asked for before it counts as started.
pub(crate) const PROVEN_AFTER: Duration = Duration::from_millis(500);
/// How long to wait for another SLKTR that may be recording a crash right now.
const LOCK_TRIES: u32 = 40;
const LOCK_WAIT: Duration = Duration::from_millis(25);

/// What to do with the saved ASIO driver at this launch.
pub(crate) enum Launch {
    /// Load it. The guard, if any, must be kept until the driver plays.
    Start(Option<StartGuard>),
    /// An earlier launch ended while starting this driver, and the user has not retried it.
    Skip,
}

/// The file of one start attempt. Dropping the guard removes it.
pub(crate) struct StartGuard {
    path: PathBuf,
    /// Held for its lock. `None` once released.
    file: Option<File>,
}

impl Drop for StartGuard {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            remove_start_file(&self.path, file);
        }
    }
}

/// Empties the file before its lock goes, so no other SLKTR can read a finished start as a crash.
fn remove_start_file(path: &Path, file: File) {
    let _ = file.set_len(0);
    if std::fs::remove_file(path).is_err() {
        // Some file systems want it closed first.
        drop(file);
        let _ = std::fs::remove_file(path);
    }
}

/// Decides whether `driver` may load, and records the attempt in `dir`.
///
/// Trouble with the files never blocks a launch: the driver then starts without a guard.
pub(crate) fn begin(dir: &Path, driver: &DeviceRef) -> Launch {
    if is_skipped(dir, driver) {
        return Launch::Skip;
    }
    match try_begin(dir, driver) {
        Ok(launch) => launch,
        Err(error) => {
            eprintln!("slktr audio: no ASIO start guard: {error}");
            Launch::Start(None)
        }
    }
}

fn try_begin(dir: &Path, driver: &DeviceRef) -> std::io::Result<Launch> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(START_FILE);
    for _ in 0..LOCK_TRIES {
        let opened = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path);
        let (mut file, writable) = match opened {
            Ok(file) => (file, true),
            // A record that cannot be changed can still tell about a crash.
            Err(error) => (File::open(&path).map_err(|_| error)?, false),
        };
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                std::thread::sleep(LOCK_WAIT);
                if is_skipped(dir, driver) {
                    return Ok(Launch::Skip);
                }
                continue;
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
        if !path.exists() {
            // The other SLKTR removed it between our open and our lock.
            if is_skipped(dir, driver) {
                return Ok(Launch::Skip);
            }
            continue;
        }
        let mut record = Vec::new();
        file.read_to_end(&mut record)?;
        if !record.is_empty() {
            // A damaged record can only be about the driver that is saved.
            let failed = parse(&record).unwrap_or_else(|| driver.clone());
            let recorded = record_skipped(dir, &failed);
            if same_driver(&failed, driver) {
                match recorded {
                    Ok(()) => remove_start_file(&path, file),
                    // The start file stays, so the next launch skips the driver too.
                    Err(error) => eprintln!("slktr audio: could not record the skip: {error}"),
                }
                return Ok(Launch::Skip);
            }
        }
        if !writable {
            return Ok(Launch::Start(None));
        }
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&serde_json::to_vec(driver)?)?;
        // It must be on disk before the driver can take the process down.
        file.sync_all()?;
        return Ok(Launch::Start(Some(StartGuard {
            path,
            file: Some(file),
        })));
    }
    // Another SLKTR is starting its driver right now.
    Ok(Launch::Start(None))
}

fn parse(record: &[u8]) -> Option<DeviceRef> {
    serde_json::from_slice::<DeviceRef>(record)
        .ok()
        .filter(|driver| {
            !driver.name.trim().is_empty() || driver.id.as_deref().is_some_and(|id| !id.is_empty())
        })
}

fn same_driver(a: &DeviceRef, b: &DeviceRef) -> bool {
    a.matches(b.id.as_deref(), &b.name)
}

/// Whether `driver` is recorded as skipped. A record that cannot be read counts for any driver:
/// starting without ASIO is safe, and the user can still apply it.
fn is_skipped(dir: &Path, driver: &DeviceRef) -> bool {
    match std::fs::read(dir.join(SKIPPED_FILE)) {
        Ok(record) => parse(&record).is_none_or(|skipped| same_driver(&skipped, driver)),
        Err(error) => !matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory),
    }
}

/// Writes the record beside its final place first, so a crash cannot leave half of it.
fn record_skipped(dir: &Path, driver: &DeviceRef) -> std::io::Result<()> {
    let temporary = dir.join(format!("{SKIPPED_FILE}.{}.tmp", std::process::id()));
    let written = File::create(&temporary).and_then(|mut file| {
        file.write_all(&serde_json::to_vec(driver)?)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, dir.join(SKIPPED_FILE))
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

fn clear_skipped(dir: &Path) {
    if let Err(error) = std::fs::remove_file(dir.join(SKIPPED_FILE))
        && error.kind() != ErrorKind::NotFound
    {
        eprintln!("slktr audio: could not clear the skipped ASIO driver: {error}");
    }
    // Left behind when the skip could not be recorded. A locked one belongs to a running start.
    let path = dir.join(START_FILE);
    if let Ok(file) = OpenOptions::new().read(true).write(true).open(&path)
        && file.try_lock().is_ok()
    {
        remove_start_file(&path, file);
    }
}

/// Forgets a skipped driver after the user applied an output and SLKTR survived it.
#[derive(Default)]
pub(crate) struct SkipReset {
    /// The settings folder. `None` in headless runs and tests, which have no record.
    dir: Option<PathBuf>,
    /// Rendered seconds when the user applied the output.
    applied_at: Option<f64>,
}

impl SkipReset {
    pub(crate) fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            applied_at: None,
        }
    }

    pub(crate) fn applied(&mut self, rendered_seconds: f64) {
        self.applied_at = Some(rendered_seconds);
    }

    pub(crate) fn is_pending(&self) -> bool {
        self.applied_at.is_some()
    }

    /// Clears the record once an applied ASIO driver has really played, or at once when the
    /// output is not ASIO. Until then a crash leaves the driver skipped.
    pub(crate) fn settle(&mut self, plays_asio: bool, rendered_seconds: f64) {
        let Some(applied_at) = self.applied_at else {
            return;
        };
        if plays_asio && rendered_seconds - applied_at < PROVEN_AFTER.as_secs_f64() {
            return;
        }
        self.applied_at = None;
        if let Some(dir) = &self.dir {
            clear_skipped(dir);
        }
    }
}

/// Leaves `dir` as it is after a launch that skipped a crashed driver. Returns the record.
#[cfg(test)]
pub(crate) fn skip_for_test(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    record_skipped(dir, &DeviceRef::with_id("asionew:1", "Studio ASIO")).unwrap();
    dir.join(SKIPPED_FILE)
}

/// The status line after a skipped driver.
pub(crate) fn skipped_notice(driver: &str) -> String {
    format!(
        "SLKTR closed unexpectedly while starting {driver}, so it uses System Default. To try ASIO again, open the audio settings and press APPLY."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("slktr-asio-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }

        /// A folder as a crash during the start of `driver` leaves it.
        fn crashed(name: &str, driver: &DeviceRef) -> Self {
            let dir = Self::new(name);
            std::fs::create_dir_all(&dir.0).unwrap();
            std::fs::write(dir.start(), serde_json::to_vec(driver).unwrap()).unwrap();
            dir
        }

        fn start(&self) -> PathBuf {
            self.0.join(START_FILE)
        }

        fn skipped(&self) -> PathBuf {
            self.0.join(SKIPPED_FILE)
        }

        fn skips(&self, driver: &DeviceRef) -> bool {
            matches!(begin(&self.0, driver), Launch::Skip)
        }

        fn starts(&self, driver: &DeviceRef) -> bool {
            matches!(begin(&self.0, driver), Launch::Start(Some(_)))
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn studio() -> DeviceRef {
        DeviceRef::with_id("asionew:1", "Studio ASIO")
    }

    #[test]
    fn driver_skip_lasts_until_an_output_is_applied() {
        // A clean start records the driver and removes it again.
        {
            let dir = Dir::new("clean");
            for _ in 0..2 {
                let Launch::Start(Some(guard)) = begin(&dir.0, &studio()) else {
                    panic!("a clean launch starts the driver");
                };
                assert!(std::fs::metadata(dir.start()).unwrap().len() > 0);
                // A second SLKTR starting now is not a crash, and must not remove our record.
                assert!(matches!(begin(&dir.0, &studio()), Launch::Start(None)));
                assert!(dir.start().exists());
                drop(guard);
                assert!(!dir.start().exists());
                assert!(!dir.skipped().exists());
            }
        }

        // A crashed driver stays skipped until the user applies an output.
        {
            let dir = Dir::crashed("sticky", &studio());
            assert!(dir.skips(&studio()), "first launch after the crash");
            assert!(!dir.start().exists());
            assert!(dir.skipped().exists());
            for _ in 0..3 {
                assert!(dir.skips(&studio()), "every later launch");
            }

            // APPLY on the driver itself: a crash before it plays must leave it skipped.
            let mut reset = SkipReset::new(Some(dir.0.clone()));
            reset.settle(true, 90.0);
            assert!(dir.skips(&studio()), "nothing was applied yet");
            reset.applied(100.0);
            reset.settle(true, 100.2);
            assert!(reset.is_pending() && dir.skips(&studio()));
            reset.settle(true, 100.6);
            assert!(!reset.is_pending() && !dir.skipped().exists());
            assert!(dir.starts(&studio()));
        }

        // Applying another output clears the skip at once.
        {
            let dir = Dir::crashed("switch", &studio());
            assert!(dir.skips(&studio()));
            let mut reset = SkipReset::new(Some(dir.0.clone()));
            reset.applied(3.0);
            reset.settle(false, 3.0);
            assert!(dir.starts(&studio()));
        }
    }

    #[test]
    fn unclear_or_unwritable_records_fail_safe() {
        // Drivers are told apart by id and not by name.
        {
            let dir = Dir::crashed("identity", &studio());
            assert!(dir.skips(&studio()));
            assert!(dir.skips(&DeviceRef::with_id("asionew:1", "Renamed")));
            let twin = DeviceRef::with_id("asionew:2", "Studio ASIO");
            assert!(dir.starts(&twin), "another driver is not blocked");
            assert!(dir.skips(&studio()), "and does not clear the skip");

            // A crash record of one driver does not block another one either, but is not lost.
            let dir = Dir::crashed("identity-start", &studio());
            assert!(dir.starts(&twin));
            assert!(dir.skips(&studio()));
        }

        // Damaged records skip the driver until an output is applied.
        {
            for damage in ["", "  ", "{\"name\":", "{\"name\":\"\"}", "Studio ASIO"] {
                let dir = Dir::new("damaged");
                std::fs::create_dir_all(&dir.0).unwrap();
                std::fs::write(dir.skipped(), damage).unwrap();
                assert!(dir.skips(&studio()), "{damage:?}");
                let mut reset = SkipReset::new(Some(dir.0.clone()));
                reset.applied(0.0);
                reset.settle(false, 0.0);
                assert!(dir.starts(&studio()), "{damage:?}");

                // An empty start file means that the driver was not loaded yet.
                std::fs::write(dir.start(), damage).unwrap();
                assert_eq!(dir.skips(&studio()), !damage.is_empty(), "{damage:?}");
            }
        }

        // A skip that cannot be recorded keeps the crash record.
        {
            let dir = Dir::crashed("unrecorded", &studio());
            // A folder in its place makes the final rename fail.
            std::fs::create_dir_all(dir.skipped().join("in the way")).unwrap();
            let Ok(Launch::Skip) = try_begin(&dir.0, &studio()) else {
                panic!("the crash is still known");
            };
            assert!(dir.start().exists());
            std::fs::remove_dir_all(dir.skipped()).unwrap();
            assert!(dir.skips(&studio()));

            // Applying clears a crash record that stayed behind as well.
            std::fs::write(dir.start(), "left behind").unwrap();
            let mut reset = SkipReset::new(Some(dir.0.clone()));
            reset.applied(0.0);
            reset.settle(false, 0.0);
            assert!(dir.starts(&studio()));
        }

        // A folder that cannot be written does not block the start.
        {
            let dir = Dir::new("blocked");
            std::fs::write(&dir.0, "a file where the folder should be").unwrap();
            assert!(matches!(begin(&dir.0, &studio()), Launch::Start(None)));
            std::fs::remove_file(&dir.0).unwrap();
        }
    }

    #[test]
    fn launches_at_the_same_time_after_a_crash_all_skip() {
        let dir = Dir::crashed("together", &studio());
        std::thread::scope(|scope| {
            let launches: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| dir.skips(&studio())))
                .collect();
            for launch in launches {
                assert!(launch.join().unwrap());
            }
        });
        assert!(dir.skips(&studio()));
    }
}
