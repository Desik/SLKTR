//! Disk-backed, media-agnostic album-art / thumbnail cache.
//!
//! Art is keyed only by a caller-supplied `thumb_hash` string, so audio cover art and future
//! video thumbnails share the same validation, storage and LRU-eviction layer. Files are stored
//! as raw validated compressed images under `<root>/<first two key chars>/<key>.<ext>`; nothing
//! is decoded or re-encoded.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[allow(dead_code)]
pub const DEFAULT_MAX_ENTRIES: usize = 512;
#[allow(dead_code)]
pub const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;
#[allow(dead_code)]
pub const MAX_ART_BYTES: usize = 8 * 1024 * 1024;

const MAX_KEY_LEN: usize = 64;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArtFormat {
    Jpeg,
    Png,
    Gif,
    WebP,
    Bmp,
}

impl ArtFormat {
    const ALL: [Self; 5] = [Self::Jpeg, Self::Png, Self::Gif, Self::WebP, Self::Bmp];

    #[allow(dead_code)]
    pub fn detect(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            Some(Self::Png)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some(Self::Gif)
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
            Some(Self::WebP)
        } else if bytes.starts_with(b"BM") {
            Some(Self::Bmp)
        } else {
            None
        }
    }

    #[allow(dead_code)]
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Gif => "gif",
            Self::WebP => "webp",
            Self::Bmp => "bmp",
        }
    }

    #[allow(dead_code)]
    pub fn mime_type(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Gif => "image/gif",
            Self::WebP => "image/webp",
            Self::Bmp => "image/bmp",
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedArt {
    pub bytes: Vec<u8>,
    pub format: ArtFormat,
}

fn mix64(mut value: u64) -> u64 {
    value ^= value >> 30;
    value = value.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value ^= value >> 27;
    value = value.wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

/// Deterministic pure-Rust content hash of normalized compressed image bytes -> lowercase hex key.
///
/// Two FNV-1a lanes (forward and reverse byte order), both fed the byte length, are mixed with a
/// SplitMix64 finalizer and formatted as 32 lowercase hex characters.
#[allow(dead_code)]
pub fn art_thumb_hash(bytes: &[u8]) -> String {
    const OFFSET_FORWARD: u64 = 0xcbf2_9ce4_8422_2325;
    const OFFSET_REVERSE: u64 = 0x8422_2325_cbf2_9ce4;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    let length = (bytes.len() as u64).to_le_bytes();

    let mut forward = OFFSET_FORWARD;
    for byte in length.iter().chain(bytes) {
        forward = (forward ^ u64::from(*byte)).wrapping_mul(PRIME);
    }

    let mut reverse = OFFSET_REVERSE;
    for byte in bytes.iter().rev().chain(length.iter()) {
        reverse = (reverse ^ u64::from(*byte)).wrapping_mul(PRIME);
    }

    format!("{:016x}{:016x}", mix64(forward), mix64(reverse))
}

/// Validates magic/signature + size cap (<= MAX_ART_BYTES) and returns canonical CachedArt.
#[allow(dead_code)]
pub fn normalize_art_bytes(bytes: &[u8]) -> Option<CachedArt> {
    if bytes.is_empty() || bytes.len() > MAX_ART_BYTES {
        return None;
    }
    let format = ArtFormat::detect(bytes)?;
    Some(CachedArt {
        bytes: bytes.to_vec(),
        format,
    })
}

fn is_valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_KEY_LEN
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn is_shard_name(name: &str) -> bool {
    (1..=2).contains(&name.len()) && is_valid_key(name)
}

fn format_from_extension(extension: &str) -> Option<ArtFormat> {
    ArtFormat::ALL
        .into_iter()
        .find(|format| format.extension().eq_ignore_ascii_case(extension))
}

fn touch_file(path: &Path) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_path(directory: &Path, key: &str) -> PathBuf {
    let sequence = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let process = std::process::id();
    directory.join(format!(".tmp-{key}-{process}-{sequence}"))
}

struct CacheFile {
    path: PathBuf,
    bytes: u64,
    modified: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub struct ArtCache {
    root: PathBuf,
    max_entries: usize,
    max_bytes: u64,
}

impl ArtCache {
    /// Normal runtime: `crate::preset::config_dir().join("art_cache")`.
    /// Headless (`rune::is_headless()`) or `cfg!(test)`: isolated per-process temp directory under
    /// `std::env::temp_dir()` so tests/headless runs never write into user %APPDATA%.
    #[allow(dead_code)]
    pub fn new() -> Self {
        let root = if cfg!(test) || rune::is_headless() {
            std::env::temp_dir().join(format!("slktr-art-cache-{}", std::process::id()))
        } else {
            crate::preset::config_dir().join("art_cache")
        };
        Self::with_root(root)
    }

    /// Explicit root for tests / isolated profiles (always used as-is).
    #[allow(dead_code)]
    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            max_entries: DEFAULT_MAX_ENTRIES,
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }

    /// Override eviction caps (builder style).
    #[allow(dead_code)]
    pub fn with_limits(mut self, max_entries: usize, max_bytes: u64) -> Self {
        self.max_entries = max_entries;
        self.max_bytes = max_bytes;
        self
    }

    #[allow(dead_code)]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Validated disk lookup by `thumb_hash` (media-agnostic); updates LRU mtime on hit.
    #[allow(dead_code)]
    pub fn get(&self, thumb_hash: &str) -> Option<CachedArt> {
        if !is_valid_key(thumb_hash) {
            return None;
        }
        for format in ArtFormat::ALL {
            let path = self.entry_path(thumb_hash, format);
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Some(art) = normalize_art_bytes(&bytes) else {
                continue;
            };
            touch_file(&path);
            return Some(art);
        }
        None
    }

    /// Validates/normalizes compressed image bytes, writes them under `thumb_hash`, enforces caps.
    #[allow(dead_code)]
    pub fn put(&self, thumb_hash: &str, bytes: &[u8]) -> Result<(), String> {
        if !is_valid_key(thumb_hash) {
            return Err(format!("invalid art cache key: {thumb_hash:?}"));
        }
        if bytes.is_empty() {
            return Err("art image is empty".to_owned());
        }
        if bytes.len() > MAX_ART_BYTES {
            return Err(format!(
                "art image is {} bytes; limit is {MAX_ART_BYTES} bytes",
                bytes.len()
            ));
        }
        let art =
            normalize_art_bytes(bytes).ok_or_else(|| "unrecognized art image format".to_owned())?;

        let directory = self.shard_dir(thumb_hash);
        std::fs::create_dir_all(&directory).map_err(|error| {
            format!(
                "could not create art cache directory {}: {error}",
                directory.display()
            )
        })?;
        let target = self.entry_path(thumb_hash, art.format);
        let temp = unique_temp_path(&directory, thumb_hash);
        if let Err(error) = std::fs::write(&temp, &art.bytes) {
            let _ = std::fs::remove_file(&temp);
            return Err(format!(
                "could not write art cache file {}: {error}",
                temp.display()
            ));
        }
        if let Err(error) = std::fs::rename(&temp, &target) {
            // Windows can refuse to replace an existing target; retry once after removing it.
            if target.exists() {
                let _ = std::fs::remove_file(&target);
                if let Err(retry) = std::fs::rename(&temp, &target) {
                    let _ = std::fs::remove_file(&temp);
                    return Err(format!(
                        "could not replace art cache file {}: {retry}",
                        target.display()
                    ));
                }
            } else {
                let _ = std::fs::remove_file(&temp);
                return Err(format!(
                    "could not store art cache file {}: {error}",
                    target.display()
                ));
            }
        }
        for format in ArtFormat::ALL {
            if format != art.format {
                let _ = std::fs::remove_file(self.entry_path(thumb_hash, format));
            }
        }
        let _ = self.enforce_limits();
        Ok(())
    }

    #[allow(dead_code)]
    pub fn remove(&self, thumb_hash: &str) -> bool {
        if !is_valid_key(thumb_hash) {
            return false;
        }
        let mut removed = false;
        for format in ArtFormat::ALL {
            if std::fs::remove_file(self.entry_path(thumb_hash, format)).is_ok() {
                removed = true;
            }
        }
        if removed {
            let _ = std::fs::remove_dir(self.shard_dir(thumb_hash));
        }
        removed
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.cached_files().len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Evict least-recently-used disk entries until both count and byte caps hold; returns evicted count.
    #[allow(dead_code)]
    pub fn enforce_limits(&self) -> usize {
        let mut files = self.cached_files();
        files.sort_by(|left, right| {
            let left_time = left.modified.unwrap_or(UNIX_EPOCH);
            let right_time = right.modified.unwrap_or(UNIX_EPOCH);
            left_time
                .cmp(&right_time)
                .then_with(|| left.path.cmp(&right.path))
        });
        let mut count = files.len();
        let mut total_bytes: u64 = files.iter().map(|file| file.bytes).sum();
        let mut removed = 0usize;
        for file in &files {
            if count <= self.max_entries && total_bytes <= self.max_bytes {
                break;
            }
            match std::fs::remove_file(&file.path) {
                Ok(()) => {
                    removed += 1;
                    count = count.saturating_sub(1);
                    total_bytes = total_bytes.saturating_sub(file.bytes);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    count = count.saturating_sub(1);
                    total_bytes = total_bytes.saturating_sub(file.bytes);
                }
                Err(_) => {}
            }
        }
        removed
    }

    fn shard_dir(&self, key: &str) -> PathBuf {
        self.root.join(&key[..key.len().min(2)])
    }

    fn entry_path(&self, key: &str, format: ArtFormat) -> PathBuf {
        self.shard_dir(key)
            .join(format!("{key}.{}", format.extension()))
    }

    fn cached_files(&self) -> Vec<CacheFile> {
        let mut files = Vec::new();
        let Ok(shards) = std::fs::read_dir(&self.root) else {
            return files;
        };
        for shard in shards.flatten() {
            let Ok(shard_type) = shard.file_type() else {
                continue;
            };
            if !shard_type.is_dir() {
                continue;
            }
            let shard_name = shard.file_name();
            let Some(shard_name) = shard_name.to_str() else {
                continue;
            };
            if !is_shard_name(shard_name) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(shard.path()) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if !file_type.is_file() {
                    continue;
                }
                let file_name = entry.file_name();
                let Some(file_name) = file_name.to_str() else {
                    continue;
                };
                let Some((key, extension)) = file_name.rsplit_once('.') else {
                    continue;
                };
                if !is_valid_key(key)
                    || format_from_extension(extension).is_none()
                    || &key[..key.len().min(2)] != shard_name
                {
                    continue;
                }
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                if !metadata.is_file() {
                    continue;
                }
                files.push(CacheFile {
                    path: entry.path(),
                    bytes: metadata.len(),
                    modified: metadata.modified().ok(),
                });
            }
        }
        files
    }
}
