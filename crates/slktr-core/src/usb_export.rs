//! Crates with their music on a USB drive.
//!
//! [`plan`] looks at the drive and writes nothing. [`run`] does what the plan says. The music on
//! the computer is only read.
//!
//! On the drive, everything is in the folder `SLKTR`, apart from the Serato crates and the Engine DJ
//! database, which those programs look for in the root. What SLKTR did not make there is never
//! changed. Nothing is deleted. A run that stops halfway leaves finished files and the old lists,
//! and the next run goes on from there.
//!
//! All of this waits for drives. Call it from a worker.

mod copy;
mod drives;
mod manifest;
mod names;
mod players;
#[cfg(test)]
mod tests;

pub use drives::{FileSystem, UsbDrive, drives};
pub use names::RenameReason;
pub use players::PlayerNote;

use crate::exchange::{
    ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange, Lists, Warnings,
    crates_for_drive, engine_dj, engine_dj_write, playlists_for_drive, rekordbox,
};
use crate::track_meta::same_name_key;
use copy::{Fault, Target, checksum};
use manifest::{CRATES, ENGINE, MUSIC, Manifest, PLAYLISTS, REKORDBOX, Read, same_path};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// What a file takes up at least. Large drives give space in blocks of this size.
const BLOCK: u64 = 128 * 1024;
/// Kept free for lists and the drive's own tables.
const RESERVE: u64 = 16 * 1024 * 1024;
const LIST_BYTES: u64 = 4 * 1024;
/// How often the manifest is saved while music is copied.
const SAVE_EVERY: usize = 20;
/// The largest list that is copied to the computer before it is replaced.
const MAX_LIST: u64 = 2_000_000_000;

/// A kind of list beside the M3U8 playlists, which are always there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UsbList {
    /// For Rekordbox on a computer. No player reads it. Its paths hold the letter of the drive.
    Rekordbox,
    Serato,
    /// No player has confirmed that it accepts this.
    EngineDj,
}

/// Why a kind of list is left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// The drive has a library that SLKTR did not make.
    OtherLibrary,
    /// The database was not closed, so it cannot be replaced safely.
    InUse,
    /// The database could not be read, so nobody knows whose it is.
    Unreadable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsbOptions {
    pub lists: Vec<UsbList>,
    /// Replace the lists in [`UsbPlan::changed_lists`]. They are copied to the computer first.
    pub replace_lists: bool,
    /// Replace the copies in [`Action::Changed`]. What another program wrote into them is lost.
    pub replace_tracks: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The file is not on the computer.
    NotFound,
    /// FAT32 cannot hold a file of 4 GB or more.
    TooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Copy,
    /// The original changed since SLKTR copied it.
    Update,
    Unchanged,
    /// Another program changed the copy on the drive. It stays.
    Changed,
    Skip(Missing),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsbTrack {
    pub source: PathBuf,
    pub title: String,
    /// The place on the drive, with `/`.
    pub place: String,
    pub action: Action,
    /// The file name on the drive differs from the one on the computer.
    pub renamed: bool,
    /// Why the file name on the drive differs from the one on the computer. Present exactly when
    /// `renamed` is true.
    pub rename_reason: Option<RenameReason>,
    /// Why older players may not play it.
    pub players: Option<PlayerNote>,
    size: u64,
    time: i64,
    /// The copy on the drive that the manifest records as SLKTR's, when the plan relied on it.
    /// The run checks it again before it trusts or replaces that copy.
    copy: Option<(u64, i64)>,
    /// The user agreed to replace a copy another program changed.
    replace: bool,
}

impl UsbTrack {
    /// Why the file name on the drive differs, as a method.
    pub fn rename_reason(&self) -> Option<RenameReason> {
        self.rename_reason
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsbStep {
    #[default]
    Checking,
    Music,
    Lists,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsbProgress {
    pub step: UsbStep,
    pub done: usize,
    pub total: usize,
    /// Only for the music.
    pub bytes: u64,
    pub all_bytes: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsbStop {
    Cancelled,
    /// The drive does not answer.
    Removed,
    /// Another drive is there now, or it no longer says which one it is.
    OtherDrive,
    Full,
    NotWritable,
    Failed(String),
}

impl UsbStop {
    pub fn text(&self) -> String {
        match self {
            Self::Cancelled => "The copy was stopped.".into(),
            Self::Removed => "The drive was removed.".into(),
            Self::OtherDrive => "Another drive is in its place now.".into(),
            Self::Full => "The drive is full.".into(),
            Self::NotWritable => "The drive does not let SLKTR write to it.".into(),
            Self::Failed(reason) => reason.clone(),
        }
    }
}

/// What [`run`] will do.
pub struct UsbPlan {
    pub drive: UsbDrive,
    pub tracks: Vec<UsbTrack>,
    /// M3U8 playlists.
    pub playlists: usize,
    /// Lists that exist with contents that SLKTR did not write, by their place on the drive.
    pub changed_lists: Vec<String>,
    pub left_out: Vec<(UsbList, LeftOut)>,
    /// The drive has a USB library of Rekordbox. It is not touched.
    pub has_pioneer: bool,
    pub serato_blocked: bool,
    /// Why Engine DJ is unavailable on this drive, even when it was left unchecked.
    pub engine_blocked: Option<LeftOut>,
    /// Tracks from earlier exports that are not in this one. They stay.
    pub earlier: usize,
    pub needed: u64,
    /// What the lists cannot hold.
    pub warnings: Warnings,
    exchange: LibraryExchange,
    options: UsbOptions,
    lists: Vec<UsbList>,
    id: String,
    /// Every name that is taken on the drive, in small letters.
    chosen: Vec<String>,
}

impl UsbPlan {
    pub fn count(&self, wanted: impl Fn(&Action) -> bool) -> usize {
        self.tracks.iter().filter(|t| wanted(&t.action)).count()
    }

    /// The ID of the drive that the plan was checked against. A run refuses another drive.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn fits(&self) -> bool {
        self.needed <= self.drive.free
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsbReport {
    pub copied: usize,
    pub unchanged: usize,
    /// Tracks that another program changed on the drive.
    pub kept: usize,
    /// Tracks that could not be copied, with the reason.
    pub failed: Vec<(String, String)>,
    /// Tracks that a stopped run did not reach.
    pub remaining: usize,
    /// Lists written or already right.
    pub lists: usize,
    /// The lists that are written or already right, by their place on the drive.
    pub lists_written: Vec<String>,
    /// Lists that were replaced on the drive, by their place. Copies of them are on the computer.
    pub replaced_lists: Vec<String>,
    /// Lists that stay as another program left them, or that could not be written.
    pub kept_lists: Vec<String>,
    /// Where the replaced lists are on the computer.
    pub copies: Option<PathBuf>,
    pub warnings: Warnings,
    /// The run did not finish. The drive can be used, and another run goes on from here.
    pub stopped: Option<UsbStop>,
}

/// How to ask a drive for its ID. Tests put a made-up answer here.
pub type Identity<'a> = &'a dyn Fn(&Path) -> Option<String>;

/// The ID that a drive at `root` got when it was formatted, when it has one.
pub fn drive_identity(root: &Path) -> Option<String> {
    drives::identity(root)
}

/// The place of a path with `/` on the drive.
fn place(root: &Path, path: &str) -> PathBuf {
    let mut at = root.to_owned();
    at.extend(path.split('/'));
    at
}

/// Metadata of `relative` below `root` (with `/`), only when no part of the way is a link or
/// junction. A link is never followed on the drive.
pub(super) fn plain_metadata(root: &Path, relative: &str) -> Option<fs::Metadata> {
    let mut at = root.to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        at.push(part);
        let found = at.symlink_metadata().ok()?;
        if found.file_type().is_symlink() {
            return None;
        }
        if parts.peek().is_some() {
            if !found.is_dir() {
                return None;
            }
        } else {
            return Some(found);
        }
    }
    None
}

/// Whether `relative` below `root` does not exist and no folder on the way is a link.
fn plain_missing(root: &Path, relative: &str) -> bool {
    let mut at = root.to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
        at.push(part);
        match at.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return true,
            Ok(found) if parts.peek().is_some() => {
                if !found.is_dir() || found.file_type().is_symlink() {
                    return false;
                }
            }
            _ => return false,
        }
    }
    false
}

fn time_of(found: &fs::Metadata) -> i64 {
    let ms = |time: SystemTime| match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_millis()).unwrap_or(i64::MAX),
    };
    found.modified().map_or(0, ms)
}

/// FAT32 rounds to two seconds and stores local time, so the same file moves by an hour or by a
/// time zone. Those are whole quarters of an hour.
fn same_time(a: i64, b: i64) -> bool {
    const QUARTER: i64 = 15 * 60 * 1000;
    let apart = a.saturating_sub(b).saturating_abs();
    let rest = apart % QUARTER;
    apart <= 26 * 60 * 60 * 1000 && (rest <= 2000 || QUARTER - rest <= 2000)
}

fn blocks(size: u64) -> u64 {
    size.div_ceil(BLOCK).saturating_mul(BLOCK)
}

fn too_large(size: u64, file_system: FileSystem) -> bool {
    size > file_system.largest_file()
}

// ── Planning ──────────────────────────────────────────────────────────────────────────────

/// Works out an export. Writes nothing.
///
/// `chosen` has the names of the crates, to remember them on the drive. Empty for everything.
pub fn plan(
    exchange: LibraryExchange,
    chosen: &[String],
    drive: &UsbDrive,
    options: &UsbOptions,
    progress: &mut dyn FnMut(UsbProgress),
    cancelled: &dyn Fn() -> bool,
) -> Result<UsbPlan, UsbStop> {
    let ask = &drives::identity;
    plan_with(exchange, chosen, drive, options, progress, cancelled, ask)
}

/// [`plan`] with a given way to ask a drive for its ID. Tests and tools use this for made-up
/// drives. The drive is refused when it is the drive that holds the operating system.
pub fn plan_with(
    exchange: LibraryExchange,
    chosen: &[String],
    drive: &UsbDrive,
    options: &UsbOptions,
    progress: &mut dyn FnMut(UsbProgress),
    cancelled: &dyn Fn() -> bool,
    identity: Identity,
) -> Result<UsbPlan, UsbStop> {
    let root = drive.root.as_path();
    drives::refuse_system(root).map_err(UsbStop::Failed)?;
    if !root.is_dir() {
        return Err(UsbStop::Removed);
    }
    let id = identity(root).ok_or_else(|| {
        UsbStop::Failed(
            "This drive does not say which one it is, so SLKTR cannot protect others from it."
                .into(),
        )
    })?;
    // The drive at this place is not the one that was shown in the list.
    if !drive.id.is_empty() && drive.id != id {
        return Err(UsbStop::OtherDrive);
    }
    let old = read_manifest(root)?;
    let tracks = plan_tracks(&exchange, &old, drive, options, progress, cancelled)?;

    let mut left_out = Vec::new();
    let mut lists = Vec::new();
    let engine = usable(root, UsbList::EngineDj, &old);
    for &list in &options.lists {
        let allowed = if list == UsbList::EngineDj {
            engine
        } else {
            usable(root, list, &old)
        };
        match allowed {
            Ok(()) => lists.push(list),
            Err(reason) => left_out.push((list, reason)),
        }
    }
    let mut plan = UsbPlan {
        drive: drive.clone(),
        needed: 0,
        playlists: 0,
        changed_lists: Vec::new(),
        left_out,
        serato_blocked: usable(root, UsbList::Serato, &old).is_err(),
        engine_blocked: engine.err(),
        has_pioneer: root.join("PIONEER").symlink_metadata().is_ok(),
        earlier: 0,
        warnings: Warnings::default(),
        exchange,
        options: options.clone(),
        lists,
        id,
        chosen: chosen.to_vec(),
        tracks,
    };
    let used: HashSet<String> = plan
        .tracks
        .iter()
        .map(|track| same_name_key(&track.place))
        .collect();
    plan.earlier = old
        .music
        .iter()
        .filter(|music| !used.contains(&same_name_key(&music.path)))
        .filter(|music| place(root, &music.path).is_file())
        .count();

    let ready: Vec<bool> = plan
        .tracks
        .iter()
        .map(|track| !matches!(track.action, Action::Skip(_)))
        .collect();
    let on_drive = on_drive(&plan.exchange, &plan.tracks, &ready, root);
    let (files, warnings) = text_lists(&on_drive, root, &plan.lists).map_err(UsbStop::Failed)?;
    plan.warnings = warnings;
    plan.playlists = files
        .iter()
        .filter(|(path, _)| path.starts_with(PLAYLISTS))
        .count();
    for (path, bytes) in &files {
        let mut sum = flate2::Crc::new();
        sum.update(bytes);
        let made = (bytes.len() as u64, sum.sum());
        if state(root, path, Some(made), &old, cancelled) == ListState::Changed {
            plan.changed_lists.push(path.clone());
        }
    }
    for (list, path) in [(UsbList::Rekordbox, REKORDBOX), (UsbList::EngineDj, ENGINE)] {
        if plan.lists.contains(&list)
            && state(root, path, None, &old, cancelled) == ListState::Changed
        {
            plan.changed_lists.push(path.to_owned());
        }
    }
    if cancelled() {
        return Err(UsbStop::Cancelled);
    }
    plan.needed = needed(&plan);
    Ok(plan)
}

fn read_manifest(root: &Path) -> Result<Manifest, UsbStop> {
    match Manifest::read(root).map_err(UsbStop::Failed)? {
        Read::Good(manifest) => Ok(manifest),
        Read::None | Read::Damaged => Ok(Manifest::default()),
        Read::Newer => Err(UsbStop::Failed(
            "A newer SLKTR made this drive. Update SLKTR first.".into(),
        )),
    }
}

/// A new version is there beside the old one for a moment, so both count.
fn needed(plan: &UsbPlan) -> u64 {
    let (mut sum, mut largest) = (0u64, 0u64);
    for track in &plan.tracks {
        let size = blocks(track.size);
        match track.action {
            Action::Copy => sum = sum.saturating_add(size),
            Action::Update => {
                let old = place(&plan.drive.root, &track.place).metadata();
                let grows = size.saturating_sub(old.map_or(0, |old| blocks(old.len())));
                sum = sum.saturating_add(grows);
                largest = largest.max(size);
            }
            _ => {}
        }
    }
    let kinds = plan.lists.len() as u64 + 1;
    let lists = plan.playlists as u64 * BLOCK + plan.tracks.len() as u64 * LIST_BYTES * kinds;
    sum.saturating_add(largest)
        .saturating_add(lists)
        .saturating_add(RESERVE)
}

fn plan_tracks(
    exchange: &LibraryExchange,
    old: &Manifest,
    drive: &UsbDrive,
    options: &UsbOptions,
    progress: &mut dyn FnMut(UsbProgress),
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<UsbTrack>, UsbStop> {
    let root = drive.root.as_path();
    let by_key = old.by_key();
    // The places of known tracks first, so that a new one never takes one of them.
    let keys: Vec<String> = exchange
        .tracks
        .iter()
        .map(|track| manifest::key(&track.path))
        .collect();
    let mut taken: HashSet<String> = HashSet::new();
    let known: Vec<Option<&manifest::Music>> = keys
        .iter()
        .map(|key| {
            let music = &old.music[*by_key.get(key)?];
            taken.insert(same_name_key(&music.path)).then_some(music)
        })
        .collect();
    let file_system = drive.file_system();
    let mut tracks = Vec::with_capacity(exchange.tracks.len());
    for (at, (track, known)) in exchange.tracks.iter().zip(known).enumerate() {
        if cancelled() {
            return Err(UsbStop::Cancelled);
        }
        let title = title_of(track);
        progress(UsbProgress {
            step: UsbStep::Checking,
            done: at,
            total: exchange.tracks.len(),
            name: title.clone(),
            ..UsbProgress::default()
        });
        let mut planned = UsbTrack {
            source: track.path.clone(),
            title,
            place: String::new(),
            action: Action::Skip(Missing::NotFound),
            renamed: false,
            rename_reason: None,
            players: None,
            size: 0,
            time: 0,
            copy: None,
            replace: options.replace_tracks,
        };
        let Some(found) = fs::metadata(&track.path).ok().filter(fs::Metadata::is_file) else {
            tracks.push(planned);
            continue;
        };
        (planned.size, planned.time) = (found.len(), time_of(&found));
        if too_large(found.len(), file_system) {
            planned.action = Action::Skip(Missing::TooLarge);
            tracks.push(planned);
            continue;
        }
        (planned.place, planned.action) = match known {
            Some(music) => {
                let (action, copy) = known_action(root, music, &planned, options);
                planned.copy = copy;
                (music.path.clone(), action)
            }
            None => new_place(root, track, &planned, &mut taken),
        };
        let chosen = planned.place.rsplit('/').next().unwrap_or_default();
        let stem = track.path.file_stem().unwrap_or_default().to_string_lossy();
        let extension = track.path.extension().unwrap_or_default().to_string_lossy();
        planned.rename_reason = names::reason(&stem, &extension, chosen);
        planned.renamed = planned.rename_reason.is_some();
        planned.players = players::note(&track.path);
        tracks.push(planned);
    }
    Ok(tracks)
}

fn title_of(track: &ExchangeTrack) -> String {
    track.title.clone().unwrap_or_else(|| {
        let stem = track.path.file_stem().unwrap_or_default();
        stem.to_string_lossy().into_owned()
    })
}

/// The action, and the copy the manifest records as SLKTR's when the plan depends on it.
fn known_action(
    root: &Path,
    music: &manifest::Music,
    now: &UsbTrack,
    options: &UsbOptions,
) -> (Action, Option<(u64, i64)>) {
    let Some(copy) = plain_metadata(root, &music.path) else {
        return (Action::Copy, None);
    };
    let ours = (music.size, music.copy_time);
    let as_copied =
        copy.is_file() && copy.len() == music.size && same_time(time_of(&copy), music.copy_time);
    let source_same = (music.size, music.time) == (now.size, now.time);
    match (as_copied, source_same) {
        (true, true) => (Action::Unchanged, Some(ours)),
        (true, false) => (Action::Update, Some(ours)),
        (false, _) if options.replace_tracks && copy.is_file() => (Action::Update, None),
        (false, _) => (Action::Changed, None),
    }
}

/// `SLKTR/Music/<artist>/<file name>`, with a number when that is taken.
fn new_place(
    root: &Path,
    track: &ExchangeTrack,
    now: &UsbTrack,
    taken: &mut HashSet<String>,
) -> (String, Action) {
    let artist = track.artist.as_deref().map(str::trim);
    let folder = names::folder(artist.filter(|a| !a.is_empty()).unwrap_or("Unknown Artist"));
    let text =
        |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let stem = text(track.path.file_stem());
    let extension = text(track.path.extension());
    let mut number = 1;
    loop {
        let name = names::file(&stem, &extension, number);
        let path = format!("{MUSIC}/{folder}/{name}");
        number += 1;
        if taken.contains(&same_name_key(&path)) {
            continue;
        }
        let at = place(root, &path);
        let action = match plain_metadata(root, &path) {
            None => Action::Copy,
            // From a run that stopped, or from another computer.
            Some(found) if found.is_file() && looks_same(&track.path, &at, now.size) => {
                Action::Unchanged
            }
            Some(_) => continue,
        };
        taken.insert(same_name_key(&path));
        return (path, action);
    }
}

/// Compares the size and three parts. SLKTR gives a file its name only after it checked the whole
/// copy, so this only has to tell two tracks or two versions of one apart.
fn looks_same(a: &Path, b: &Path, size: u64) -> bool {
    const PART: u64 = 64 * 1024;
    let compare = || -> io::Result<bool> {
        let (mut a, mut b) = (File::open(a)?, File::open(b)?);
        if b.metadata()?.len() != size {
            return Ok(false);
        }
        let mut read = |start: u64| -> io::Result<bool> {
            let mut parts = [Vec::new(), Vec::new()];
            for (file, part) in [&mut a, &mut b].into_iter().zip(&mut parts) {
                file.seek(SeekFrom::Start(start))?;
                io::Read::take(&mut *file, PART).read_to_end(part)?;
            }
            Ok(parts[0] == parts[1])
        };
        Ok(read(0)? && read(size / 2)? && read(size.saturating_sub(PART))?)
    };
    use std::io::Read as _;
    compare().unwrap_or(false)
}

/// Whether SLKTR may write this kind of list on the drive.
fn usable(root: &Path, list: UsbList, old: &Manifest) -> Result<(), LeftOut> {
    let exists = |path: &str| plain_metadata(root, path).is_some();
    match list {
        UsbList::Rekordbox => Ok(()),
        UsbList::Serato if exists("_Serato_") && !old.serato => Err(LeftOut::OtherLibrary),
        UsbList::Serato => Ok(()),
        UsbList::EngineDj => {
            if plain_missing(root, "Engine Library") {
                return Ok(());
            }
            match plain_metadata(root, ENGINE) {
                Some(found) if found.is_file() => {
                    // SQLite would play the changes in these files into a new database.
                    let sidecar = ["-wal", "-journal", "-shm"].iter().any(|end| {
                        place(root, &format!("{ENGINE}{end}"))
                            .symlink_metadata()
                            .is_ok()
                    });
                    if sidecar {
                        return Err(LeftOut::InUse);
                    }
                    let id = engine_dj::database_id(&place(root, ENGINE))
                        .map_err(|_| LeftOut::Unreadable)?;
                    (old.engine.contains(&id) || old.engine_pending.contains(&id))
                        .then_some(())
                        .ok_or(LeftOut::OtherLibrary)
                }
                Some(_) => Err(LeftOut::Unreadable),
                None if plain_missing(root, ENGINE) => {
                    // A run that stopped before the database was there.
                    let empty = |path: &str| {
                        let Some(found) = plain_metadata(root, path) else {
                            return false;
                        };
                        if !found.is_dir() {
                            return false;
                        }
                        let mut inside = fs::read_dir(place(root, path)).into_iter().flatten();
                        inside.all(|entry| {
                            entry.is_ok_and(|entry| {
                                path == "Engine Library" && entry.file_name() == "Database2"
                            })
                        })
                    };
                    let ours = !(old.engine.is_empty() && old.engine_pending.is_empty())
                        && empty("Engine Library")
                        && empty("Engine Library/Database2");
                    ours.then_some(()).ok_or(LeftOut::OtherLibrary)
                }
                None => Err(LeftOut::OtherLibrary),
            }
        }
    }
}

// ── Lists ─────────────────────────────────────────────────────────────────────────────────

/// The library with its paths on the drive, and without the tracks that are not there.
fn on_drive(
    exchange: &LibraryExchange,
    tracks: &[UsbTrack],
    ready: &[bool],
    root: &Path,
) -> LibraryExchange {
    fn moved(lists: &[ExchangePlaylist], places: &[Option<usize>]) -> Vec<ExchangePlaylist> {
        let move_one = |list: &ExchangePlaylist| ExchangePlaylist {
            tracks: list.tracks.iter().filter_map(|&at| places[at]).collect(),
            children: moved(&list.children, places),
            ..list.clone()
        };
        lists.iter().map(move_one).collect()
    }
    let mut out = LibraryExchange::new(ExchangeFormat::Slktr, exchange.name.clone());
    out.warnings = exchange.warnings.clone();
    let mut places = Vec::with_capacity(tracks.len());
    for ((track, planned), ready) in exchange.tracks.iter().zip(tracks).zip(ready) {
        places.push(ready.then_some(out.tracks.len()));
        if *ready {
            out.tracks.push(ExchangeTrack {
                path: place(root, &planned.place),
                ..track.clone()
            });
        }
    }
    out.playlists = moved(&exchange.playlists, &places);
    out
}

/// The lists that are small enough for the memory, by their place on the drive.
fn text_lists(
    exchange: &LibraryExchange,
    root: &Path,
    wanted: &[UsbList],
) -> Result<Lists, String> {
    let (mut files, mut warnings) = (Vec::new(), Warnings::default());
    // Playlist and crate names get the same rules as music files: no reserved Windows names, no
    // characters that a drive refuses, a length that fits, and no two names that differ only by
    // capital letters. The lists keep their contents; only the file names on the drive change.
    let mut add = |folder: &str, (lists, more): Lists, extension: &str| {
        let mut taken: HashSet<String> = HashSet::new();
        for (name, bytes) in lists {
            let stem = name
                .rsplit_once('.')
                .map_or(name.as_str(), |(stem, _)| stem);
            let mut number = 1;
            let clean = loop {
                let candidate = names::file(stem, extension, number);
                if taken.insert(same_name_key(&candidate)) {
                    break candidate;
                }
                number += 1;
            };
            files.push((format!("{folder}/{clean}"), bytes));
        }
        warnings.extend(&more);
    };
    add(
        PLAYLISTS,
        playlists_for_drive(exchange, &place(root, PLAYLISTS))?,
        "m3u8",
    );
    if wanted.contains(&UsbList::Serato) {
        add(
            CRATES,
            crates_for_drive(exchange, &root.join("_Serato_"))?,
            "crate",
        );
    }
    Ok((files, warnings))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListState {
    New,
    /// It is right already.
    Same,
    /// SLKTR wrote it.
    Ours,
    /// Somebody else wrote it, or changed it.
    Changed,
}

/// `made` is what would be written, if that is known already.
fn state(
    root: &Path,
    path: &str,
    made: Option<(u64, u32)>,
    old: &Manifest,
    cancelled: &dyn Fn() -> bool,
) -> ListState {
    match plain_metadata(root, path) {
        Some(found) if found.is_file() => {}
        None if plain_missing(root, path) => return ListState::New,
        _ => return ListState::Changed,
    }
    let at = place(root, path);
    let found = File::open(&at).and_then(|mut file| checksum(&mut file, cancelled));
    match found {
        Ok(found) if Some(found) == made => ListState::Same,
        Ok(found) if old.list(path).contains(&found) => ListState::Ours,
        _ => ListState::Changed,
    }
}

// ── Running ───────────────────────────────────────────────────────────────────────────────

/// Copies the music, then writes the lists. `backups` is a folder on the computer.
pub fn run(
    plan: &UsbPlan,
    backups: &Path,
    progress: &mut dyn FnMut(UsbProgress),
    cancelled: &dyn Fn() -> bool,
) -> UsbReport {
    run_with(plan, backups, progress, cancelled, &drives::identity)
}

/// [`run`] with a given way to ask a drive for its ID. Tests and tools use this for made-up
/// drives. The drive is refused when it is the drive that holds the operating system.
pub fn run_with(
    plan: &UsbPlan,
    backups: &Path,
    progress: &mut dyn FnMut(UsbProgress),
    cancelled: &dyn Fn() -> bool,
    identity: Identity,
) -> UsbReport {
    let mut report = UsbReport {
        unchanged: plan.count(|action| *action == Action::Unchanged),
        kept: plan.count(|action| *action == Action::Changed),
        remaining: plan.count(|action| matches!(action, Action::Copy | Action::Update)),
        ..UsbReport::default()
    };
    let root = plan.drive.root.as_path();
    if let Err(reason) = drives::refuse_system(root) {
        report.stopped = Some(UsbStop::Failed(reason));
        return report;
    }
    if !plan.fits() {
        report.stopped = Some(UsbStop::Full);
        return report;
    }
    let mut target = match Target::open(root, &plan.id, identity, cancelled) {
        Ok(target) => target,
        Err(stop) => {
            report.stopped = Some(stop);
            return report;
        }
    };
    let mut run = Run {
        plan,
        manifest: Manifest::default(),
        manifest_loaded: false,
        ready: Vec::new(),
        report,
    };
    let result = run.all(&mut target, backups, progress);
    if let Err(stop) = result {
        // The next run finds copies that are not in the manifest too, so this may fail. A manifest
        // that could not be read, or that a newer SLKTR made, is never replaced by an empty one.
        if run.manifest_loaded && !matches!(stop, UsbStop::Removed | UsbStop::OtherDrive) {
            let _ = target.save(&mut run.manifest);
        }
        run.report.stopped = Some(stop);
    }
    target.close();
    run.report
}

struct Run<'a> {
    plan: &'a UsbPlan,
    manifest: Manifest,
    /// Whether the manifest on the drive was read. Nothing is saved when it was not.
    manifest_loaded: bool,
    /// Which tracks are on the drive.
    ready: Vec<bool>,
    report: UsbReport,
}

impl Run<'_> {
    fn all(
        &mut self,
        target: &mut Target,
        backups: &Path,
        progress: &mut dyn FnMut(UsbProgress),
    ) -> Result<(), UsbStop> {
        self.manifest = read_manifest(&self.plan.drive.root)?;
        self.manifest_loaded = true;
        self.manifest.crates.clone_from(&self.plan.chosen);
        self.music(target, progress)?;
        self.save(target)?;
        self.lists(target, backups, progress)?;
        self.save(target)
    }

    fn save(&mut self, target: &mut Target) -> Result<(), UsbStop> {
        target.save(&mut self.manifest).map_err(only_stop)
    }

    fn music(
        &mut self,
        target: &mut Target,
        progress: &mut dyn FnMut(UsbProgress),
    ) -> Result<(), UsbStop> {
        let plan = self.plan;
        let root = plan.drive.root.as_path();
        let mut by_key = self.manifest.by_key();
        let mut now = UsbProgress {
            step: UsbStep::Music,
            total: self.report.remaining,
            all_bytes: plan
                .tracks
                .iter()
                .filter(|t| matches!(t.action, Action::Copy | Action::Update))
                .map(|track| track.size)
                .sum(),
            ..UsbProgress::default()
        };
        for track in &plan.tracks {
            // The drive can have changed since the check. Now that the user agreed to this plan,
            // a copy that was SLKTR's at the check is trusted only while it still is.
            let mut action = track.action;
            let mut copied_or_updated = matches!(action, Action::Copy | Action::Update);
            let mut record_it = action != Action::Changed;
            if let Some(expected) = track.copy
                && !still_ours(root, track, expected)
            {
                match action {
                    Action::Unchanged => {
                        // Another program changed the copy after the check. It stays.
                        action = Action::Changed;
                        record_it = false;
                        self.report.unchanged = self.report.unchanged.saturating_sub(1);
                        self.report.kept += 1;
                    }
                    Action::Update if !track.replace => {
                        // The plan meant to replace SLKTR's own copy, but it is not SLKTR's now.
                        copied_or_updated = false;
                        record_it = false;
                        self.report.kept += 1;
                        self.report.remaining = self.report.remaining.saturating_sub(1);
                        now.done += 1;
                        now.bytes = now.bytes.saturating_add(track.size);
                    }
                    _ => {}
                }
            }
            let copies = matches!(action, Action::Copy | Action::Update) && copied_or_updated;
            let mut done = !matches!(action, Action::Skip(_));
            let mut failed = false;
            if copies {
                now.name.clone_from(&track.title);
                let end = now.bytes + track.size;
                progress(now.clone());
                let result = copy_track(target, root, track, action, &mut |bytes| {
                    now.bytes += bytes;
                    progress(now.clone());
                });
                now.bytes = end;
                match result {
                    Ok(()) => self.report.copied += 1,
                    Err(Fault::Stop(stop)) => return Err(stop),
                    Err(Fault::File(reason)) => {
                        self.report.failed.push((track.title.clone(), reason));
                        // The version before this one is still there.
                        done = action == Action::Update;
                        failed = true;
                    }
                }
                now.done += 1;
                self.report.remaining -= 1;
            }
            self.ready.push(done);
            if done && !failed && record_it && action != Action::Changed {
                self.record(root, track, &mut by_key);
            }
            if copies && now.done.is_multiple_of(SAVE_EVERY) {
                self.save(target)?;
            }
        }
        progress(now);
        Ok(())
    }

    fn record(&mut self, root: &Path, track: &UsbTrack, by_key: &mut HashMap<String, usize>) {
        let Some(copy) = plain_metadata(root, &track.place) else {
            return;
        };
        if !copy.is_file() {
            return;
        }
        let music = manifest::Music {
            key: manifest::key(&track.source),
            path: track.place.clone(),
            size: track.size,
            time: track.time,
            copy_time: time_of(&copy),
        };
        match by_key.get(&music.key) {
            Some(&at) => self.manifest.music[at] = music,
            None => {
                by_key.insert(music.key.clone(), self.manifest.music.len());
                self.manifest.music.push(music);
            }
        }
    }

    fn lists(
        &mut self,
        target: &mut Target,
        backups: &Path,
        progress: &mut dyn FnMut(UsbProgress),
    ) -> Result<(), UsbStop> {
        let plan = self.plan;
        let root = plan.drive.root.as_path();
        let on_drive = on_drive(&plan.exchange, &plan.tracks, &self.ready, root);
        // Looked at again, because something can have come since the plan.
        let old = self.manifest.clone();
        let wanted: Vec<UsbList> = plan
            .lists
            .iter()
            .copied()
            .filter(|&list| usable(root, list, &old).is_ok())
            .collect();
        let (files, warnings) = text_lists(&on_drive, root, &wanted).map_err(UsbStop::Failed)?;
        self.report.warnings = warnings;
        let mut lists: Vec<(String, Body)> = files
            .into_iter()
            .map(|(path, bytes)| (path, Body::Bytes(bytes)))
            .collect();
        let work = WorkFolder::new().map_err(UsbStop::Failed)?;
        if wanted.contains(&UsbList::Rekordbox) {
            let file = work.0.join("rekordbox.xml");
            let made = rekordbox::write(&on_drive, &file).map_err(UsbStop::Failed)?;
            self.report.warnings.extend(&made.warnings);
            lists.push((REKORDBOX.into(), Body::File(file)));
        }
        // The Engine DJ database is SLKTR's only once it is written, so its ID is kept as pending
        // until then. `_Serato_` stays another program's until SLKTR writes a crate into it.
        let mut engine_id: Option<String> = None;
        if wanted.contains(&UsbList::EngineDj) {
            let file = place(&work.0, ENGINE);
            engine_id = Some(self.engine_dj(&on_drive, &file, target)?);
            lists.push((ENGINE.into(), Body::File(file)));
        }

        // Everything that is replaced against the wish of nobody is copied first.
        let mut jobs = Vec::new();
        let mut replaced = Vec::new();
        for (path, body) in lists {
            target.check()?;
            let made = body
                .open()
                .and_then(|mut file| checksum(&mut *file, &|| false))
                .map_err(|error| UsbStop::Failed(error.to_string()))?;
            match state(root, &path, Some(made), &old, &|| false) {
                ListState::Same => {
                    self.manifest.expect_list(&path, made);
                    self.report.lists += 1;
                    self.report.lists_written.push(path);
                }
                ListState::New => jobs.push((path, body, made, None)),
                state => {
                    let agreed = plan.options.replace_lists
                        && plan.changed_lists.iter().any(|p| same_path(p, &path));
                    let plain = plain_metadata(root, &path).is_some_and(|found| found.is_file());
                    if state == ListState::Changed && (!agreed || !plain) {
                        self.report.kept_lists.push(path);
                        continue;
                    }
                    let at = place(root, &path);
                    let before = File::open(&at)
                        .and_then(|mut file| checksum(&mut file, &|| false))
                        .map_err(|error| UsbStop::Failed(error.to_string()))?;
                    if state == ListState::Changed {
                        replaced.push(at);
                    }
                    jobs.push((path, body, made, Some(before)));
                }
            }
        }
        if !replaced.is_empty() {
            let replaced: Vec<&Path> = replaced.iter().map(PathBuf::as_path).collect();
            let copies = crate::backup::copy_crates(backups, &replaced, MAX_LIST);
            self.report.copies = Some(copies.map_err(UsbStop::Failed)?);
        }
        for (path, _, made, _) in &jobs {
            self.manifest.expect_list(path, *made);
        }
        // Before the first one changes, so that a run that stops there still knows its own lists.
        self.save(target)?;

        let total = jobs.len();
        for (done, (path, body, made, before)) in jobs.into_iter().enumerate() {
            progress(UsbProgress {
                step: UsbStep::Lists,
                done,
                total,
                name: path.rsplit('/').next().unwrap_or_default().to_owned(),
                ..UsbProgress::default()
            });
            // Ownership is saved right before the write, so a run that stops earlier leaves a
            // foreign `_Serato_` or `Engine Library` folder alone, and a run that stops during
            // the write can go on from there.
            if path == ENGINE
                && let Some(id) = &engine_id
                && !self.manifest.engine_pending.contains(id)
            {
                self.manifest.engine_pending.push(id.clone());
                self.save(target)?;
            }
            if path.starts_with("_Serato_/") && !self.manifest.serato {
                self.manifest.serato = true;
                self.save(target)?;
            }
            let replaced_now =
                before.is_some() && plan.changed_lists.iter().any(|p| same_path(p, &path));
            let mut source = body
                .open()
                .map_err(|error| UsbStop::Failed(error.to_string()))?;
            let unchanged = |at: &Path| {
                match at.symlink_metadata() {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Ok(found) if found.is_file() => {}
                    _ => return Err("another program changed it just now".into()),
                }
                let now = File::open(at)
                    .ok()
                    .and_then(|mut file| checksum(&mut file, &|| false).ok());
                let appeared = now.is_none() && at.symlink_metadata().is_ok();
                (now == before && !appeared)
                    .then_some(())
                    .ok_or_else(|| "another program changed it just now".into())
            };
            match target.put(&mut *source, &path, &mut |_| {}, &unchanged) {
                Ok(_) => {
                    self.manifest.settle_list(&path, made);
                    if path == ENGINE
                        && let Some(id) = &engine_id
                    {
                        self.manifest.engine_pending.clear();
                        if !self.manifest.engine.contains(id) {
                            self.manifest.engine.push(id.clone());
                        }
                    }
                    self.report.lists += 1;
                    if replaced_now {
                        self.report.replaced_lists.push(path.clone());
                    }
                    self.report.lists_written.push(path);
                }
                Err(Fault::Stop(stop)) => return Err(stop),
                Err(Fault::File(_)) => self.report.kept_lists.push(path),
            }
        }
        Ok(())
    }

    /// Builds the database on the computer and reads it back.
    fn engine_dj(
        &mut self,
        exchange: &LibraryExchange,
        file: &Path,
        target: &mut Target,
    ) -> Result<String, UsbStop> {
        let root = self.plan.drive.root.as_path();
        let there = self.plan.tracks.iter().zip(&self.ready);
        let there: Vec<&UsbTrack> = there.filter(|(_, ready)| **ready).map(|(t, _)| t).collect();
        let mut audio = Vec::with_capacity(there.len());
        let mut sizes = Vec::with_capacity(there.len());
        for track in &there {
            target.check()?;
            let copy = place(root, &track.place);
            audio.push(players::audio(&copy));
            sizes.push(copy.metadata().map_or(track.size, |copy| copy.len()));
        }
        let places: Vec<Option<String>> = there.iter().map(|t| Some(t.place.clone())).collect();
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).map_err(|error| UsbStop::Failed(error.to_string()))?;
        }
        let lists = exchange.walk_playlists().len();
        let made = engine_dj_write::write(exchange, &places, &sizes, &audio, file, &|| {
            target.stopped()
        })
        .and_then(|made| {
            engine_dj_write::check(exchange, &places, file)?;
            if made.tracks != places.len() || made.playlists != lists {
                return Err(
                    "The new Engine DJ database does not hold every track and playlist.".into(),
                );
            }
            Ok(made)
        });
        let made = match made {
            Ok(made) => made,
            Err(_) if target.stopped() => return Err(UsbStop::Cancelled),
            Err(error) => return Err(UsbStop::Failed(error)),
        };
        self.report.warnings.extend(&made.warnings);
        Ok(made.uuid)
    }
}

fn only_stop(fault: Fault) -> UsbStop {
    match fault {
        Fault::Stop(stop) => stop,
        Fault::File(reason) => UsbStop::Failed(reason),
    }
}

/// Whether the copy on the drive is still the one that the manifest records as SLKTR's.
fn still_ours(root: &Path, track: &UsbTrack, expected: (u64, i64)) -> bool {
    plain_metadata(root, &track.place).is_some_and(|found| {
        found.is_file() && found.len() == expected.0 && same_time(time_of(&found), expected.1)
    })
}

fn copy_track(
    target: &mut Target,
    root: &Path,
    track: &UsbTrack,
    action: Action,
    progress: &mut dyn FnMut(u64),
) -> Result<(), Fault> {
    let unread = |error: io::Error| Fault::File(format!("could not be read: {error}"));
    let mut source = File::open(&track.source).map_err(unread)?;
    let old = plain_metadata(root, &track.place);
    let old = old.map(|old| (old.len(), time_of(&old)));
    if action == Action::Copy && old.is_some() {
        return Err(Fault::File("a file with this name appeared".into()));
    }
    // An update without replace_tracks replaces SLKTR's own copy only. If the manifest's copy is
    // not the one there now, another program changed it after the check.
    if let Some(expected) = track.copy
        && action == Action::Update
        && !track.replace
        && old != Some(expected)
    {
        return Err(Fault::File(
            "another program changed the copy on the drive".into(),
        ));
    }
    let before = |at: &Path| {
        let now = fs::metadata(&track.source).map_err(|error| error.to_string())?;
        if (now.len(), time_of(&now)) != (track.size, track.time) {
            return Err("it changed while it was copied".into());
        }
        let there = at.symlink_metadata().ok();
        if there.map(|there| (there.len(), time_of(&there))) != old {
            return Err("another program changed the copy just now".into());
        }
        Ok(())
    };
    target.put(&mut source, &track.place, progress, &before)?;
    Ok(())
}

enum Body {
    Bytes(Vec<u8>),
    File(PathBuf),
}

impl Body {
    fn open(&self) -> io::Result<Box<dyn io::Read + '_>> {
        Ok(match self {
            Self::Bytes(bytes) => Box::new(bytes.as_slice()),
            Self::File(path) => Box::new(File::open(path)?),
        })
    }
}

/// A folder on the computer that goes away again.
struct WorkFolder(PathBuf);

impl WorkFolder {
    fn new() -> Result<Self, String> {
        let name = format!("slktr-usb-{:016x}", copy::random() as u64);
        let folder = std::env::temp_dir().join(name);
        fs::create_dir(&folder).map_err(|error| error.to_string())?;
        Ok(Self(folder))
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
