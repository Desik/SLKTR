//! Disk-backed, media-agnostic album-art / thumbnail cache.
//!
//! Art is keyed only by a caller-supplied `thumb_hash` string, so audio cover art and future
//! video thumbnails share the same validation, storage and LRU-eviction layer. Files are stored
//! as raw validated compressed images under `<root>/<first two key chars>/<key>.<ext>`; nothing
//! is decoded or re-encoded.
//!
//! A process-local in-memory index of the disk entries avoids re-enumerating every shard on each
//! insert. `put` evicts in a small LRU batch when large caches cross a cap so bursts amortize
//! directory work instead of sorting and scanning all 512 entries per image.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

#[allow(dead_code)]
pub const DEFAULT_MAX_ENTRIES: usize = 512;
#[allow(dead_code)]
pub const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;
#[allow(dead_code)]
pub const MAX_ART_BYTES: usize = 8 * 1024 * 1024;

const MAX_KEY_LEN: usize = 64;
/// Small caches evict only the exact overflow; larger caches leave this headroom so bursts
/// trigger one batch eviction instead of one deletion/sort per insert.
const EVICT_BATCH_MIN_ENTRIES: usize = 64;
const EVICT_BATCH_MIN_BYTES: u64 = 1024 * 1024;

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

    fn priority(self) -> usize {
        Self::ALL
            .iter()
            .position(|format| *format == self)
            .unwrap_or(Self::ALL.len())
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

#[derive(Clone, Debug)]
struct IndexedArt {
    path: PathBuf,
    format: ArtFormat,
    bytes: u64,
    modified: Option<SystemTime>,
    access_sequence: u64,
}

#[derive(Debug, Default)]
struct ArtIndex {
    loaded: bool,
    files: HashMap<String, IndexedArt>,
    total_bytes: u64,
    next_sequence: u64,
}

impl ArtIndex {
    fn next_access_sequence(&mut self) -> u64 {
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.wrapping_add(1);
        sequence
    }
}

fn lock_index(index: &Mutex<ArtIndex>) -> MutexGuard<'_, ArtIndex> {
    index
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone, Debug)]
pub struct ArtCache {
    root: PathBuf,
    max_entries: usize,
    max_bytes: u64,
    index: Arc<Mutex<ArtIndex>>,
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
            index: Arc::new(Mutex::new(ArtIndex::default())),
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
        let entry = {
            let index = self.ensure_index();
            index.files.get(thumb_hash).cloned()?
        };
        let Ok(bytes) = std::fs::read(&entry.path) else {
            let mut index = self.ensure_index();
            if index
                .files
                .get(thumb_hash)
                .is_some_and(|indexed| indexed.path == entry.path)
                && let Some(removed) = index.files.remove(thumb_hash)
            {
                index.total_bytes = index.total_bytes.saturating_sub(removed.bytes);
            }
            return None;
        };
        let art = normalize_art_bytes(&bytes)?;
        touch_file(&entry.path);
        let mut index = self.ensure_index();
        let access_sequence = index.next_access_sequence();
        if let Some(indexed) = index.files.get_mut(thumb_hash)
            && indexed.path == entry.path
        {
            indexed.modified = Some(SystemTime::now());
            indexed.access_sequence = access_sequence;
        }
        Some(art)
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

        // Enumerate any pre-existing disk entries once before adding the new file.
        drop(self.ensure_index());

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

        let new_bytes = art.bytes.len() as u64;
        let old_path = {
            let mut index = lock_index(&self.index);
            index.loaded = true;
            let old_path = index.files.remove(thumb_hash).map(|old| {
                index.total_bytes = index.total_bytes.saturating_sub(old.bytes);
                old.path
            });
            index.total_bytes = index.total_bytes.saturating_add(new_bytes);
            let access_sequence = index.next_access_sequence();
            index.files.insert(
                thumb_hash.to_owned(),
                IndexedArt {
                    path: target.clone(),
                    format: art.format,
                    bytes: new_bytes,
                    modified: Some(SystemTime::now()),
                    access_sequence,
                },
            );
            if index.files.len() > self.max_entries || index.total_bytes > self.max_bytes {
                let (target_entries, target_bytes) = self.batch_eviction_targets();
                let _ = self.evict_locked(&mut index, target_entries, target_bytes);
            }
            old_path
        };
        if let Some(old_path) = old_path
            && old_path != target
        {
            let _ = std::fs::remove_file(old_path);
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn remove(&self, thumb_hash: &str) -> bool {
        if !is_valid_key(thumb_hash) {
            return false;
        }
        let mut index = self.ensure_index();
        if let Some(removed) = index.files.remove(thumb_hash) {
            index.total_bytes = index.total_bytes.saturating_sub(removed.bytes);
        }
        drop(index);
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
        self.ensure_index().files.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Evict least-recently-used disk entries until both count and byte caps hold; returns evicted count.
    #[allow(dead_code)]
    pub fn enforce_limits(&self) -> usize {
        let mut index = self.ensure_index();
        if index.files.len() <= self.max_entries && index.total_bytes <= self.max_bytes {
            return 0;
        }
        self.evict_locked(&mut index, self.max_entries, self.max_bytes)
    }

    fn batch_eviction_targets(&self) -> (usize, u64) {
        let entries = if self.max_entries >= EVICT_BATCH_MIN_ENTRIES {
            self.max_entries - (self.max_entries / 8).max(1)
        } else {
            self.max_entries
        };
        let bytes = if self.max_bytes >= EVICT_BATCH_MIN_BYTES {
            self.max_bytes - (self.max_bytes / 8).max(1)
        } else {
            self.max_bytes
        };
        (entries, bytes)
    }

    fn evict_locked(
        &self,
        index: &mut ArtIndex,
        target_entries: usize,
        target_bytes: u64,
    ) -> usize {
        let mut ordered: Vec<(Option<SystemTime>, u64, PathBuf, String, u64)> = index
            .files
            .iter()
            .map(|(key, entry)| {
                (
                    entry.modified,
                    entry.access_sequence,
                    entry.path.clone(),
                    key.clone(),
                    entry.bytes,
                )
            })
            .collect();
        ordered.sort_by(|left, right| {
            let left_time = left.0.unwrap_or(UNIX_EPOCH);
            let right_time = right.0.unwrap_or(UNIX_EPOCH);
            left_time
                .cmp(&right_time)
                .then_with(|| left.1.cmp(&right.1))
                .then_with(|| left.2.cmp(&right.2))
        });
        let mut count = index.files.len();
        let mut total_bytes = index.total_bytes;
        let mut removed = 0usize;
        for (_, _, path, key, bytes) in ordered {
            if count <= target_entries && total_bytes <= target_bytes {
                break;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    removed += 1;
                    if index.files.remove(&key).is_some() {
                        count = count.saturating_sub(1);
                        total_bytes = total_bytes.saturating_sub(bytes);
                        index.total_bytes = total_bytes;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if index.files.remove(&key).is_some() {
                        count = count.saturating_sub(1);
                        total_bytes = total_bytes.saturating_sub(bytes);
                        index.total_bytes = total_bytes;
                    }
                }
                Err(_) => {}
            }
        }
        removed
    }

    fn ensure_index(&self) -> MutexGuard<'_, ArtIndex> {
        let mut index = lock_index(&self.index);
        if !index.loaded {
            index.files.clear();
            for (key, entry) in scan_disk_entries(&self.root) {
                let replace = index
                    .files
                    .get(&key)
                    .is_none_or(|existing| entry.format.priority() < existing.format.priority());
                if replace {
                    index.files.insert(key, entry);
                }
            }
            index.total_bytes = index.files.values().map(|entry| entry.bytes).sum();
            index.loaded = true;
        }
        index
    }

    fn shard_dir(&self, key: &str) -> PathBuf {
        self.root.join(&key[..key.len().min(2)])
    }

    fn entry_path(&self, key: &str, format: ArtFormat) -> PathBuf {
        self.shard_dir(key)
            .join(format!("{key}.{}", format.extension()))
    }
}

fn scan_disk_entries(root: &Path) -> Vec<(String, IndexedArt)> {
    let mut files = Vec::new();
    let Ok(shards) = std::fs::read_dir(root) else {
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
            let Some(format) = format_from_extension(extension) else {
                continue;
            };
            if !is_valid_key(key) || &key[..key.len().min(2)] != shard_name {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() {
                continue;
            }
            files.push((
                key.to_owned(),
                IndexedArt {
                    path: entry.path(),
                    format,
                    bytes: metadata.len(),
                    modified: metadata.modified().ok(),
                    access_sequence: 0,
                },
            ));
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "slktr-art-index-{name}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |duration| duration.as_nanos())
            ));
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn png_payload(fill: u8) -> Vec<u8> {
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.extend(std::iter::repeat_n(fill, 24));
        bytes
    }

    #[test]
    fn disk_index_evicts_in_batches_and_matches_reloaded_cache() {
        let temp = TempRoot::new("batch");
        let cache = ArtCache::with_root(temp.path()).with_limits(64, u64::MAX);
        let mut hashes = Vec::new();
        for index in 0..65u16 {
            let bytes = png_payload((index % 251) as u8);
            let mut unique = bytes.clone();
            unique.extend_from_slice(&index.to_le_bytes());
            let hash = art_thumb_hash(&unique);
            cache.put(&hash, &unique).unwrap();
            hashes.push(hash);
        }
        let len = cache.len();
        assert!(len < 64, "batch eviction should leave headroom, got {len}");
        assert!(len <= 64);
        assert!(cache.get(&hashes[0]).is_none(), "oldest entries evicted");
        assert!(
            cache.get(hashes.last().unwrap()).is_some(),
            "newest entry retained"
        );
        let reloaded = ArtCache::with_root(temp.path()).with_limits(64, u64::MAX);
        assert_eq!(reloaded.len(), len, "index matches persisted disk entries");
        assert!(reloaded.get(hashes.last().unwrap()).is_some());

        let removed_hash = hashes.last().unwrap().clone();
        assert!(cache.remove(&removed_hash));
        assert!(!cache.remove(&removed_hash));
        assert_eq!(cache.len(), len - 1);
        assert!(reloaded.get(&removed_hash).is_none());
        assert_eq!(reloaded.len(), len - 1);
    }
}
