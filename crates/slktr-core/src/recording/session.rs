//! The files of one take and their life: capture, checkpoint, save, discard and recovery.
//!
//! ```text
//! <manifest_dir>/<id>.json             what the take is, and how far it is safe
//! <manifest_dir>/<id>.lock             held while a SLKTR process owns the take
//! <audio_dir>/slktr-recording-<id>.wav
//! ```

use super::TakeFormat;
use super::wav::{self, TakeWriter};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MANIFEST_VERSION: u32 = 1;
const COPY_BYTES: usize = 1024 * 1024;
/// A real manifest is far smaller.
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum State {
    #[default]
    Capturing,
    Finished,
}

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    id: String,
    audio: PathBuf,
    format: TakeFormat,
    #[serde(default)]
    channel_labels: Vec<String>,
    #[serde(default)]
    data_offset: u64,
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    durable_frames: u64,
    #[serde(default)]
    lost_frames: u64,
    #[serde(default)]
    gaps: u64,
    #[serde(default)]
    state: State,
    #[serde(default)]
    started_unix: u64,
}

/// Where a new take goes.
pub struct NewTake {
    /// SLKTR's own folder. It is created when it is missing.
    pub manifest_dir: PathBuf,
    /// The user's folder, which must exist, or the same as `manifest_dir`.
    pub audio_dir: PathBuf,
    pub format: TakeFormat,
}

/// A take that is being recorded.
pub struct ActiveTake {
    writer: TakeWriter<File>,
    manifest: Manifest,
    manifest_path: PathBuf,
    lock_path: PathBuf,
    id: [u8; 16],
    lock: File,
}

/// A take on disk that waits to be saved or discarded.
pub struct StoredTake {
    manifest_path: PathBuf,
    lock_path: PathBuf,
    audio_path: PathBuf,
    id: [u8; 16],
    format: TakeFormat,
    data_offset: u64,
    frames: u64,
    lost: u64,
    recovered: bool,
    /// The header on disk cannot be trusted, so a save writes a new one.
    rebuild_header: bool,
    /// Keeps other SLKTR processes away until the take is dropped.
    _lock: File,
}

fn io_message(error: &io::Error) -> String {
    use io::ErrorKind as Kind;
    match error.kind() {
        Kind::StorageFull | Kind::QuotaExceeded => "The drive is full.".into(),
        Kind::FileTooLarge => {
            "This drive cannot hold a file this large. Drives with the FAT32 format stop at 4 GB."
                .into()
        }
        Kind::NotFound
        | Kind::NotConnected
        | Kind::NetworkDown
        | Kind::NetworkUnreachable
        | Kind::HostUnreachable
        | Kind::StaleNetworkFileHandle => "The drive or folder is not available.".into(),
        Kind::PermissionDenied | Kind::ReadOnlyFilesystem => {
            "SLKTR may not write to this folder.".into()
        }
        _ => format!("The recording file could not be used: {error}."),
    }
}

/// Unique across takes, processes and runs.
fn new_id() -> [u8; 16] {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos() as u64);
    let mut id = [0; 16];
    id[..8].copy_from_slice(&nanos.to_be_bytes());
    id[8..12].copy_from_slice(&std::process::id().to_be_bytes());
    id[12..].copy_from_slice(&COUNTER.fetch_add(1, Ordering::Relaxed).to_be_bytes());
    id
}

fn hex(id: [u8; 16]) -> String {
    format!("{:032x}", u128::from_be_bytes(id))
}

fn parse_id(text: &str) -> Option<[u8; 16]> {
    let id = u128::from_str_radix(text, 16).ok()?.to_be_bytes();
    (hex(id) == text).then_some(id)
}

fn audio_name(id: &str) -> String {
    format!("slktr-recording-{id}.wav")
}

fn channel_labels(channels: u16) -> Vec<String> {
    let names: &[&str] = match channels {
        2 => &["Master L", "Master R"],
        6 => &[
            "Master L",
            "Master R",
            "Music Only L",
            "Music Only R",
            "Mic/Vocal L",
            "Mic/Vocal R",
        ],
        _ => return (1..=channels).map(|n| format!("Channel {n}")).collect(),
    };
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
}

/// A crash leaves the old manifest or the new one, never half of one.
fn write_manifest(path: &Path, manifest: &Manifest) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(manifest)?;
    let temp = path.with_extension("json.tmp");
    let write = || -> io::Result<()> {
        let mut file = File::create(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

impl ActiveTake {
    /// The header and the manifest are on disk when this returns.
    pub fn create(new: NewTake) -> Result<Self, String> {
        let format = new.format;
        if !format.is_usable() {
            return Err("This audio format cannot be recorded.".into());
        }
        fs::create_dir_all(&new.manifest_dir).map_err(|e| io_message(&e))?;
        if !new.audio_dir.is_dir() {
            return Err("The drive or folder is not available.".into());
        }
        // A relative path would point elsewhere after a restart.
        let manifest_dir = std::path::absolute(&new.manifest_dir).map_err(|e| io_message(&e))?;
        let audio_dir = std::path::absolute(&new.audio_dir).map_err(|e| io_message(&e))?;

        let id = new_id();
        let name = hex(id);
        let manifest_path = manifest_dir.join(format!("{name}.json"));
        let lock_path = manifest_dir.join(format!("{name}.lock"));
        let audio_path = audio_dir.join(audio_name(&name));

        let lock = new_file(&lock_path).map_err(|e| io_message(&e))?;
        let mut made_audio = false;
        let opened = (|| -> io::Result<(TakeWriter<File>, Manifest)> {
            lock.try_lock()
                .map_err(|_| io::Error::other("the take could not be locked"))?;
            let file = new_file(&audio_path)?;
            made_audio = true;
            let writer = TakeWriter::new(file, format, id)?;
            writer.sink().sync_data()?;
            let manifest = Manifest {
                version: MANIFEST_VERSION,
                id: name.clone(),
                audio: audio_path.clone(),
                format,
                channel_labels: channel_labels(format.channels),
                data_offset: wav::data_offset(format),
                revision: 0,
                durable_frames: 0,
                lost_frames: 0,
                gaps: 0,
                state: State::Capturing,
                started_unix: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |time| time.as_secs()),
            };
            write_manifest(&manifest_path, &manifest)?;
            Ok((writer, manifest))
        })();
        match opened {
            Ok((writer, manifest)) => Ok(Self {
                writer,
                manifest,
                manifest_path,
                lock_path,
                id,
                lock,
            }),
            Err(error) => {
                // Only the files that this call made, and they hold no audio.
                if made_audio {
                    let _ = fs::remove_file(&audio_path);
                }
                let _ = fs::remove_file(&lock_path);
                Err(io_message(&error))
            }
        }
    }

    pub fn audio_path(&self) -> &Path {
        &self.manifest.audio
    }

    /// Adds interleaved samples, in whole frames.
    pub fn write(&mut self, samples: &[f32]) -> Result<(), String> {
        if !samples
            .len()
            .is_multiple_of(usize::from(self.manifest.format.channels))
        {
            return Err("The recording received part of a frame.".into());
        }
        self.writer.write(samples).map_err(|e| io_message(&e))
    }

    /// Adds silence for lost frames, so that the take keeps its timing.
    pub fn write_gap(&mut self, frames: u64) -> Result<(), String> {
        if frames == 0 {
            return Ok(());
        }
        self.manifest.lost_frames = self.manifest.lost_frames.saturating_add(frames);
        self.manifest.gaps += 1;
        self.writer.write_gap(frames).map_err(|e| io_message(&e))
    }

    /// Makes what was recorded so far safe against a crash.
    pub fn checkpoint(&mut self) -> Result<(), String> {
        let result = (|| -> io::Result<()> {
            self.writer.flush()?;
            self.writer.update_header()?;
            // The manifest must never promise more than the drive holds.
            self.writer.sink().sync_data()?;
            self.manifest.durable_frames = self.writer.frames();
            self.manifest.revision += 1;
            write_manifest(&self.manifest_path, &self.manifest)
        })();
        result.map_err(|e| io_message(&e))
    }

    /// Closes the file. The take is returned even when something failed.
    pub fn finish(self) -> (StoredTake, Option<String>) {
        let Self {
            mut writer,
            mut manifest,
            manifest_path,
            lock_path,
            id,
            lock,
        } = self;
        let flushed = writer.flush();
        let header = writer
            .update_header()
            .and_then(|()| writer.sink().sync_data());
        let rebuild_header = header.is_err();
        let frames = writer.frames();
        drop(writer);

        manifest.state = State::Finished;
        manifest.durable_frames = frames;
        manifest.revision += 1;
        let listed = write_manifest(&manifest_path, &manifest);
        let error = flushed
            .and(header)
            .and(listed)
            .err()
            .map(|e| io_message(&e));

        let take = StoredTake {
            manifest_path,
            lock_path,
            audio_path: manifest.audio,
            id,
            format: manifest.format,
            data_offset: manifest.data_offset,
            frames,
            lost: manifest.lost_frames,
            recovered: false,
            rebuild_header,
            _lock: lock,
        };
        (take, error)
    }

    /// Ends the take as a crash would, after the audio reached the file.
    #[cfg(test)]
    fn crash(mut self) {
        self.writer.flush().unwrap();
    }
}

impl StoredTake {
    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn seconds(&self) -> f64 {
        self.frames as f64 / f64::from(self.format.sample_rate)
    }

    pub fn format(&self) -> TakeFormat {
        self.format
    }

    pub fn lost_frames(&self) -> u64 {
        self.lost
    }

    /// Whether the take comes from an earlier run.
    pub fn recovered(&self) -> bool {
        self.recovered
    }

    pub fn audio_path(&self) -> &Path {
        &self.audio_path
    }

    fn data_bytes(&self) -> u64 {
        self.frames * self.format.frame_bytes()
    }

    /// Whether the file at `path` is exactly this take with a correct header.
    fn is_exact(&self, path: &Path) -> bool {
        let Ok(mut file) = File::open(path) else {
            return false;
        };
        let Ok(length) = file.metadata().map(|data| data.len()) else {
            return false;
        };
        wav::read_header(&mut file).is_ok_and(|info| {
            info.take_id == Some(self.id)
                && info.format == self.format
                && info.data_offset == self.data_offset
                && info.data_bytes == self.data_bytes()
                && length == self.data_offset + self.data_bytes()
        })
    }

    /// Whether `destination` is the take's own file under any name. Saving there would end with
    /// the only copy deleted.
    fn is_own_file(&self, destination: &Path) -> bool {
        if destination == self.audio_path {
            return true;
        }
        if let (Ok(a), Ok(b)) = (
            fs::canonicalize(destination),
            fs::canonicalize(&self.audio_path),
        ) && a == b
        {
            return true;
        }
        // Two routes to one folder, such as a share and a drive letter, can differ in name.
        File::open(destination).is_ok_and(|mut file| {
            wav::read_header(&mut file).is_ok_and(|info| info.take_id == Some(self.id))
        })
    }

    /// Puts the take at `destination`, replacing a file there. On an error the take stays as it
    /// is, and the save can be tried again.
    pub fn save_to(&self, destination: &Path) -> Result<(), String> {
        let original = fs::symlink_metadata(&self.audio_path).map_err(|e| io_message(&e))?;
        if !original.is_file() {
            return Err("The recording file is not available.".into());
        }
        if self.is_own_file(destination) {
            return Err("Choose a different file from the unsaved recording.".into());
        }
        // A rename fails across drives. The copy below then does the work or reports why not.
        if !self.rebuild_header
            && self.is_exact(&self.audio_path)
            && fs::rename(&self.audio_path, destination).is_ok()
        {
            self.forget();
            return Ok(());
        }

        let folder = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let temp = folder.join(format!(".slktr-{}.tmp", hex(self.id)));
        // Left by an attempt that was cut off. Only this take uses the name.
        let _ = fs::remove_file(&temp);
        let copied = self
            .copy_verified(&temp)
            .and_then(|()| fs::rename(&temp, destination));
        if let Err(error) = copied {
            let _ = fs::remove_file(&temp);
            return Err(io_message(&error));
        }
        // The manifest goes first, so the take cannot come back if the rest fails.
        self.forget();
        let _ = fs::remove_file(&self.audio_path);
        Ok(())
    }

    /// Copies the take with a new header and reads every byte back.
    fn copy_verified(&self, temp: &Path) -> io::Result<()> {
        let data_bytes = self.data_bytes();
        let header = wav::header_bytes(
            self.format,
            self.id,
            self.frames,
            wav::needs_rf64(self.format, data_bytes),
        );
        let mut source = File::open(&self.audio_path)?;
        source.seek(SeekFrom::Start(self.data_offset))?;
        let mut copy = new_file(temp)?;
        copy.write_all(&header)?;
        let mut buffer = vec![0; COPY_BYTES];
        let mut left = data_bytes;
        while left > 0 {
            let part = usize::try_from(left).map_or(COPY_BYTES, |left| left.min(COPY_BYTES));
            source.read_exact(&mut buffer[..part])?;
            copy.write_all(&buffer[..part])?;
            left -= part as u64;
        }
        copy.sync_all()?;
        drop(copy);

        let mut copy = File::open(temp)?;
        let mut written_header = vec![0; header.len()];
        copy.read_exact(&mut written_header)?;
        let mut same =
            written_header == header && copy.metadata()?.len() == header.len() as u64 + data_bytes;
        source.seek(SeekFrom::Start(self.data_offset))?;
        let mut check = vec![0; COPY_BYTES];
        let mut left = data_bytes;
        while same && left > 0 {
            let part = usize::try_from(left).map_or(COPY_BYTES, |left| left.min(COPY_BYTES));
            source.read_exact(&mut buffer[..part])?;
            copy.read_exact(&mut check[..part])?;
            same = buffer[..part] == check[..part];
            left -= part as u64;
        }
        if same {
            Ok(())
        } else {
            Err(io::Error::other("the copy did not match the recording"))
        }
    }

    /// Removes the manifest and the lock file. Failures leave harmless files behind.
    fn forget(&self) {
        let _ = fs::remove_file(&self.manifest_path);
        let _ = fs::remove_file(self.manifest_path.with_extension("json.tmp"));
        let _ = fs::remove_file(&self.lock_path);
    }

    /// Deletes the take.
    pub fn discard(self) -> Result<(), String> {
        // A missing folder means an unplugged drive. Keep the manifest, so the take comes back.
        if !self.audio_path.parent().is_some_and(Path::is_dir) {
            return Err("The drive or folder is not available.".into());
        }
        match fs::remove_file(&self.audio_path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(io_message(&error));
            }
            _ => {}
        }
        self.forget();
        Ok(())
    }
}

/// `None` for anything that is not a manifest of this version under its own name.
fn read_manifest(path: &Path) -> Option<Manifest> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_MANIFEST_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let manifest: Manifest = serde_json::from_slice(&bytes).ok()?;
    (manifest.version == MANIFEST_VERSION
        && manifest.format.is_usable()
        && path.file_stem()?.to_str()? == manifest.id)
        .then_some(manifest)
}

/// Takes one manifest of an earlier run, if nothing else owns it and its audio is there.
fn recover(manifest_path: PathBuf) -> Option<(u64, StoredTake)> {
    let id = parse_id(manifest_path.file_stem()?.to_str()?)?;
    // Read before locking, so that a foreign file does not get a lock file.
    read_manifest(&manifest_path)?;
    let lock_path = manifest_path.with_extension("lock");
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .ok()?;
    lock.try_lock().ok()?;
    // Its owner may have saved it in the meantime.
    let Some(manifest) = read_manifest(&manifest_path) else {
        if !manifest_path.exists() {
            let _ = fs::remove_file(&lock_path);
        }
        return None;
    };

    let found = fs::symlink_metadata(&manifest.audio).ok()?;
    if !found.is_file() {
        return None;
    }
    let mut file = File::open(&manifest.audio).ok()?;
    let header = wav::read_header(&mut file).ok();
    drop(file);
    let header_id = header.and_then(|info| info.take_id);
    if header_id.is_some_and(|other| other != id) {
        return None;
    }
    // Without the ID in the header, only the exact name shows that the file is ours.
    let own_name = audio_name(&manifest.id);
    if header_id.is_none()
        && manifest.audio.file_name().and_then(|name| name.to_str()) != Some(own_name.as_str())
    {
        return None;
    }

    let format = manifest.format;
    let data_offset = wav::data_offset(format);
    // The physical audio counts, not the header. A partial last frame is left out.
    let frames = found.len().saturating_sub(data_offset) / format.frame_bytes();
    let mut take = StoredTake {
        manifest_path,
        lock_path,
        audio_path: manifest.audio,
        id,
        format,
        data_offset,
        frames,
        lost: manifest.lost_frames,
        recovered: true,
        rebuild_header: manifest.state != State::Finished,
        _lock: lock,
    };
    if frames == 0 {
        let _ = take.discard();
        return None;
    }
    take.rebuild_header = take.rebuild_header || !take.is_exact(&take.audio_path);
    Some((manifest.started_unix, take))
}

/// The takes that earlier runs left in `manifest_dir`, oldest first.
pub fn find_unfinished(manifest_dir: &Path) -> Vec<StoredTake> {
    let Ok(entries) = fs::read_dir(manifest_dir) else {
        return Vec::new();
    };
    let mut takes: Vec<(u64, StoredTake)> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter_map(recover)
        .collect();
    takes.sort_by_key(|(started, take)| (*started, take.id));
    takes.into_iter().map(|(_, take)| take).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("slktr-take-{}", hex(new_id())));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn start(folder: &Folder) -> ActiveTake {
        ActiveTake::create(NewTake {
            manifest_dir: folder.0.clone(),
            audio_dir: folder.0.clone(),
            format: TakeFormat {
                sample_rate: 48_000,
                channels: 2,
            },
        })
        .unwrap()
    }

    fn samples(path: &Path) -> Vec<f32> {
        hound::WavReader::open(path)
            .unwrap()
            .samples::<f32>()
            .map(Result::unwrap)
            .collect()
    }

    fn files(folder: &Folder) -> usize {
        fs::read_dir(&folder.0).unwrap().count()
    }

    #[test]
    fn finished_take_is_saved_with_its_exact_samples() {
        let folder = Folder::new();
        let mut take = start(&folder);
        take.write(&[0.5, -0.5, 1.5, -1.5]).unwrap();
        take.write_gap(1).unwrap();
        let (take, error) = take.finish();
        assert_eq!(error, None);
        assert_eq!((take.frames(), take.lost_frames()), (3, 1));

        let saved = folder.0.join("set.wav");
        take.save_to(&saved).unwrap();
        assert_eq!(samples(&saved), [0.5, -0.5, 1.5, -1.5, 0.0, 0.0]);
        drop(take);
        assert_eq!(files(&folder), 1);
    }

    #[test]
    fn crashed_take_is_recovered_and_kept_until_it_is_saved() {
        let folder = Folder::new();
        let mut take = start(&folder);
        take.write(&[0.25, -0.25]).unwrap();
        take.checkpoint().unwrap();
        take.write(&[0.75, -0.75]).unwrap();
        let audio = take.manifest.audio.clone();
        take.crash();
        // Half a frame that was on its way.
        OpenOptions::new()
            .append(true)
            .open(&audio)
            .unwrap()
            .write_all(&[1, 2, 3])
            .unwrap();

        let mut found = find_unfinished(&folder.0);
        assert_eq!(found.len(), 1);
        let take = found.remove(0);
        assert!(take.recovered());
        assert_eq!(take.frames(), 2);

        assert!(
            take.save_to(&folder.0.join("missing").join("set.wav"))
                .is_err()
        );
        let blocked = folder.0.join("blocked");
        fs::create_dir(&blocked).unwrap();
        assert!(take.save_to(&blocked).is_err());
        assert!(take.save_to(&audio).is_err());
        assert!(audio.is_file());

        let saved = folder.0.join("set.wav");
        take.save_to(&saved).unwrap();
        assert_eq!(samples(&saved), [0.25, -0.25, 0.75, -0.75]);
        assert!(!audio.exists());
        drop(take);
        assert!(find_unfinished(&folder.0).is_empty());
        // The saved file and the folder that blocked it, with no temporary files.
        assert_eq!(files(&folder), 2);
    }

    #[test]
    fn owned_and_foreign_files_are_left_alone() {
        let folder = Folder::new();
        let mut active = start(&folder);
        active.write(&[0.5, 0.5]).unwrap();
        active.checkpoint().unwrap();

        let foreign = folder.0.join("settings.json");
        fs::write(&foreign, b"{}").unwrap();
        let newer = hex(new_id());
        let manifest = folder.0.join(format!("{newer}.json"));
        let audio = folder.0.join(audio_name(&newer));
        fs::write(&audio, b"later format").unwrap();
        // Complete in every other way, so that only the version keeps it out.
        let mut later = serde_json::to_value(&active.manifest).unwrap();
        later["version"] = 99.into();
        later["id"] = newer.clone().into();
        later["audio"] = serde_json::to_value(&audio).unwrap();
        fs::write(&manifest, later.to_string()).unwrap();
        let before = files(&folder);

        assert!(find_unfinished(&folder.0).is_empty());
        assert_eq!(files(&folder), before);
        assert_eq!(fs::read(&audio).unwrap(), b"later format");
        assert!(manifest.is_file() && foreign.is_file());

        let (take, _) = active.finish();
        take.discard().unwrap();
        assert_eq!(files(&folder), 3);
    }
}
