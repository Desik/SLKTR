//! Serato's `_Serato_` folder: the `database V2` file and one `.crate` file for each crate.
//!
//! Serato does not publish these formats. Both are records of a four letter tag, a big-endian
//! length and that many bytes, with UTF-16BE text. The hierarchy of crates is only in the file
//! name (`House%%Deep.crate`). Paths start at the root of the drive that holds `_Serato_`. Cues and
//! loops live inside the audio files, which are never opened here.
//!
//! Writing only ever creates or replaces `.crate` files. The database, the crate order and every
//! other file of Serato stay as they are.

use super::file::{read_limited, replace_checked};
use super::file_marks::has_marks;
use super::location::{LocationError, is_stream, parse_location};
use super::model::{ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange, file_title};
use super::warning::{WarningKind, Warnings};
use super::{ExportReport, Lists, check_unchanged, source_info};
use crate::track_meta::{MusicalKey, is_valid_bpm, path_cache_key, same_name_key};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Far above the database of a library of 100 000 tracks.
const MAX_DATABASE: u64 = 1_000_000_000;
const MAX_CRATE: u64 = 64_000_000;
/// One text value, in bytes. The longest path has 32 767 characters.
const MAX_TEXT: usize = 128 * 1024;
const MAX_TRACKS: usize = 1_000_000;
const MAX_ENTRIES: usize = 10_000_000;
const MAX_CRATES: usize = 20_000;
const MAX_FOLDER_DEPTH: usize = 64;
/// File systems allow 255 bytes, and the unfinished file needs some of them for its name.
const MAX_STEM: usize = 200;
const MAX_NAME: usize = 100;
const CRATE_VERSION: &str = "1.0/Serato ScratchLive Crate";
const SEPARATOR: &str = "%%";

// ── Records ───────────────────────────────────────────────────────────────────────────────

/// The records in `bytes`. A length that does not fit ends them with an `Err`.
fn records(mut bytes: &[u8]) -> impl Iterator<Item = Result<(&[u8; 4], &[u8]), ()>> {
    std::iter::from_fn(move || {
        if bytes.is_empty() {
            return None;
        }
        let found = bytes.split_first_chunk::<4>().and_then(|(tag, rest)| {
            let (length, rest) = rest.split_first_chunk::<4>()?;
            let length = usize::try_from(u32::from_be_bytes(*length)).ok()?;
            Some((tag, rest.split_at_checked(length)?))
        });
        match found {
            Some((tag, (data, rest))) => {
                bytes = rest;
                Some(Ok((tag, data)))
            }
            None => {
                bytes = &[];
                Some(Err(()))
            }
        }
    })
}

/// UTF-16BE, without the NULs some writers add at the end. `None` when it is damaged.
fn text(data: &[u8]) -> Option<String> {
    let (pairs, odd) = data.as_chunks::<2>();
    if !odd.is_empty() || data.len() > MAX_TEXT {
        return None;
    }
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
    let text = String::from_utf16(&units).ok()?;
    Some(text.trim_end_matches('\0').to_owned())
}

/// The version of a file that starts like a Serato file of this kind.
fn version(bytes: &[u8], kind: &str) -> Option<String> {
    let (tag, data) = records(bytes).next()?.ok()?;
    let version = text(data).filter(|_| tag == b"vrsn")?;
    (version.contains("Serato") && version.contains(kind)).then_some(version)
}

// ── Paths ─────────────────────────────────────────────────────────────────────────────────

fn has_drive(text: &str) -> bool {
    matches!(text.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic())
}

/// Where an external drive is mounted on macOS or Linux, as a number of folder names.
fn mount_length(parts: &[&str]) -> Option<usize> {
    match parts {
        ["Volumes" | "mnt" | "media", _, ..] => Some(2),
        ["run", "media", _, _, ..] => Some(4),
        _ => None,
    }
}

/// The root that the paths of a `_Serato_` folder start at, ending with a separator: a Windows
/// drive or share, the mount point when the folder is directly in the root of an external drive,
/// or else `/`.
pub(super) fn drive_root(serato: &str) -> String {
    let serato = serato.strip_prefix(r"\\?\").unwrap_or(serato);
    if has_drive(serato) {
        return format!("{}\\", &serato[..2]);
    }
    if serato.starts_with("\\\\") || serato.starts_with("//") {
        let mut parts = serato[2..].split(['/', '\\']);
        let (host, share) = (parts.next(), parts.next());
        return format!(
            "\\\\{}\\{}\\",
            host.unwrap_or_default(),
            share.unwrap_or_default()
        );
    }
    let mut parts: Vec<&str> = serato.split('/').filter(|part| !part.is_empty()).collect();
    parts.pop();
    let external = matches!(
        parts.as_slice(),
        ["Volumes" | "mnt" | "media", _] | ["media", _, _] | ["run", "media", _, _]
    );
    if external {
        format!("/{}/", parts.join("/"))
    } else {
        "/".to_owned()
    }
}

/// The full path of a `ptrk` or `pfil` value. `..` stops at the root of the drive.
pub(super) fn resolve(root: &str, entry: &str) -> Result<PathBuf, LocationError> {
    if is_stream(entry) {
        return Err(LocationError::Stream);
    }
    if entry.contains("://") {
        return Err(LocationError::Unsupported);
    }
    let windows = !root.starts_with('/');
    if has_drive(entry) || entry.starts_with("\\\\") || (!windows && entry.starts_with('/')) {
        return parse_location(entry);
    }
    let mut parts = Vec::new();
    // Elsewhere `\` can be part of a file name.
    for part in entry.split(|c| c == '/' || (windows && c == '\\')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        return Err(LocationError::Unsupported);
    }
    let separator = if windows { "\\" } else { "/" };
    parse_location(&format!("{root}{}", parts.join(separator)))
}

/// The `ptrk` value for `path`, or `None` when it is on another drive than the `_Serato_` folder.
pub(super) fn relative(folder: &str, path: &str) -> Option<String> {
    let folder = folder.strip_prefix(r"\\?\").unwrap_or(folder);
    let root = drive_root(folder);
    if !root.starts_with('/') {
        let root = root.replace('\\', "/");
        let path = path
            .strip_prefix(r"\\?\")
            .unwrap_or(path)
            .replace('\\', "/");
        let start = path.get(..root.len())?;
        return (start.to_lowercase() == root.to_lowercase())
            .then(|| path[root.len()..].to_owned());
    }
    let mount = |text: &str| {
        let parts: Vec<&str> = text.split('/').filter(|part| !part.is_empty()).collect();
        mount_length(&parts).map(|length| parts[..length].join("/"))
    };
    if root == "/" && mount(path) != mount(folder) {
        return None;
    }
    path.strip_prefix(&root).map(str::to_owned)
}

// ── Reading ───────────────────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Node {
    name: String,
    tracks: Vec<usize>,
    children: Vec<Node>,
}

impl Node {
    /// A crate with tracks and subcrates becomes a folder with a playlist of the same name in it,
    /// because other programs have folders or playlists, not both in one.
    fn into_playlist(self) -> ExchangePlaylist {
        let mut own = ExchangePlaylist::new(self.name.clone());
        own.tracks = self.tracks;
        if self.children.is_empty() {
            return own;
        }
        let mut children = Vec::new();
        if !own.tracks.is_empty() {
            children.push(own);
        }
        children.extend(self.children.into_iter().map(Node::into_playlist));
        ExchangePlaylist::folder(self.name, children)
    }
}

struct Reader {
    exchange: LibraryExchange,
    root: String,
    /// Positions in the exchange, by path.
    known: HashMap<String, usize>,
    crates: Node,
    entries: usize,
}

impl Reader {
    fn new(source: &Path, serato: &str, name: String) -> Self {
        let mut exchange = LibraryExchange::new(ExchangeFormat::Serato, name);
        exchange.source = source_info(ExchangeFormat::Serato, source);
        exchange.source.vendor = Some("Serato".to_owned());
        Self {
            exchange,
            root: drive_root(serato),
            known: HashMap::new(),
            crates: Node::default(),
            entries: 0,
        }
    }

    fn damaged(&mut self, example: &str) {
        self.exchange
            .warnings
            .add(WarningKind::DamagedRecord, example);
    }

    /// Adds a track, or finds the one with the same path. `Ok(None)` skips it.
    fn track(&mut self, entry: &str) -> Result<Option<(usize, bool)>, String> {
        let path = match resolve(&self.root, entry) {
            Ok(path) => path,
            Err(error) => {
                let kind = if error == LocationError::Stream {
                    WarningKind::Stream
                } else {
                    WarningKind::UnsupportedLocation
                };
                self.exchange.warnings.add(kind, entry);
                return Ok(None);
            }
        };
        let key = path_cache_key(&path);
        if let Some(&index) = self.known.get(&key) {
            return Ok(Some((index, false)));
        }
        let index = self.exchange.tracks.len();
        if index >= MAX_TRACKS {
            return Err("The Serato library has too many tracks.".into());
        }
        self.known.insert(key, index);
        self.exchange.tracks.push(ExchangeTrack {
            path,
            marks_unread: true,
            // Until the database describes it.
            details_unread: true,
            ..ExchangeTrack::default()
        });
        Ok(Some((index, true)))
    }

    fn database(&mut self, bytes: &[u8]) -> Result<(), String> {
        let found = version(bytes, "Database")
            .ok_or("The file \"database V2\" is not a Serato database.")?;
        self.exchange.source.vendor_version = Some(found);
        for record in records(bytes) {
            match record {
                Ok((b"otrk", data)) => self.database_track(data)?,
                Ok(_) => {}
                Err(()) => self.damaged("database V2"),
            }
        }
        Ok(())
    }

    fn database_track(&mut self, data: &[u8]) -> Result<(), String> {
        let mut fields = Vec::new();
        let mut entry = None;
        let mut damaged = false;
        for record in records(data) {
            match record {
                Ok((b"pfil", data)) => entry = text(data),
                Ok(field) => fields.push(field),
                Err(()) => damaged = true,
            }
        }
        if damaged || entry.is_none() {
            self.damaged("database V2");
        }
        let Some(entry) = entry else {
            return Ok(());
        };
        let Some((index, new)) = self.track(&entry)? else {
            return Ok(());
        };
        let warnings = &mut self.exchange.warnings;
        if !new {
            warnings.add(WarningKind::RepeatedTrackId, entry);
            return Ok(());
        }
        let track = &mut self.exchange.tracks[index];
        track.details_unread = false;
        for (tag, data) in fields {
            read_field(tag, data, track, warnings);
        }
        Ok(())
    }

    /// One crate, at the place in the tree that its file name says.
    fn add_crate(&mut self, bytes: &[u8], stem: &str) -> Result<(), String> {
        let names: Vec<&str> = stem
            .split(SEPARATOR)
            .filter(|name| !name.is_empty())
            .collect();
        if names.len() > MAX_FOLDER_DEPTH {
            return Err("The Serato crates have too many folders inside each other.".into());
        }
        let mut tracks = Vec::new();
        for record in records(bytes) {
            let data = match record {
                Ok((b"otrk", data)) => data,
                Ok(_) => continue,
                Err(()) => {
                    self.damaged(stem);
                    continue;
                }
            };
            self.entries += 1;
            if self.entries > MAX_ENTRIES {
                return Err("The Serato crates have too many entries.".into());
            }
            let entry = records(data)
                .map_while(Result::ok)
                .find(|(tag, _)| *tag == b"ptrk")
                .and_then(|(_, data)| text(data));
            match entry {
                Some(entry) if records(data).all(|record| record.is_ok()) => {
                    tracks.extend(self.track(&entry)?.map(|(index, _)| index));
                }
                _ => self.damaged(stem),
            }
        }
        let mut node = &mut self.crates;
        for name in if names.is_empty() {
            vec!["Untitled"]
        } else {
            names
        } {
            let found = node.children.iter().position(|child| child.name == name);
            let at = found.unwrap_or_else(|| {
                node.children.push(Node {
                    name: name.to_owned(),
                    ..Node::default()
                });
                node.children.len() - 1
            });
            node = &mut node.children[at];
        }
        node.tracks.append(&mut tracks);
        Ok(())
    }

    fn finish(mut self) -> LibraryExchange {
        let exchange = &mut self.exchange;
        exchange.playlists = self
            .crates
            .children
            .into_iter()
            .map(Node::into_playlist)
            .collect();
        exchange.complete &= [
            WarningKind::DamagedRecord,
            WarningKind::DamagedText,
            WarningKind::UnsupportedLocation,
        ]
        .iter()
        .all(|kind| exchange.warnings.count(*kind) == 0);
        self.exchange
    }
}

/// Serato writes times as `03:45.00`.
fn seconds(value: &str) -> Option<f64> {
    let mut total = 0.0;
    for (position, part) in value.split(':').enumerate() {
        let part: f64 = part.parse().ok()?;
        if position > 2 || !part.is_finite() || part < 0.0 {
            return None;
        }
        total = total * 60.0 + part;
    }
    (total > 0.0 && total.is_finite()).then_some(total)
}

fn read_field(tag: &[u8; 4], data: &[u8], track: &mut ExchangeTrack, warnings: &mut Warnings) {
    let name = match tag {
        b"tsng" | b"tart" | b"talb" | b"tgen" | b"tcom" | b"tlen" | b"tbpm" | b"tkey" => "",
        b"tgrp" => "Grouping",
        b"tcmp" => "Composer",
        b"tlbl" => "Label",
        b"ttyr" => "Year",
        b"trmx" => "Remixer",
        // The colour table of Serato's track colours is not certain for this value.
        b"ulbl" => {
            if !matches!(data, [_, 0xFF, 0xFF, 0xFF] | [0, 0, 0, 0]) {
                warnings.add(WarningKind::UnsupportedField, "Label color");
            }
            return;
        }
        // The file itself has these, or they are Serato's own bookkeeping.
        b"ttyp" | b"tsiz" | b"tbit" | b"tsmp" | b"tadd" => return,
        [b't', ..] => std::str::from_utf8(tag).unwrap_or("other text"),
        _ => return,
    };
    let Some(value) = text(data) else {
        warnings.add(WarningKind::DamagedText, "");
        return;
    };
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    if !name.is_empty() {
        warnings.add(WarningKind::UnsupportedField, name);
        return;
    }
    let owned = Some(value.to_owned());
    match tag {
        b"tsng" => track.title = owned,
        b"tart" => track.artist = owned,
        b"talb" => track.album = owned,
        b"tgen" => track.genre = owned,
        b"tcom" => track.comments = owned,
        b"tlen" => {
            track.duration = seconds(value);
            if track.duration.is_none() {
                warnings.add(WarningKind::UnsupportedField, "Length");
            }
        }
        b"tbpm" => match value.parse() {
            Ok(bpm) if is_valid_bpm(bpm) => track.bpm = Some(bpm),
            Ok(0.0) => {}
            _ => warnings.add(WarningKind::InvalidBpm, value),
        },
        _ => {
            track.key = MusicalKey::parse(value);
            if track.key.is_none() {
                warnings.add(WarningKind::UnknownKey, value);
            }
        }
    }
}

/// `Ok(None)` when nothing is there. Symlinks are not followed.
fn kind_of(path: &Path) -> Result<Option<fs::FileType>, String> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some(found.file_type())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Could not read {}: {error}", path.display())),
    }
}

/// The files in `folder` with this extension. Also counts those that cannot be used.
pub(super) fn files(
    folder: &Path,
    extension: &str,
) -> Result<(Vec<(String, PathBuf)>, usize), String> {
    let explain = |error| format!("Could not read {}: {error}", folder.display());
    let mut found = Vec::new();
    let mut unusable = 0;
    for entry in fs::read_dir(folder).map_err(explain)? {
        let entry = entry.map_err(explain)?;
        let path = entry.path();
        let matches = path
            .extension()
            .is_some_and(|end| end.eq_ignore_ascii_case(extension));
        // macOS leaves a `._name` file of its own beside each file on some drives.
        if !matches || entry.file_name().to_string_lossy().starts_with("._") {
            continue;
        }
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        match stem {
            Some(stem) if entry.file_type().map_err(explain)?.is_file() => {
                found.push((stem.to_owned(), path.clone()));
            }
            _ => unusable += 1,
        }
        if found.len() > MAX_CRATES {
            return Err("The Serato library has too many crates.".into());
        }
    }
    // A parent comes before its subcrates.
    found.sort_by_cached_key(|(stem, _)| {
        let parts: Vec<String> = stem.split(SEPARATOR).map(str::to_lowercase).collect();
        (parts, stem.clone())
    });
    Ok((found, unusable))
}

fn absolute(path: &Path) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    path.to_string_lossy().into_owned()
}

/// Reads a whole `_Serato_` folder. Missing audio files stay in it.
///
/// A folder without a database or crates is an error, and so is a database that is not Serato's.
/// A damaged record or crate only adds a warning and makes the result incomplete.
pub fn read(folder: &Path) -> Result<LibraryExchange, String> {
    let database = folder.join("database V2");
    let subcrates = folder.join("Subcrates");
    let database_kind = kind_of(&database)?;
    let crates_kind = kind_of(&subcrates)?;
    if database_kind.is_none() && crates_kind.is_none() {
        return Err(format!("{} is not a Serato folder.", folder.display()));
    }
    let mut reader = Reader::new(folder, &absolute(folder), "Serato".to_owned());
    match database_kind {
        Some(kind) if kind.is_file() => {
            let bytes = read_limited(&database, MAX_DATABASE)?;
            reader.database(&bytes)?;
        }
        Some(_) => reader.damaged("database V2 is not a plain file"),
        None => reader.damaged("no database V2"),
    }
    match crates_kind {
        Some(kind) if kind.is_dir() => {
            let (crates, unusable) = files(&subcrates, "crate")?;
            for _ in 0..unusable {
                reader.damaged("a crate that is not a plain file");
            }
            for (stem, path) in crates {
                match read_limited(&path, MAX_CRATE) {
                    Ok(bytes) if version(&bytes, "Crate").is_some() => {
                        reader.add_crate(&bytes, &stem)?;
                    }
                    _ => reader.damaged(&stem),
                }
            }
        }
        Some(_) => reader.damaged("Subcrates is not a plain folder"),
        None => reader.damaged("no Subcrates folder"),
    }
    let smart = folder.join("SmartCrates");
    if kind_of(&smart)?.is_some_and(|kind| kind.is_dir()) {
        for (stem, _) in files(&smart, "scrate")?.0 {
            reader.exchange.warnings.add(WarningKind::SmartCrate, stem);
        }
    }
    let exchange = reader.finish();
    check_unchanged(&exchange)?;
    Ok(exchange)
}

/// Reads one `.crate` file. Its tracks have a path and nothing else.
pub fn read_crate(path: &Path) -> Result<LibraryExchange, String> {
    let stem = file_title(path, "Serato");
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let serato = full.ancestors().find(|folder| {
        folder
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("_Serato_"))
    });
    // A crate that was copied elsewhere counts from the root of the drive it is on now.
    let mut reader = Reader::new(path, &absolute(serato.unwrap_or(&full)), stem.clone());
    if serato.is_none() && reader.root.starts_with('/') {
        reader.root = "/".to_owned();
    }
    let bytes = read_limited(path, MAX_CRATE)
        .map_err(|error| format!("Could not read Serato crate: {error}"))?;
    reader.exchange.source.vendor_version =
        Some(version(&bytes, "Crate").ok_or("This file is not a Serato crate.")?);
    reader.add_crate(&bytes, &stem)?;
    let exchange = reader.finish();
    check_unchanged(&exchange)?;
    Ok(exchange)
}

// ── Writing ───────────────────────────────────────────────────────────────────────────────

struct Crate {
    /// File name without `.crate`, with `%%` between the levels.
    stem: String,
    entries: Vec<String>,
}

/// A name that Windows, macOS and Serato accept as one level of a crate.
pub(super) fn clean_name(name: &str, nested: bool, has_children: bool) -> String {
    let mut clean: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    while clean.contains(SEPARATOR) {
        clean = clean.replace(SEPARATOR, "%");
    }
    let mut clean = clean.trim().trim_end_matches(['.', ' ']).to_owned();
    while clean.len() > MAX_NAME {
        clean.pop();
    }
    clean = clean.trim_end_matches(['.', ' ']).to_owned();
    // A `%` next to the separator would move the split, and a leading dot hides the file.
    if clean.starts_with('.') || (nested && clean.starts_with('%')) {
        clean.replace_range(..1, "-");
    }
    if has_children && clean.ends_with('%') {
        clean.pop();
        clean.push('-');
    }
    let device = clean.split('.').next().unwrap_or_default().trim_end();
    let device = device.to_ascii_uppercase();
    let numbered = device.len() == 4
        && (device.starts_with("COM") || device.starts_with("LPT"))
        && device.ends_with(|c: char| c.is_ascii_digit());
    if numbered || matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        clean.insert(0, '_');
    }
    if clean.is_empty() {
        "Untitled".to_owned()
    } else {
        clean
    }
}

struct Plan<'a> {
    exchange: &'a LibraryExchange,
    /// The `ptrk` value of each track, or why it has none.
    paths: Vec<Result<String, WarningKind>>,
    crates: Vec<Crate>,
    /// Stems in lower case, because Windows and macOS do not tell them apart.
    taken: HashSet<String>,
    written: HashSet<usize>,
    warnings: Warnings,
}

impl Plan<'_> {
    fn add(
        &mut self,
        playlist: &ExchangePlaylist,
        parent: &str,
        depth: usize,
    ) -> Result<(), String> {
        if depth >= MAX_FOLDER_DEPTH {
            return Err("The playlists have too many folders inside each other.".into());
        }
        let mut tracks = &playlist.tracks;
        let mut children = playlist.children.as_slice();
        // The reverse of reading a crate that has tracks and subcrates.
        if let Some((first, rest)) = children.split_first()
            && playlist.is_folder
            && tracks.is_empty()
            && !first.is_folder
            && first.children.is_empty()
            && !first.tracks.is_empty()
            && first.name == playlist.name
        {
            tracks = &first.tracks;
            children = rest;
        }
        let name = clean_name(&playlist.name, depth > 0, !children.is_empty());
        let prefix = if parent.is_empty() {
            String::new()
        } else {
            format!("{parent}{SEPARATOR}")
        };
        let mut chosen = name.clone();
        let mut number = 1;
        while !self
            .taken
            .insert(same_name_key(&format!("{prefix}{chosen}")))
        {
            number += 1;
            chosen = format!("{name} ({number})");
        }
        let stem = format!("{prefix}{chosen}");
        if stem.len() > MAX_STEM {
            return Err(format!(
                "The folders around \"{}\" make a file name that is too long. Shorten their names.",
                playlist.name
            ));
        }
        if chosen != playlist.name {
            self.warnings
                .add(WarningKind::RenamedPlaylist, playlist.name.clone());
        }
        let mut entries = Vec::with_capacity(tracks.len());
        for &index in tracks {
            match self.paths.get(index) {
                Some(Ok(entry)) => {
                    entries.push(entry.clone());
                    self.written.insert(index);
                }
                Some(Err(kind)) => {
                    let path = self.exchange.tracks[index].path.display().to_string();
                    self.warnings.add(*kind, path);
                }
                None => return Err("A playlist points to a track that does not exist.".into()),
            }
        }
        self.crates.push(Crate {
            stem: stem.clone(),
            entries,
        });
        if self.crates.len() > MAX_CRATES {
            return Err("There are too many playlists for Serato.".into());
        }
        for child in children {
            self.add(child, &stem, depth + 1)?;
        }
        Ok(())
    }

    /// Counts what the crates cannot hold.
    fn count_losses(&mut self) {
        for (index, track) in self.exchange.tracks.iter().enumerate() {
            if !self.written.contains(&index) {
                continue;
            }
            for (field, present) in [
                (
                    "memory cues",
                    track.cues.iter().any(|cue| cue.hot_cue().is_none()),
                ),
                ("beat grid", !track.tempo.is_empty()),
                ("BPM", track.bpm.is_some()),
                ("key", track.key.is_some()),
                ("rating", track.rating.is_some()),
                ("color", track.color.is_some()),
                ("comments", track.comments.is_some()),
                ("genre", track.genre.is_some()),
                ("album", track.album.is_some()),
                ("title", track.title.is_some()),
                ("artist", track.artist.is_some()),
            ] {
                if present {
                    self.warnings.add(WarningKind::NotInFormat, field);
                }
            }
            track.warn_slktr_only(&mut self.warnings);
            if has_marks(track) {
                self.warnings.add(WarningKind::MarksNotWritten, "");
            }
        }
        let listed: HashSet<usize> = self
            .exchange
            .walk_playlists()
            .iter()
            .flat_map(|(_, playlist)| playlist.tracks.iter().copied())
            .collect();
        let unlisted = self.exchange.tracks.len().saturating_sub(listed.len());
        self.warnings
            .add_many(WarningKind::UnlistedTrack, unlisted, "");
    }
}

fn record(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(tag);
    // The limits on entries and paths keep every record far below 4 GB.
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn crate_bytes(entries: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    record(&mut out, b"vrsn", &utf16(CRATE_VERSION));
    for entry in entries {
        let mut track = Vec::new();
        record(&mut track, b"ptrk", &utf16(entry));
        record(&mut out, b"otrk", &track);
    }
    out
}

/// The crates that are already there, by stem in lower case.
fn existing(subcrates: &Path) -> Result<HashMap<String, PathBuf>, String> {
    let mut found = HashMap::new();
    if !subcrates.is_dir() {
        return Ok(found);
    }
    let explain = |error| format!("Could not read {}: {error}", subcrates.display());
    for entry in fs::read_dir(subcrates).map_err(explain)? {
        let path = entry.map_err(explain)?.path();
        let is_crate = path
            .extension()
            .is_some_and(|end| end.eq_ignore_ascii_case("crate"));
        if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
            && is_crate
        {
            found.insert(same_name_key(stem), path.clone());
        }
    }
    Ok(found)
}

/// Writes one crate for each playlist and folder into `<folder>/Subcrates`.
///
/// A crate of the same name can hold work that was done in Serato. It is only replaced when
/// `copies` names a folder, and only after a checked copy of every such crate is in there.
/// Without `copies`, nothing is written when such a crate has other contents. Nothing is ever
/// deleted, apart from the new files of an export that failed halfway.
pub fn write(
    exchange: &LibraryExchange,
    folder: &Path,
    copies: Option<&Path>,
) -> Result<ExportReport, String> {
    let Prepared {
        mut report, jobs, ..
    } = prepare(exchange, folder)?;
    let old: Vec<&Path> = jobs
        .iter()
        .filter(|job| !job.new)
        .map(|job| job.target.as_path())
        .collect();
    if !old.is_empty() {
        let Some(copies) = copies else {
            let mut names: Vec<String> = jobs
                .iter()
                .filter(|job| !job.new)
                .map(|job| job.stem.clone())
                .collect();
            let more = names.len().saturating_sub(10);
            names.truncate(10);
            let mut names = names.join(", ");
            if more > 0 {
                names = format!("{names} and {more} more");
            }
            return Err(format!(
                "These crates already exist with other contents: {names}. Nothing was written."
            ));
        };
        let saved = crate::backup::copy_crates(copies, &old, MAX_CRATE).map_err(|error| {
            format!("Nothing was written, because a crate could not be copied first: {error}")
        })?;
        report.copies = Some(saved);
    }
    if !jobs.is_empty() {
        fs::create_dir_all(&report.path)
            .map_err(|error| format!("Could not create {}: {error}", report.path.display()))?;
    }
    put(&jobs, report.copies.as_deref())?;
    Ok(report)
}

/// What [`write`] would report, the crates it would replace, and the tracks that are in a crate.
/// Writes nothing.
pub(super) fn plan(
    exchange: &LibraryExchange,
    folder: &Path,
) -> Result<(ExportReport, Vec<String>, Vec<usize>), String> {
    let Prepared {
        report,
        jobs,
        tracks,
    } = prepare(exchange, folder)?;
    let old = jobs.into_iter().filter(|job| !job.new);
    Ok((report, old.map(|job| job.stem).collect(), tracks))
}

struct Prepared {
    report: ExportReport,
    jobs: Vec<CrateJob>,
    tracks: Vec<usize>,
}

/// One crate file that has to change.
pub(super) struct CrateJob {
    pub stem: String,
    pub target: PathBuf,
    pub bytes: Vec<u8>,
    pub new: bool,
}

/// Works out the crates. Looks at no file.
fn crates<'a>(exchange: &'a LibraryExchange, folder: &Path) -> Result<Plan<'a>, String> {
    let serato = absolute(folder);
    let root = drive_root(&serato);
    let paths = exchange
        .tracks
        .iter()
        .map(|track| {
            let path = track.path.to_str().ok_or(WarningKind::UnwritablePath)?;
            let entry = relative(&serato, path).ok_or(WarningKind::OtherDrive)?;
            // Whatever Serato cannot lead back to the same file is not written.
            let back = resolve(&root, &entry).map_err(|_| WarningKind::UnwritablePath)?;
            let same = relative(&serato, &back.to_string_lossy()).as_ref() == Some(&entry);
            let too_long = entry.len() > MAX_TEXT / 2;
            (same && !too_long)
                .then_some(entry)
                .ok_or(WarningKind::UnwritablePath)
        })
        .collect();
    let mut plan = Plan {
        exchange,
        paths,
        crates: Vec::new(),
        taken: HashSet::new(),
        written: HashSet::new(),
        warnings: exchange.warnings.clone(),
    };
    for playlist in &exchange.playlists {
        plan.add(playlist, "", 0)?;
    }
    plan.count_losses();
    Ok(plan)
}

/// Every crate as it would be written into a `_Serato_` folder that has none, with its file name.
pub(super) fn render(exchange: &LibraryExchange, folder: &Path) -> Result<Lists, String> {
    let plan = crates(exchange, folder)?;
    let mut files = Vec::new();
    for list in &plan.crates {
        let bytes = crate_bytes(&list.entries);
        if bytes.len() as u64 > MAX_CRATE {
            return Err(format!("The crate \"{}\" is too large.", list.stem));
        }
        files.push((format!("{}.crate", list.stem), bytes));
    }
    Ok((files, plan.warnings))
}

fn prepare(exchange: &LibraryExchange, folder: &Path) -> Result<Prepared, String> {
    let plan = crates(exchange, folder)?;
    // Every file is checked before the first one is written.
    let subcrates = folder.join("Subcrates");
    let present = existing(&subcrates)?;
    let mut jobs = Vec::new();
    let mut total = 0usize;
    for list in &plan.crates {
        let bytes = crate_bytes(&list.entries);
        total += bytes.len();
        if bytes.len() as u64 > MAX_CRATE || total as u64 > MAX_DATABASE {
            return Err(format!("The crate \"{}\" is too large.", list.stem));
        }
        let old = present.get(&same_name_key(&list.stem));
        let target = old
            .cloned()
            .unwrap_or_else(|| subcrates.join(format!("{}.crate", list.stem)));
        match kind_of(&target)? {
            Some(kind) if !kind.is_file() => {
                return Err(format!("{} is not a plain file.", target.display()));
            }
            Some(_) if read_limited(&target, MAX_CRATE).is_ok_and(|found| found == bytes) => {}
            found => jobs.push(CrateJob {
                stem: list.stem.clone(),
                target,
                bytes,
                new: found.is_none(),
            }),
        }
    }
    let mut tracks: Vec<usize> = plan.written.into_iter().collect();
    tracks.sort_unstable();
    Ok(Prepared {
        report: ExportReport {
            path: subcrates,
            tracks: tracks.len(),
            playlists: plan.crates.len(),
            warnings: plan.warnings,
            copies: None,
        },
        jobs,
        tracks,
    })
}

/// Writes the crates in turn. A failure removes the new files written so far. A crate that is no
/// longer the same as its copy in `copies` was changed meanwhile, and stays.
pub(super) fn put(jobs: &[CrateJob], copies: Option<&Path>) -> Result<(), String> {
    for (done, job) in jobs.iter().enumerate() {
        let CrateJob { target, bytes, .. } = job;
        let result = replace_checked(
            target,
            |file| file.write_all(bytes),
            |partial| {
                if let (false, Some(copies), Some(name)) = (job.new, copies, target.file_name())
                    && read_limited(target, MAX_CRATE)?
                        != read_limited(&copies.join(name), MAX_CRATE)?
                {
                    return Err("another program changed it just now".into());
                }
                let back = read_limited(partial, MAX_CRATE)?;
                if back == *bytes && version(&back, "Crate").is_some() {
                    Ok(())
                } else {
                    Err("it reads back differently".into())
                }
            },
        );
        if let Err(error) = result {
            let (mut removed, mut replaced) = (0, 0);
            for job in &jobs[..done] {
                if !job.new {
                    replaced += 1;
                } else if fs::remove_file(&job.target).is_ok() {
                    removed += 1;
                }
            }
            return Err(format!(
                "{error}. Removed the {removed} new crate(s) of this export again. \
                 {replaced} crate(s) had already been replaced.{}",
                copies.map_or(String::new(), |copies| format!(
                    " Copies of the old ones are in {}.",
                    copies.display()
                ))
            ));
        }
    }
    Ok(())
}
