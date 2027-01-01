//! What SLKTR made on a drive.
//!
//! Anyone can change this file, so it is never believed: a path in it counts only inside SLKTR's
//! own folders, and a file counts as SLKTR's only while it still has the recorded size and time or
//! checksum.

use super::names;
use crate::track_meta::same_name_key;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub(super) const FILE: &str = "SLKTR/slktr-usb.json";
pub(super) const MUSIC: &str = "SLKTR/Music";
pub(super) const PLAYLISTS: &str = "SLKTR/Playlists";
pub(super) const REKORDBOX: &str = "SLKTR/rekordbox.xml";
pub(super) const CRATES: &str = "_Serato_/Subcrates";
pub(super) const ENGINE: &str = "Engine Library/Database2/m.db";

const VERSION: u32 = 1;
const MAX_FILE: u64 = 64_000_000;
pub(super) const MAX_MUSIC: usize = 200_000;
pub(super) const MAX_LISTS: usize = 50_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Music {
    /// Stands for the path on the computer. The path itself would tell others about it.
    pub key: String,
    pub path: String,
    /// The original when it was copied.
    pub size: u64,
    pub time: i64,
    /// The time of the copy. Its size is `size`.
    pub copy_time: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct List {
    pub path: String,
    /// Size and checksum. Two while one replaces the other, because the drive can go in between.
    pub made: Vec<(u64, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Manifest {
    pub version: u32,
    pub music: Vec<Music>,
    pub lists: Vec<List>,
    /// SLKTR made the `_Serato_` folder.
    pub serato: bool,
    /// The IDs of the Engine DJ databases that SLKTR made.
    pub engine: Vec<String>,
    /// IDs of Engine DJ databases that SLKTR was about to write when a run stopped. They count as
    /// SLKTR's only while the database on the drive has that ID.
    pub engine_pending: Vec<String>,
    /// What was chosen, so that the next export can start with it.
    pub crates: Vec<String>,
}

pub(super) enum Read {
    None,
    Good(Manifest),
    /// Nothing on the drive counts as SLKTR's then.
    Damaged,
    Newer,
}

impl Manifest {
    pub fn read(root: &Path) -> Result<Read, String> {
        let path = super::place(root, FILE);
        match super::plain_metadata(root, FILE) {
            Some(found) if found.is_file() && found.len() <= MAX_FILE => {}
            Some(_) => return Ok(Read::Damaged),
            None if super::plain_missing(root, FILE) => return Ok(Read::None),
            None => return Ok(Read::Damaged),
        }
        let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
        Ok(Self::parse(&bytes))
    }

    fn parse(bytes: &[u8]) -> Read {
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        match serde_json::from_slice::<Version>(bytes) {
            Ok(found) if found.version > VERSION => return Read::Newer,
            Ok(found) if found.version == VERSION => {}
            _ => return Read::Damaged,
        }
        let Ok(mut manifest) = serde_json::from_slice::<Self>(bytes) else {
            return Read::Damaged;
        };
        manifest.music.truncate(MAX_MUSIC);
        manifest.lists.truncate(MAX_LISTS);
        manifest.crates.truncate(MAX_LISTS);
        manifest.engine.truncate(100);
        manifest.engine_pending.truncate(100);
        manifest.music.retain(|music| is_music(&music.path));
        manifest.lists.retain(|list| is_list(&list.path));
        // Duplicates count once. The last entry of a key wins, as in `by_key`, and the first
        // entry of a list path wins, as in `list`.
        let mut keys = HashSet::new();
        manifest.music.reverse();
        manifest
            .music
            .retain(|music| keys.insert(music.key.clone()));
        manifest.music.reverse();
        let mut paths = HashSet::new();
        manifest
            .lists
            .retain(|list| paths.insert(same_name_key(&list.path)));
        let mut engine = HashSet::new();
        manifest.engine.retain(|id| engine.insert(id.clone()));
        let mut pending = HashSet::new();
        manifest
            .engine_pending
            .retain(|id| pending.insert(id.clone()));
        Read::Good(manifest)
    }

    pub fn bytes(&mut self) -> Vec<u8> {
        self.version = VERSION;
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Positions in `music` by key.
    pub fn by_key(&self) -> HashMap<String, usize> {
        let keys = self.music.iter().enumerate();
        keys.map(|(at, music)| (music.key.clone(), at)).collect()
    }

    pub fn list(&self, path: &str) -> &[(u64, u32)] {
        let found = self.lists.iter().find(|list| same_path(&list.path, path));
        found.map_or(&[], |list| &list.made)
    }

    /// Call this before a list is written, and [`Self::settle_list`] after.
    pub fn expect_list(&mut self, path: &str, made: (u64, u32)) {
        match self.lists.iter_mut().find(|l| same_path(&l.path, path)) {
            Some(list) => {
                list.made.retain(|old| *old != made);
                list.made.push(made);
                let extra = list.made.len().saturating_sub(3);
                list.made.drain(..extra);
            }
            None => self.lists.push(List {
                path: path.to_owned(),
                made: vec![made],
            }),
        }
    }

    pub fn settle_list(&mut self, path: &str, made: (u64, u32)) {
        if let Some(list) = self.lists.iter_mut().find(|l| same_path(&l.path, path)) {
            list.made = vec![made];
        }
    }
}

pub(super) fn same_path(a: &str, b: &str) -> bool {
    same_name_key(a) == same_name_key(b)
}

pub(super) fn is_music(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    matches!(parts.as_slice(), ["SLKTR", "Music", folder, file]
        if names::is_plain(folder) && names::is_plain(file))
}

pub(super) fn is_list(path: &str) -> bool {
    let inside = |folder: &str, end: &str| {
        path.strip_prefix(folder)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|name| names::is_plain(name) && name.ends_with(end))
    };
    path == REKORDBOX || path == ENGINE || inside(PLAYLISTS, ".m3u8") || inside(CRATES, ".crate")
}

/// 128-bit FNV-1a. Only has to tell the paths of one computer apart.
pub(super) fn key(path: &Path) -> String {
    let mut hash = 0x6c62272e07bb014262b821756295c58d_u128;
    for byte in crate::track_meta::path_cache_key(path).bytes() {
        hash = (hash ^ u128::from(byte)).wrapping_mul(0x0000000001000000000000000000013b);
    }
    format!("{hash:032x}")
}
