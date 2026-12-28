//! Stops a crashing ASIO driver from trapping SLKTR in a crash loop at launch.
//!
//! ASIO drivers run inside this process. Before a saved driver is loaded at launch, its name goes
//! into a small file, which is removed once the driver really plays. If the file is still there at
//! the next launch, that driver never got so far: SLKTR then starts on System Default and says so.
//!
//! The file stays locked while the driver starts. The system releases the lock when a process
//! ends, however it ends, so a second SLKTR that is just starting is not mistaken for a crash.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const FILE_NAME: &str = "asio_starting.lock";
/// Sound the driver must have asked for before it counts as started.
pub(crate) const PROVEN_AFTER: Duration = Duration::from_millis(500);

/// What to do with the saved ASIO driver at this launch.
pub(crate) enum Launch {
    /// Load it. The guard, if any, must be kept until the driver plays.
    Start(Option<StartGuard>),
    /// The last launch ended while starting this driver.
    Skip(String),
}

/// The file of one start attempt. Dropping the guard removes it.
pub(crate) struct StartGuard {
    path: PathBuf,
    /// Held for its lock. `None` once released.
    file: Option<File>,
}

impl Drop for StartGuard {
    fn drop(&mut self) {
        // Closing first releases the lock, which Windows wants before the file can go.
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Checks for a failed start in `dir`, and otherwise records that `driver` is about to load.
///
/// Trouble with the file never blocks a launch: the driver then starts without a guard.
pub(crate) fn begin(dir: &Path, driver: &str) -> Launch {
    match try_begin(dir, driver) {
        Ok(launch) => launch,
        Err(error) => {
            eprintln!("slktr audio: no ASIO start guard: {error}");
            Launch::Start(None)
        }
    }
}

fn try_begin(dir: &Path, driver: &str) -> std::io::Result<Launch> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(FILE_NAME);
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    match file.try_lock() {
        Ok(()) => {}
        // Another SLKTR is starting its driver right now.
        Err(TryLockError::WouldBlock) => return Ok(Launch::Start(None)),
        Err(TryLockError::Error(error)) => return Err(error),
    }
    let mut failed = Vec::new();
    file.read_to_end(&mut failed)?;
    if !failed.is_empty() {
        // One warning per failed start: removing the file lets the next launch try again.
        drop(StartGuard {
            path,
            file: Some(file),
        });
        let name = String::from_utf8_lossy(&failed).trim().to_owned();
        return Ok(Launch::Skip(if name.is_empty() {
            driver.to_owned()
        } else {
            name
        }));
    }
    let name = if driver.trim().is_empty() {
        "ASIO"
    } else {
        driver
    };
    file.seek(SeekFrom::Start(0))?;
    file.write_all(name.as_bytes())?;
    // It must be on disk before the driver can take the process down.
    file.sync_all()?;
    Ok(Launch::Start(Some(StartGuard {
        path,
        file: Some(file),
    })))
}

/// The status line after a skipped driver.
pub(crate) fn skipped_notice(driver: &str) -> String {
    format!(
        "SLKTR closed unexpectedly while starting {driver}, so it uses System Default now. To try ASIO again, open the audio settings and press APPLY."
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

        fn file(&self) -> PathBuf {
            self.0.join(FILE_NAME)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_clean_start_records_the_driver_and_removes_it_again() {
        let dir = Dir::new("clean");
        for _ in 0..2 {
            let Launch::Start(Some(guard)) = begin(&dir.0, "Studio ASIO") else {
                panic!("a clean launch starts the driver");
            };
            assert_eq!(std::fs::metadata(dir.file()).unwrap().len(), 11);
            // A second SLKTR starting now is not a crash, and must not remove our record.
            assert!(matches!(begin(&dir.0, "Other"), Launch::Start(None)));
            assert!(dir.file().exists());
            drop(guard);
            assert!(!dir.file().exists());
        }
    }

    #[test]
    fn a_left_over_record_skips_the_driver_once_and_names_it() {
        let dir = Dir::new("crash");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.file(), "Studio ASIO").unwrap();
        let Launch::Skip(driver) = begin(&dir.0, "Studio ASIO") else {
            panic!("a left-over record must skip ASIO");
        };
        assert!(skipped_notice(&driver).contains("Studio ASIO"));
        assert!(!dir.file().exists());
        assert!(matches!(
            begin(&dir.0, "Studio ASIO"),
            Launch::Start(Some(_))
        ));
    }

    #[test]
    fn a_folder_that_cannot_be_written_does_not_block_the_start() {
        let dir = Dir::new("blocked");
        std::fs::write(&dir.0, "a file where the folder should be").unwrap();
        assert!(matches!(begin(&dir.0, "Studio ASIO"), Launch::Start(None)));
        std::fs::remove_file(&dir.0).unwrap();
    }
}
