//! A complete selector preset is decoded off the UI thread before any pad changes.
use crate::audio::sampler::{PAD_COUNT, SampleBank};
use crate::audio::track::Track;
use serde::{Deserialize, Serialize};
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

pub const KIT_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SamplePadEntry {
    pub slot: usize,
    pub name: String,
    pub path: Option<PathBuf>,
    pub gain: f32,
    pub start: f32,
    pub echo_send: f32,
    pub reverb_send: f32,
    pub loop_mode: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SampleKitFile {
    pub schema_version: u32,
    pub name: String,
    pub pads: Vec<SamplePadEntry>,
}

pub struct LoadedKit {
    pub bundled_index: Option<usize>,
    pub name: String,
    pub bank: SampleBank,
    pub paths: [Option<PathBuf>; PAD_COUNT],
    pub pad_params: Option<Vec<SamplePadEntry>>,
}

pub struct PendingKit {
    pub worker: JoinHandle<Result<LoadedKit, String>>,
}

/// The numbered filenames are the pad map. Never rely on directory iteration order.
pub(crate) fn decode_with_paths(
    root: &Path,
    preset: &str,
) -> Result<(SampleBank, [Option<PathBuf>; PAD_COUNT]), String> {
    let folder = root.join(preset);
    let mut files = Vec::with_capacity(PAD_COUNT);
    for entry in std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
            continue;
        }
        let path = entry.path();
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
    let mut paths: [Option<PathBuf>; PAD_COUNT] = std::array::from_fn(|_| None);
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
        paths[index] = Some(path.clone());
    }
    Ok((bank, paths))
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn decode(root: &Path, preset: &str) -> Result<SampleBank, String> {
    decode_with_paths(root, preset).map(|(bank, _)| bank)
}

#[cfg(target_os = "macos")]
const INCLUDE_APP_BUNDLE_RESOURCES: bool = true;
#[cfg(not(target_os = "macos"))]
const INCLUDE_APP_BUNDLE_RESOURCES: bool = false;

fn preset_root_candidates(
    exe_dir: &Path,
    include_app_bundle_resources: bool,
    current_dir: Option<&Path>,
    manifest_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::with_capacity(4);
    candidates.push(exe_dir.join("Library").join("Presets"));
    if include_app_bundle_resources {
        candidates.push(
            exe_dir
                .join("..")
                .join("Resources")
                .join("Library")
                .join("Presets"),
        );
    }
    if let Some(dir) = current_dir {
        candidates.push(dir.join("assets").join("presets"));
    }
    if let Some(dir) = manifest_dir {
        candidates.push(dir.join("assets").join("presets"));
    }
    candidates
}

fn resolve_preset_root(candidates: &[PathBuf]) -> PathBuf {
    candidates
        .iter()
        .find(|candidate| candidate.is_dir())
        .cloned()
        .unwrap_or_else(|| candidates.first().cloned().unwrap_or_default())
}

/// Releases must load their own presets, even when run on the build machine.
pub(crate) fn bundled_root() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    #[cfg(debug_assertions)]
    let current_dir = std::env::current_dir().ok();
    #[cfg(not(debug_assertions))]
    let current_dir: Option<PathBuf> = None;
    #[cfg(debug_assertions)]
    let manifest_dir: Option<&Path> = Some(Path::new(env!("CARGO_MANIFEST_DIR")));
    #[cfg(not(debug_assertions))]
    let manifest_dir: Option<&Path> = None;
    let candidates = preset_root_candidates(
        &exe_dir,
        INCLUDE_APP_BUNDLE_RESOURCES,
        current_dir.as_deref(),
        manifest_dir,
    );
    resolve_preset_root(&candidates)
}

pub fn load(index: usize) -> Result<PendingKit, String> {
    let &(label, slug) = KITS.get(index).ok_or("Unknown sample preset")?;
    let name = label.to_owned();
    let worker = std::thread::Builder::new()
        .name("sample-kit".into())
        .spawn(move || {
            let (bank, paths) = decode_with_paths(&bundled_root(), slug)?;
            Ok(LoadedKit {
                bundled_index: Some(index),
                name,
                bank,
                paths,
                pad_params: None,
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(PendingKit { worker })
}

pub fn save_file(path: &Path, kit: &SampleKitFile) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(kit).map_err(|e| format!("{e}"))?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp_path = PathBuf::from(tmp);
    std::fs::write(&tmp_path, json)
        .map_err(|e| format!("could not write {}: {e}", tmp_path.display()))?;
    if let Err(error) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp_path, path).map_err(|_| {
            let _ = std::fs::remove_file(&tmp_path);
            format!("could not replace {}: {error}", path.display())
        })?;
    }
    Ok(())
}

pub fn load_file(path: PathBuf) -> Result<PendingKit, String> {
    let json = std::fs::read_to_string(&path)
        .map_err(|e| format!("could not read {}: {e}", path.display()))?;
    let mut kit: SampleKitFile = serde_json::from_str(&json)
        .map_err(|e| format!("invalid sample kit JSON in {}: {e}", path.display()))?;
    if kit.schema_version != KIT_SCHEMA_VERSION {
        return Err(format!(
            "unsupported sample kit schema version {}",
            kit.schema_version
        ));
    }
    if kit.name.trim().is_empty()
        && let Some(stem) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        kit.name = stem.to_owned();
    }
    let worker = std::thread::Builder::new()
        .name("sample-kit-file".into())
        .spawn(move || {
            let mut bank = SampleBank::empty();
            let mut paths: [Option<PathBuf>; PAD_COUNT] = std::array::from_fn(|_| None);
            for entry in &kit.pads {
                if entry.slot >= PAD_COUNT {
                    continue;
                }
                if let Some(pad_path) = &entry.path {
                    let track = Track::from_file(pad_path).map_err(|e| {
                        format!("pad {:02} ({}): {e}", entry.slot + 1, pad_path.display())
                    })?;
                    let label = if entry.name.trim().is_empty() {
                        track.name().to_owned()
                    } else {
                        entry.name.clone()
                    };
                    bank.slots[entry.slot] = Some(Arc::new(track.with_name(label)));
                    paths[entry.slot] = Some(pad_path.clone());
                }
            }
            Ok(LoadedKit {
                bundled_index: None,
                name: kit.name,
                bank,
                paths,
                pad_params: Some(kit.pads),
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(PendingKit { worker })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_root_resolves_candidates_in_order_preferring_existing_directory() {
        let exe_dir = Path::new("/Applications/SLKTR.app/Contents/MacOS");
        let cwd = Path::new("/tmp/slktr-cwd");
        let manifest_dir = Path::new("/tmp/slktr-manifest");
        let candidates = preset_root_candidates(exe_dir, true, Some(cwd), Some(manifest_dir));
        assert_eq!(
            candidates,
            vec![
                exe_dir.join("Library").join("Presets"),
                exe_dir
                    .join("..")
                    .join("Resources")
                    .join("Library")
                    .join("Presets"),
                cwd.join("assets").join("presets"),
                manifest_dir.join("assets").join("presets"),
            ],
            "candidate order should prefer portable, then macOS resources, then debug fallbacks"
        );
        let release_candidates = preset_root_candidates(exe_dir, true, None, None);
        assert_eq!(
            release_candidates,
            vec![
                exe_dir.join("Library").join("Presets"),
                exe_dir
                    .join("..")
                    .join("Resources")
                    .join("Library")
                    .join("Presets"),
            ],
            "release candidates should omit debug fallbacks"
        );

        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let base =
            std::env::temp_dir().join(format!("slktr-kit-root-{}-{stamp}", std::process::id()));
        let contents = base.join("SLKTR.app").join("Contents");
        let exe_dir = contents.join("MacOS");
        let resources = contents.join("Resources").join("Library").join("Presets");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::create_dir_all(&resources).unwrap();
        std::fs::create_dir_all(base.join("cwd").join("assets").join("presets")).unwrap();
        let candidates =
            preset_root_candidates(&exe_dir, true, Some(&base.join("cwd")), Some(&base));
        assert_eq!(
            resolve_preset_root(&candidates),
            candidates[1],
            "resolution should skip non-existent portable root and use macOS resources"
        );

        let portable = candidates[0].clone();
        std::fs::create_dir_all(&portable).unwrap();
        assert_eq!(
            resolve_preset_root(&candidates),
            portable,
            "resolution should prefer an existing portable root"
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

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
