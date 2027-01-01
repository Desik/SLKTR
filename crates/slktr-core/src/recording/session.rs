//! The files of one take and their life: capture, checkpoint, discard and recovery.
//!
//! ```text
//! <manifest_dir>/<id>.json             what the take is, and how far it is safe
//! <manifest_dir>/<id>.lock             held while a SLKTR process owns the take
//! <audio_dir>/slktr-recording-<id>.wav
//! ```

use super::TakeFormat;
use super::export::TakeSource;
use super::tracklist::TakeLog;
use super::wav::{self, TakeWriter};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MANIFEST_VERSION: u32 = 1;
/// Room for the log of a very long set. A real manifest is far smaller.
const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;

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
    #[serde(default)]
    log: TakeLog,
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

/// A take on disk that waits to be exported or discarded.
pub struct StoredTake {
    manifest_path: PathBuf,
    lock_path: PathBuf,
    audio_path: PathBuf,
    id: [u8; 16],
    format: TakeFormat,
    data_offset: u64,
    frames: u64,
    lost: u64,
    log: TakeLog,
    started_unix: u64,
    recovered: bool,
    /// Keeps other SLKTR processes away until the take is dropped.
    _lock: File,
}

pub(super) fn io_message(error: &io::Error) -> String {
    use io::ErrorKind as Kind;
    // The drive went away under an open file. Windows: device not ready, device is gone, file no
    // longer valid, device not connected, device removed. Others: ENXIO and ENODEV.
    let removed: &[i32] = if cfg!(windows) {
        &[21, 55, 433, 1006, 1167, 1617]
    } else {
        &[6, 19]
    };
    if error
        .raw_os_error()
        .is_some_and(|code| removed.contains(&code))
    {
        return "The drive was removed.".into();
    }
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
                log: TakeLog::default(),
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

    /// Replaces the log. The next checkpoint puts it on the drive.
    pub fn set_log(&mut self, log: TakeLog) {
        self.manifest.log = log;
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
            log: manifest.log,
            started_unix: manifest.started_unix,
            recovered: false,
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

    /// Keeps a changed log with the take. Without a drive, only this run remembers it.
    pub fn set_log(&mut self, log: TakeLog) {
        if log == self.log {
            return;
        }
        if let Some(mut manifest) = read_manifest(&self.manifest_path) {
            manifest.log = log.clone();
            let _ = write_manifest(&self.manifest_path, &manifest);
        }
        self.log = log;
    }

    /// When the recording started, in seconds since 1970. 0 when it is not known.
    pub fn started_unix(&self) -> u64 {
        self.started_unix
    }

    /// What an export reads. The take must stay until the export has ended.
    pub fn source(&self) -> TakeSource {
        TakeSource {
            path: self.audio_path.clone(),
            format: self.format,
            data_offset: self.data_offset,
            frames: self.frames,
            log: self.log.clone(),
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
    // Its owner may have deleted it in the meantime.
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
    let take = StoredTake {
        manifest_path,
        lock_path,
        audio_path: manifest.audio,
        id,
        format,
        data_offset,
        frames,
        lost: manifest.lost_frames,
        log: manifest.log,
        started_unix: manifest.started_unix,
        recovered: true,
        _lock: lock,
    };
    if frames == 0 {
        let _ = take.discard();
        return None;
    }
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
    use super::super::export::{ExportChoices, ExportControl, ExportRequest, MainFormat, export};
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
    fn a_drive_that_goes_away_has_a_plain_message() {
        let codes = if cfg!(windows) { [21, 1167] } else { [6, 19] };
        for code in codes {
            let error = io::Error::from_raw_os_error(code);
            assert_eq!(io_message(&error), "The drive was removed.", "{code}");
        }
        let full = io::Error::from_raw_os_error(if cfg!(windows) { 112 } else { 28 });
        assert_eq!(io_message(&full), "The drive is full.");
    }

    #[test]
    fn finished_take_holds_its_exact_samples() {
        let folder = Folder::new();
        let mut take = start(&folder);
        take.write(&[0.5, -0.5, 1.5, -1.5]).unwrap();
        take.write_gap(1).unwrap();
        let (take, error) = take.finish();
        assert_eq!(error, None);
        assert_eq!((take.frames(), take.lost_frames()), (3, 1));

        assert_eq!(samples(take.audio_path()), [0.5, -0.5, 1.5, -1.5, 0.0, 0.0]);
        take.discard().unwrap();
        assert_eq!(files(&folder), 0);
    }

    #[test]
    fn crashed_take_is_recovered_and_can_be_exported() {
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

        // The header still has the old length. An export goes by the audio that is there.
        let out = folder.0.join("out");
        fs::create_dir(&out).unwrap();
        let request = ExportRequest {
            folder: out.clone(),
            name: "set".into(),
            choices: ExportChoices {
                main: MainFormat::Wav32Float,
                ..ExportChoices::default()
            },
            encoder: Default::default(),
            replace: false,
        };
        export(&take.source(), &request, &ExportControl::new()).unwrap();
        assert_eq!(samples(&out.join("set.wav")), [0.25, -0.25, 0.75, -0.75]);
        assert!(audio.is_file());

        take.discard().unwrap();
        assert!(!audio.exists());
        assert!(find_unfinished(&folder.0).is_empty());
        assert_eq!(files(&folder), 1);
    }

    /// A crash can leave any length of file, any part of the header wrong, and half a manifest.
    #[test]
    fn a_crash_at_any_point_keeps_what_was_recorded() {
        let folder = Folder::new();
        let mut take = start(&folder);
        let recorded: Vec<f32> = (1..=12).map(|n| n as f32).collect();
        take.write(&recorded).unwrap();
        take.checkpoint().unwrap();
        let (audio, manifest) = (take.manifest.audio.clone(), take.manifest_path.clone());
        take.crash();
        let (good, listed) = (fs::read(&audio).unwrap(), fs::read(&manifest).unwrap());
        assert_eq!(good.len(), 118 + 48);

        for length in 0..=good.len() {
            fs::write(&audio, &good[..length]).unwrap();
            fs::write(&manifest, &listed).unwrap();
            fs::write(manifest.with_extension("json.tmp"), &listed[..length]).unwrap();
            let found = find_unfinished(&folder.0);
            let frames = length.saturating_sub(118) / 8;
            assert_eq!(found.len(), usize::from(frames > 0), "{length}");
            if let Some(take) = found.first() {
                assert_eq!(take.frames(), frames as u64, "{length}");
                let bytes = fs::read(take.audio_path()).unwrap();
                assert!(bytes == good[..length], "{length}: the file was changed");
            } else {
                // Nothing was in it.
                assert!(!audio.exists() && !manifest.exists(), "{length}");
            }
        }

        // Bytes of the header that never reached the drive.
        for at in 0..118 {
            let mut torn = good.clone();
            torn[at] ^= 0xFF;
            fs::write(&audio, &torn).unwrap();
            fs::write(&manifest, &listed).unwrap();
            let found = find_unfinished(&folder.0);
            match found.first() {
                Some(take) => assert_eq!(take.frames(), 6, "{at}"),
                // Another ID means another take. It stays as it is.
                None => assert!((94..110).contains(&at), "{at}"),
            }
            assert!(fs::read(&audio).unwrap() == torn, "{at}");
        }
    }

    /// A real file that crosses 4 GB. Only the ends are written, and the rest takes no space.
    #[test]
    fn a_take_past_four_gigabytes_survives_a_crash() {
        let folder = Folder::new();
        let mut take = start(&folder);
        let audio = take.manifest.audio.clone();
        #[cfg(windows)]
        {
            let made = std::process::Command::new("fsutil")
                .args(["sparse", "setflag"])
                .arg(&audio)
                .output();
            if !made.is_ok_and(|done| done.status.success()) {
                eprintln!("not tested: this drive cannot make a sparse file");
                return;
            }
        }
        // Half a second below the limit, and then one second more.
        let start_frames = (1_u64 << 29) - 24_000;
        take.writer.sink().set_len(118 + start_frames * 8).unwrap();
        take.writer.assume_frames(start_frames);
        take.checkpoint().unwrap();
        let samples: Vec<f32> = (0..96_000).map(|n| n as f32).collect();
        for part in samples.chunks(9_600) {
            take.write(part).unwrap();
            take.checkpoint().unwrap();
        }
        // These never get a checkpoint.
        take.write(&[0.25, -0.25]).unwrap();
        take.crash();

        let found = find_unfinished(&folder.0);
        assert_eq!(found.len(), 1);
        let frames = start_frames + 48_001;
        assert_eq!(found[0].frames(), frames);
        assert!(frames * 8 > 1 << 32);
        let mut file = File::open(&audio).unwrap();
        let header = wav::read_header(&mut file).unwrap();
        assert!(header.rf64);
        assert_eq!(header.data_bytes, (frames - 1) * 8, "the last checkpoint");
        use std::io::Seek as _;
        file.seek(io::SeekFrom::Start(118 + start_frames * 8))
            .unwrap();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        let wanted: Vec<u8> = samples
            .iter()
            .chain(&[0.25, -0.25])
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        assert!(bytes == wanted, "the audio around 4 GB");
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
