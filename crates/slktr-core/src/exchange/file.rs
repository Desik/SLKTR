//! Reading untrusted files with a limit, and replacing files only with a checked new version.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Reads a whole file of at most `limit` bytes.
pub(super) fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let too_large = || format!("{} is larger than {} MB", path.display(), limit / 1_000_000);
    let file = File::open(path).map_err(|error| error.to_string())?;
    let size = file.metadata().map_err(|error| error.to_string())?.len();
    if size > limit {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

/// An XML reader keeps one element in memory at a time. This stops a file whose single element
/// never ends.
pub(super) struct TagLimit<R> {
    inner: BufReader<R>,
    since_tag: usize,
    limit: usize,
}

impl<R: Read> TagLimit<R> {
    pub(super) fn new(inner: R, limit: usize) -> Self {
        Self {
            inner: BufReader::with_capacity(64 * 1024, inner),
            since_tag: 0,
            limit,
        }
    }
}

impl<R: Read> Read for TagLimit<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let available = self.fill_buf()?;
        let count = available.len().min(out.len());
        out[..count].copy_from_slice(&available[..count]);
        self.consume(count);
        Ok(count)
    }
}

impl<R: Read> BufRead for TagLimit<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.since_tag > self.limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "one element is too large",
            ));
        }
        self.inner.fill_buf()
    }

    fn consume(&mut self, count: usize) {
        let used = &self.inner.buffer()[..count];
        self.since_tag = match used.iter().rposition(|byte| *byte == b'>') {
            Some(last) => count - last,
            None => self.since_tag + count,
        };
        self.inner.consume(count);
    }
}

/// Removes an unfinished file, unless it was moved into place.
struct Partial(PathBuf);

impl Drop for Partial {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Writes a file beside `target`, lets `check` read it back, and only then puts it in place.
/// Until that moment an existing file stays as it was.
pub(crate) fn replace_checked(
    target: &Path,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
    check: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Write through a link, so that it still leads to the file afterwards.
    let real = fs::canonicalize(target).unwrap_or_else(|_| target.to_owned());
    let target = if target.is_symlink() { &real } else { target };
    let explain =
        |action: &str, error: io::Error| format!("{action} {}: {error}", target.display());
    let name = target
        .file_name()
        .ok_or_else(|| format!("{} is not a file name", target.display()))?;
    if target.is_dir() {
        return Err(format!("{} is a folder", target.display()));
    }
    let permissions = fs::metadata(target).ok().map(|old| old.permissions());
    if permissions.as_ref().is_some_and(fs::Permissions::readonly) {
        return Err(format!("{} is read-only", target.display()));
    }
    let (partial, file) = loop {
        let mut partial = std::ffi::OsString::from(".");
        partial.push(name);
        partial.push(format!(
            ".{}-{}.partial",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let partial = target.with_file_name(partial);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
        {
            Ok(file) => break (Partial(partial), file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(explain("Could not write", error)),
        }
    };
    let mut writer = BufWriter::new(file);
    write(&mut writer)
        .and_then(|()| writer.into_inner().map_err(io::IntoInnerError::into_error))
        .and_then(|file| file.sync_all())
        .map_err(|error| explain("Could not write", error))?;
    check(&partial.0).map_err(|error| {
        format!(
            "The new file did not pass its check, so {} was not changed: {error}",
            target.display()
        )
    })?;
    if let Some(permissions) = permissions {
        fs::set_permissions(&partial.0, permissions)
            .map_err(|error| explain("Could not write", error))?;
    }
    fs::rename(&partial.0, target).map_err(|error| explain("Could not replace", error))
}
