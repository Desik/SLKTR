//! Writing to the drive: always to a temporary file that is checked, then renamed.

use super::manifest::Manifest;
use super::{UsbStop, manifest, place};
use flate2::Crc;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const WORK: &str = "SLKTR/.partial";
const MARK: &str = "SLKTR/.partial/run.txt";
const CHUNK: usize = 1024 * 1024;
/// Asking the system which drive it is starts a program, so not for every file.
const ASK_AGAIN: Duration = Duration::from_secs(5);

/// Why one file was not copied.
pub(super) enum Fault {
    /// The run ends here.
    Stop(UsbStop),
    /// Only this file. The others go on.
    File(String),
}

impl From<UsbStop> for Fault {
    fn from(stop: UsbStop) -> Self {
        Self::Stop(stop)
    }
}

/// A drive that this run may write to, and proof that it is still the same one.
pub(super) struct Target<'a> {
    root: PathBuf,
    id: String,
    /// Another drive that gets the letter does not have it.
    mark: String,
    asked: Instant,
    identity: &'a dyn Fn(&Path) -> Option<String>,
    cancelled: &'a dyn Fn() -> bool,
    next: u32,
}

impl<'a> Target<'a> {
    /// Nothing is written before the drive has shown its ID.
    pub fn open(
        root: &Path,
        id: &str,
        identity: &'a dyn Fn(&Path) -> Option<String>,
        cancelled: &'a dyn Fn() -> bool,
    ) -> Result<Self, UsbStop> {
        let mut target = Self {
            root: root.to_owned(),
            id: id.to_owned(),
            mark: format!("{:032x}", random()),
            asked: Instant::now(),
            identity,
            cancelled,
            next: 0,
        };
        target.ask()?;
        target.folder(WORK).map_err(|fault| target.explain(fault))?;
        target.remove_left_over();
        let mark = place(root, MARK);
        // A link or anything else that SLKTR did not make is never written through.
        match mark.symlink_metadata() {
            Ok(found) if found.is_file() => {
                // A leftover from a run that stopped. It is in SLKTR's own work folder.
                fs::remove_file(&mark).map_err(|error| target.stop(&error))?;
            }
            Ok(_) => {
                return Err(UsbStop::Failed(
                    "Something else is in SLKTR's work folder on the drive. Nothing was changed."
                        .into(),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(target.stop(&error)),
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&mark)
            .map_err(|error| target.stop(&error))?;
        file.write_all(target.mark.as_bytes())
            .map_err(|error| target.stop(&error))?;
        let _ = file.sync_all();
        drop(file);
        Ok(target)
    }

    fn ask(&mut self) -> Result<(), UsbStop> {
        let found = (self.identity)(&self.root);
        self.asked = Instant::now();
        match found {
            Some(id) if id == self.id => Ok(()),
            Some(_) => Err(UsbStop::OtherDrive),
            None if self.root.is_dir() => Err(UsbStop::OtherDrive),
            None => Err(UsbStop::Removed),
        }
    }

    /// Call this right before anything changes on the drive.
    pub fn check(&mut self) -> Result<(), UsbStop> {
        if (self.cancelled)() {
            return Err(UsbStop::Cancelled);
        }
        let mark = place(&self.root, MARK);
        let is_file = mark.symlink_metadata().is_ok_and(|found| found.is_file());
        let kept = is_file
            .then(|| fs::read(&mark).ok())
            .flatten()
            .is_some_and(|bytes| bytes == self.mark.as_bytes());
        if !kept {
            self.ask()?;
            // The right drive, but its folder was taken away.
            return Err(UsbStop::Removed);
        }
        if self.asked.elapsed() > ASK_AGAIN {
            self.ask()?;
        }
        Ok(())
    }

    /// What an error on the drive means.
    fn stop(&self, error: &io::Error) -> UsbStop {
        match (self.identity)(&self.root) {
            None => return UsbStop::Removed,
            Some(id) if id != self.id => return UsbStop::OtherDrive,
            Some(_) => {}
        }
        match error.kind() {
            io::ErrorKind::StorageFull => UsbStop::Full,
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                UsbStop::NotWritable
            }
            _ => UsbStop::Failed(error.to_string()),
        }
    }

    fn explain(&self, fault: Fault) -> UsbStop {
        match fault {
            Fault::Stop(stop) => stop,
            Fault::File(reason) => UsbStop::Failed(reason),
        }
    }

    /// Makes the folders of `path`. Never goes through a link, which could lead off the drive.
    pub fn folder(&self, path: &str) -> Result<(), Fault> {
        let mut at = self.root.clone();
        for part in path.split('/') {
            at.push(part);
            match at.symlink_metadata() {
                Ok(found) if found.is_dir() => {}
                Ok(_) => {
                    return Err(Fault::File(format!("{} is not a folder", at.display())));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir(&at).map_err(|error| self.stop(&error))?;
                }
                Err(error) => return Err(self.stop(&error).into()),
            }
        }
        Ok(())
    }

    /// Only files that a run before this one left behind.
    fn remove_left_over(&self) {
        let Ok(entries) = fs::read_dir(place(&self.root, WORK)) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let ours = name.to_str().is_some_and(|name| {
                name.strip_suffix(".part")
                    .is_some_and(|number| number.bytes().all(|b| b.is_ascii_digit()))
            });
            if ours && entry.file_type().is_ok_and(|kind| kind.is_file()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Writes `source` to `path`. `before` looks at the place one last time. Returns the size and
    /// checksum.
    pub fn put(
        &mut self,
        source: &mut dyn Read,
        path: &str,
        progress: &mut dyn FnMut(u64),
        before: &dyn Fn(&Path) -> Result<(), String>,
    ) -> Result<(u64, u32), Fault> {
        self.check()?;
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        self.folder(folder)?;
        self.next += 1;
        let partial = Partial(place(&self.root, &format!("{WORK}/{}.part", self.next)));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial.0)
            .map_err(|error| self.stop(&error))?;
        let mut buffer = vec![0; CHUNK];
        let mut sum = Crc::new();
        let mut size = 0u64;
        loop {
            if (self.cancelled)() {
                return Err(UsbStop::Cancelled.into());
            }
            let count = match source.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(Fault::File(format!("could not be read: {error}"))),
            };
            file.write_all(&buffer[..count])
                .map_err(|error| self.stop(&error))?;
            sum.update(&buffer[..count]);
            size += count as u64;
            progress(count as u64);
        }
        file.sync_all().map_err(|error| self.stop(&error))?;
        drop(file);
        let made = (size, sum.sum());
        let back = File::open(&partial.0)
            .and_then(|mut file| checksum(&mut file, self.cancelled))
            .map_err(|error| self.stop(&error))?;
        if (self.cancelled)() {
            return Err(UsbStop::Cancelled.into());
        }
        if back != made {
            return Err(UsbStop::Failed("The drive did not keep what was written.".into()).into());
        }
        self.check()?;
        let target = place(&self.root, path);
        if target
            .symlink_metadata()
            .is_ok_and(|found| !found.is_file())
        {
            return Err(Fault::File("something else has this name".into()));
        }
        before(&target).map_err(Fault::File)?;
        fs::rename(&partial.0, &target).map_err(|error| self.stop(&error))?;
        Ok(made)
    }

    pub fn stopped(&self) -> bool {
        (self.cancelled)()
    }

    pub fn save(&mut self, manifest: &mut Manifest) -> Result<(), Fault> {
        let bytes = manifest.bytes();
        // Also after CANCEL, so that the next run knows what is there.
        let cancelled = std::mem::replace(&mut self.cancelled, &|| false);
        let saved = self.put(&mut bytes.as_slice(), manifest::FILE, &mut |_| {}, &|_| {
            Ok(())
        });
        self.cancelled = cancelled;
        saved.map(drop)
    }

    /// Takes the working folder away again.
    pub fn close(mut self) {
        self.cancelled = &|| false;
        if self.check().is_ok() {
            let _ = fs::remove_file(place(&self.root, MARK));
            let _ = fs::remove_dir(place(&self.root, WORK));
        }
    }
}

/// Goes away unless it was moved into place.
struct Partial(PathBuf);

impl Drop for Partial {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Size and checksum. Ends early after a cancel, and the answer is then of no use.
pub(super) fn checksum(
    source: &mut dyn Read,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<(u64, u32)> {
    let mut buffer = vec![0; CHUNK];
    let mut sum = Crc::new();
    let mut size = 0;
    while !cancelled() {
        match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                sum.update(&buffer[..count]);
                size += count as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok((size, sum.sum()))
}

pub(super) fn random() -> u128 {
    use std::hash::{BuildHasher, RandomState};
    let half = || u128::from(RandomState::new().hash_one(std::time::SystemTime::now()));
    half() << 64 | half()
}
