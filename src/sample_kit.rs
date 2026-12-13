//! A complete selector preset is decoded off the UI thread before any pad changes.
use crate::audio::sampler::{PAD_COUNT, SampleBank};
use crate::audio::track::Track;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

pub const KITS: [(&str, &str); 6] = [
    ("REGGAE", "Reggae"),
    ("ROOTS", "Roots"),
    ("STEPPERS", "Steppers"),
    ("GRIME", "Grime"),
    ("UK GARAGE", "UK Garage"),
    ("WHEELS + FX", "Wheels + FX"),
];

pub struct PendingKit {
    pub index: usize,
    pub worker: JoinHandle<Result<SampleBank, String>>,
}

/// The numbered filenames are the pad map. Never rely on directory iteration order.
pub(crate) fn decode(root: &Path, preset: &str) -> Result<SampleBank, String> {
    let folder = root.join(preset);
    let mut files = Vec::with_capacity(PAD_COUNT);
    for entry in std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"))
        {
            files.push(path);
        }
    }
    if files.len() != PAD_COUNT {
        return Err(format!("{preset}: expected {PAD_COUNT} FLAC files"));
    }
    files.sort_unstable();
    let mut bank = SampleBank::empty();
    for (index, path) in files.iter().enumerate() {
        let prefix = format!("{:02} - ", index + 1);
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.strip_prefix(&prefix))
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| format!("{preset}: expected {prefix}<name>.flac"))?;
        let track = Track::from_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        bank.slots[index] = Some(Arc::new(track.with_name(name.to_uppercase())));
    }
    Ok(bank)
}

/// Releases must load their own presets, even when run on the build machine.
pub(crate) fn bundled_root() -> PathBuf {
    let mut root = std::env::current_exe().map_or_else(
        |_| PathBuf::new(),
        |path| {
            let mut root = path;
            root.pop();
            root
        },
    );
    root.push("Library/Presets");
    if cfg!(debug_assertions) && !root.is_dir() {
        // `cargo run` and `cargo test` start in the package root. Prefer it so moving the
        // checkout does not leave a stale compile-time path in cached test binaries.
        let local = std::env::current_dir()
            .map(|dir| dir.join("assets/presets"))
            .unwrap_or_default();
        root = if local.is_dir() {
            local
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/presets")
        };
    }
    root
}

pub fn load(index: usize) -> Result<PendingKit, String> {
    let &(_, slug) = KITS.get(index).ok_or("Unknown sample preset")?;
    let worker = std::thread::Builder::new()
        .name("sample-kit".into())
        .spawn(move || decode(&bundled_root(), slug))
        .map_err(|e| e.to_string())?;
    Ok(PendingKit { index, worker })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_presets_decode_in_pad_order() {
        let root = bundled_root();
        for (_, slug) in KITS {
            let bank = decode(&root, slug).unwrap();
            assert!(bank.slots.iter().all(Option::is_some));
            if slug == "Roots" {
                assert_eq!(bank.name(9), Some("ORGAN BUBBLE 72"));
                assert_eq!(bank.name(10), Some("GUITAR SKANK"));
            }
            if slug == "UK Garage" {
                assert_eq!(bank.name(8), Some("SKIP HATS"));
                assert_eq!(bank.name(9), Some("TWO STEP"));
            }
            if slug == "Wheels + FX" {
                assert_eq!(bank.name(9), Some("TRIPLE HORN"));
                assert_eq!(bank.name(15), Some("DANCE WHISTLE"));
            }
        }
    }
}
