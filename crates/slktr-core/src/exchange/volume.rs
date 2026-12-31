//! Which drive it is, not only at which letter or folder it is now.
//!
//! A USB drive gets another letter from time to time, and another drive gets the old one. The
//! number that the drive was given when it was formatted stays with it. SLKTR has no unsafe code
//! to ask the system with, so it asks a program of the system.

use crate::track_meta::path_cache_key;
use std::path::{Component, Path, PathBuf, Prefix};
use std::time::Duration;

/// Long enough for a sleeping drive.
const WAIT: Duration = Duration::from_secs(8);

/// A drive that can be told from every other one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    /// Its number, in small letters and without `/`.
    pub id: String,
    /// Where it is now.
    pub root: PathBuf,
}

/// What a folder with a library is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Drive {
    /// Not the root of a drive, for example a copy on the hard disk. Its path is its identity.
    Folder,
    Known(Volume),
    /// The root of a drive that does not say which one it is.
    Unknown,
}

/// Tests put a made-up answer in the place of [`drive_at`].
pub(super) type AskDrive = fn(&Path) -> Drive;

/// What the key of a source on a known drive starts with.
pub(super) const KEY: &str = "volume:";

/// The identity of a source in the library. Without a volume, that is its path. With one, it is
/// the volume and the place on it, whatever its letter is now.
pub fn source_key(path: &Path, volume: Option<&Volume>) -> String {
    let key = path_cache_key(path);
    volume
        .and_then(|volume| {
            let inside = below(&key, &path_cache_key(&volume.root))?;
            Some(format!("{KEY}{}/{inside}", volume.id))
        })
        .unwrap_or(key)
}

/// The volume of a source as the library stores it: the reverse of [`source_key`].
pub(super) fn stored_volume(key: &str, path: &Path) -> Option<Volume> {
    let (id, inside) = key.strip_prefix(KEY)?.split_once('/')?;
    let root = path.ancestors().nth(inside.split('/').count())?;
    Some(Volume {
        id: id.to_owned(),
        root: root.to_owned(),
    })
}

/// The part of a path key below the folder with the key `folder`.
pub(super) fn below<'a>(key: &'a str, folder: &str) -> Option<&'a str> {
    key.strip_prefix(folder.trim_end_matches('/'))?
        .strip_prefix('/')
        .filter(|inside| !inside.is_empty())
}

/// Asks the system. Waits for the drive, for some seconds at most.
pub(super) fn drive_at(root: &Path) -> Drive {
    let id = if cfg!(windows) {
        match windows_letter(root) {
            Some(letter) => windows_id(letter),
            None => return Drive::Folder,
        }
    } else if cfg!(target_os = "macos") {
        if root.parent() != Some(Path::new("/Volumes")) {
            return Drive::Folder;
        }
        mac_id(root)
    } else {
        let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
        match super::detect::mounted_device(&mounts, root) {
            Some(device) if root != Path::new("/") => linux_id(Path::new(&device)),
            _ => return Drive::Folder,
        }
    };
    match id {
        Some(id) => Drive::Known(Volume {
            id,
            root: root.to_owned(),
        }),
        None => Drive::Unknown,
    }
}

/// `E` for `E:\`, and nothing for a folder.
fn windows_letter(root: &Path) -> Option<char> {
    let mut parts = root.components();
    let letter = match parts.next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => char::from(letter),
            _ => return None,
        },
        _ => return None,
    };
    let rest_is_root = parts.next() == Some(Component::RootDir) && parts.next().is_none();
    (rest_is_root && letter.is_ascii_alphabetic()).then_some(letter)
}

fn windows_id(letter: char) -> Option<String> {
    let system = std::env::var_os("SystemRoot")?;
    let program = Path::new(&system).join(r"System32\cmd.exe");
    let drive = format!("{letter}:");
    let answer = super::detect::output(&program, &["/d", "/c", "vol", &drive], WAIT)?;
    serial_number(&answer)
}

/// The number at the end of the last line, whatever the language: `Volume Serial Number is
/// 1A2B-3C4D`. The line before has the name of the drive, which could look like a number too.
pub(super) fn serial_number(answer: &[u8]) -> Option<String> {
    let line = answer
        .split(|byte| matches!(byte, b'\r' | b'\n'))
        .rfind(|line| !line.trim_ascii().is_empty())?;
    let word = line
        .trim_ascii()
        .rsplit(|byte| !byte.is_ascii_alphanumeric() && *byte != b'-')
        .find(|word| !word.is_empty())?;
    let word = std::str::from_utf8(word).ok()?;
    let (high, low) = word.split_once('-')?;
    let is_half = |half: &str| half.len() == 4 && half.bytes().all(|b| b.is_ascii_hexdigit());
    // A drive without a number says 0.
    (is_half(high) && is_half(low) && word != "0000-0000").then(|| word.to_ascii_lowercase())
}

fn mac_id(root: &Path) -> Option<String> {
    let program = Path::new("/usr/sbin/diskutil");
    let answer = super::detect::output(program, &["info", "-plist", root.to_str()?], WAIT)?;
    volume_uuid(std::str::from_utf8(&answer).ok()?)
}

pub(super) fn volume_uuid(plist: &str) -> Option<String> {
    let (_, rest) = plist.split_once("<key>VolumeUUID</key>")?;
    let (id, _) = rest
        .trim_start()
        .strip_prefix("<string>")?
        .split_once("</string>")?;
    usable(id)
}

fn linux_id(device: &Path) -> Option<String> {
    let device = std::fs::canonicalize(device).ok()?;
    let names = std::fs::read_dir("/dev/disk/by-uuid").ok()?;
    names
        .take(1000)
        .flatten()
        .find(|name| std::fs::canonicalize(name.path()).is_ok_and(|found| found == device))
        .and_then(|name| usable(name.file_name().to_str()?))
}

fn usable(id: &str) -> Option<String> {
    let id = id.trim().to_ascii_lowercase();
    let plain = id.len() >= 4
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && id.bytes().any(|b| !matches!(b, b'0' | b'-'));
    plain.then_some(id)
}
