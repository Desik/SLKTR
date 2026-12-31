use std::fmt::Display;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) trait Context<T> {
    fn context(self, action: &str) -> Result<T, String>;
}

impl<T, E: Display> Context<T> for Result<T, E> {
    fn context(self, action: &str) -> Result<T, String> {
        self.map_err(|error| format!("{action}: {error}"))
    }
}

pub(super) struct Stage {
    pub path: PathBuf,
    pub unix_secs: i64,
    pub keep: bool,
}

impl Stage {
    pub fn new(parent: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .context("read backup timestamp")?
            .as_millis();
        let mut builder = DirBuilder::new();
        builder.recursive(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        loop {
            let id = format!(
                "{millis}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = parent.join(format!(".slktr-backup-{id}.partial"));
            match builder.create(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        unix_secs: i64::try_from(millis / 1000).context("read backup timestamp")?,
                        keep: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(format!("Create {}: {error}", path.display())),
            }
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

pub(super) fn modified_unix_secs(path: &Path) -> Option<i64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    i64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()
}

pub(super) fn metadata(path: &Path) -> Result<Option<Metadata>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Read {}: {error}", path.display())),
    };
    #[cfg(windows)]
    let reparse_point = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    };
    #[cfg(not(windows))]
    let reparse_point = false;
    if meta.file_type().is_symlink() || reparse_point {
        return Err(format!("Backup cannot follow a link at {}", path.display()));
    }
    Ok(Some(meta))
}

pub(super) fn plain_file(path: &Path) -> Result<Option<Metadata>, String> {
    let meta = metadata(path)?;
    if meta.as_ref().is_some_and(|meta| !meta.is_file()) {
        return Err(format!("Expected a regular file at {}", path.display()));
    }
    Ok(meta)
}

pub(super) fn check_directory(path: &Path) -> Result<(), String> {
    if !metadata(path)?.is_some_and(|meta| meta.is_dir()) {
        return Err(format!("Expected a folder at {}", path.display()));
    }
    Ok(())
}

pub(super) fn lock(dir: &Path) -> Result<File, String> {
    let path = dir.join(".slktr-backup.lock");
    plain_file(&path)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .context("open backup lock")?;
    file.try_lock()
        .context("lock configuration for backup or restore")?;
    Ok(file)
}

pub(super) fn create_file(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|error| format!("Create {}: {error}", path.display()))
}

pub(super) fn copy_input(
    mut source: impl Read,
    destination: &Path,
    size: u64,
    limit: u64,
) -> Result<(), String> {
    if size > limit {
        return Err(format!(
            "Backup entry {} exceeds {limit} bytes",
            destination.display()
        ));
    }
    let mut file = create_file(destination)?;
    let copied =
        io::copy(&mut source.by_ref().take(size + 1), &mut file).context("copy backup entry")?;
    if copied != size {
        return Err(format!("Unexpected size for {}", destination.display()));
    }
    file.sync_all().context("sync backup entry")
}

pub(super) fn copy_file(source: &Path, destination: &Path, limit: u64) -> Result<(), String> {
    plain_file(source)?.ok_or_else(|| format!("Missing {}", source.display()))?;
    let file = File::open(source).map_err(|error| format!("Open {}: {error}", source.display()))?;
    let meta = file.metadata().context("read backup entry size")?;
    if !meta.is_file() {
        return Err(format!("Expected a regular file at {}", source.display()));
    }
    copy_input(file, destination, meta.len(), limit)
}

#[cfg(unix)]
pub(super) fn sync_directory(path: &Path) -> Result<(), String> {
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|error| format!("Sync folder {}: {error}", path.display()))
}

#[cfg(not(unix))]
pub(super) fn sync_directory(_path: &Path) -> Result<(), String> {
    Ok(())
}
