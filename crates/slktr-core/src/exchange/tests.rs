//! Made-up libraries only. No file here comes from a real collection.

mod apple_music;
mod detect;
mod engine_dj;
mod engine_dj_write;
mod export;
mod formats;
mod import;
mod mixxx;
mod pioneer;
mod serato;
mod serato_sqlite;
mod traktor;
mod virtual_dj;

use super::LibraryExchange;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "slktr-exchange-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, contents).unwrap();
        path
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Links a folder. Windows needs no special rights for this kind.
fn link(target: &Path, at: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
    #[cfg(windows)]
    {
        // `mklink` takes `/` for the start of an option.
        let [at, target] = [at, target].map(|path| path.components().collect::<PathBuf>());
        let done = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([at, target])
            .output()
            .unwrap();
        assert!(done.status.success());
    }
}

/// Every file below a folder with its bytes and time, to prove that a read changed none.
fn contents(folder: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(contents(&path));
        } else {
            let modified = path.metadata().unwrap().modified().unwrap();
            found.insert(path.clone(), (std::fs::read(&path).unwrap(), modified));
        }
    }
    found
}

fn names(exchange: &LibraryExchange) -> Vec<(usize, &str, bool, Vec<usize>)> {
    exchange
        .walk_playlists()
        .into_iter()
        .map(|(depth, p)| (depth, p.name.as_str(), p.is_folder, p.tracks.clone()))
        .collect()
}

/// With one separator, so that all three systems check the paths of all three.
fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
