//! A USB drive that Rekordbox prepared for CDJ and XDJ players, called Device Library. Read only.
//!
//! `PIONEER/rekordbox/export.pdb` has the tracks and playlists, and `PIONEER/USBANLZ` one folder
//! for each track with its grid and cues. The layout of both is what other people have found out
//! and described. Newer drives can have a OneLibrary (`exportLibrary.db`) as well. That one is
//! locked, and not read.
//!
//! All paths start at the drive. The music is on it too, so the drive itself is a part of what
//! identifies this source, see [`super::volume`].

pub(super) mod anlz;
pub(super) mod pdb;

use super::model::{
    ExchangeFormat, ExchangePlaylist, ExchangeTrack, FlatPlaylist, LibraryExchange, nest,
};
use super::volume::{AskDrive, Drive, drive_at};
use super::warning::{WarningKind, Warnings};
use super::xml::label;
use super::{check_unchanged, source_info, sqlite::CANCELLED};
use crate::track_meta::{MusicalKey, is_valid_bpm};
use pdb::{Database, Names, Text};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// The folder on a drive. Macs hide it on drives in their own format.
pub(super) const FOLDERS: [&str; 2] = ["PIONEER", ".PIONEER"];
pub(super) const DATABASE: &str = "rekordbox/export.pdb";
pub(super) const ONE_LIBRARY: &str = "rekordbox/exportLibrary.db";

/// Far above the most tracks that a player reads.
const MAX_FILE: u64 = 256 * 1024 * 1024;
/// The most tempo markers of one import, for the memory they stay in.
const MAX_MARKERS: usize = 5_000_000;
/// The same for cues and loops.
const MAX_MARKS: usize = if cfg!(test) { 2_000 } else { 1_000_000 };
/// The same for texts. Many tracks can name one artist, and each gets a copy.
const MAX_TEXT: usize = if cfg!(test) { 1 << 20 } else { 256 << 20 };
/// Files and folders of `USBANLZ`, and how deep they are.
const MAX_ANALYSIS_FILES: usize = 1_000_000;
const MAX_DEPTH: usize = 6;

const CHOOSE: &str = "Choose export.pdb in the folder PIONEER/rekordbox of the USB drive. Its \
                      paths start at that drive, so a copy elsewhere cannot be read.";

/// The colors that Rekordbox has for tracks and memory cues, as its XML files write them.
fn color(id: u8) -> Option<u32> {
    const COLORS: [u32; 8] = [
        0xFF_00_7F, 0xFF_00_00, 0xFF_A5_00, 0xFF_FF_00, 0x00_FF_00, 0x25_FD_E9, 0x00_00_FF,
        0x66_00_99,
    ];
    COLORS.get(usize::from(id).checked_sub(1)?).copied()
}

/// The drive with this `export.pdb`, or the folder that stands for one.
fn root_of(path: &Path) -> Option<&Path> {
    let named = |path: &Path, names: &[&str]| {
        path.file_name()
            .is_some_and(|found| names.iter().any(|name| found.eq_ignore_ascii_case(name)))
    };
    let folder = path.parent().filter(|_| named(path, &["export.pdb"]))?;
    let pioneer = folder.parent().filter(|_| named(folder, &["rekordbox"]))?;
    pioneer.parent().filter(|_| named(pioneer, &FOLDERS))
}

/// Everything below `USBANLZ`, for [`super::state`]. A player changes these files and not the
/// database when the DJ sets a cue on it.
pub(super) fn analysis_files(database: &Path) -> Vec<fs::Metadata> {
    let mut found = Vec::new();
    let Some(pioneer) = database.parent().and_then(Path::parent) else {
        return found;
    };
    let mut folders = vec![(0, pioneer.join("USBANLZ"))];
    let is_folder = |path: &Path| fs::symlink_metadata(path).is_ok_and(|found| found.is_dir());
    if !is_folder(&folders[0].1) {
        return found;
    }
    while let Some((depth, folder)) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            // This does not follow links, and Windows already knows it from the folder.
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                if depth < MAX_DEPTH {
                    folders.push((depth + 1, entry.path()));
                }
            } else if metadata.is_file() {
                found.push(metadata);
            }
            if found.len() + folders.len() >= MAX_ANALYSIS_FILES {
                return found;
            }
        }
    }
    found
}

/// Reads an `export.pdb` with the analysis files beside it. Missing music stays in it. This does
/// not look for the music.
pub fn read(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<LibraryExchange, String> {
    read_in(path, drive_at, cancelled)
}

pub(super) fn read_in(
    path: &Path,
    ask: AskDrive,
    cancelled: &dyn Fn() -> bool,
) -> Result<LibraryExchange, String> {
    let mut exchange = LibraryExchange::new(ExchangeFormat::PioneerUsb, "Rekordbox USB");
    exchange.source = source_info(ExchangeFormat::PioneerUsb, path);
    let source = exchange.source.path.clone();
    let root = root_of(&source).ok_or(CHOOSE)?.to_owned();
    check_no_links(&source)?;
    let drive = ask(&root);
    let warnings = &mut exchange.warnings;
    if drive != Drive::Folder {
        // First, because it is about all tracks.
        warnings.add(WarningKind::PlaysFromDrive, "");
    }
    match &drive {
        Drive::Folder => {}
        Drive::Known(volume) => exchange.source.volume = Some(volume.clone()),
        Drive::Unknown => warnings.add(WarningKind::UnknownDrive, ""),
    }
    let name = root
        .file_name()
        .map_or(root.to_string_lossy(), |name| name.to_string_lossy());
    let name = name.trim_end_matches(['\\', '/']);
    if !name.is_empty() {
        exchange.name = format!("Rekordbox USB ({name})");
    }

    let file = load(&source)?;
    let database = pdb::parse(&file, cancelled)?;
    drop(file);
    exchange.source.vendor = Some("rekordbox".into());
    for table in &database.damaged {
        exchange.warnings.add(WarningKind::DamagedRecord, *table);
    }
    let mut reader = Reader {
        root: &root,
        pioneer: source
            .parent()
            .and_then(Path::parent)
            .unwrap_or(&root)
            .to_owned(),
        warnings: &mut exchange.warnings,
        folders: HashSet::new(),
        markers: 0,
        marks: 0,
        text_left: MAX_TEXT,
    };
    let (tracks, places) = reader.tracks(&database, cancelled)?;
    let playlists = reader.playlists(database, &places);
    exchange.tracks = tracks;
    exchange.playlists = playlists;
    check_unchanged(&exchange)?;
    // The same letter can have another drive by now.
    if ask(&root) != drive {
        return Err("The USB drive changed while it was read. Try again.".into());
    }
    exchange.complete = !exchange.warnings.say_incomplete();
    Ok(exchange)
}

/// A link on the drive could lead to another computer.
fn check_no_links(database: &Path) -> Result<(), String> {
    for step in database.ancestors().take(3) {
        if fs::symlink_metadata(step).is_ok_and(|found| found.is_symlink()) {
            return Err("SLKTR does not follow links on a USB drive.".into());
        }
    }
    Ok(())
}

fn load(path: &Path) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| format!("Could not read the USB drive: {error}");
    let file = fs::File::open(path).map_err(failed)?;
    let size = file.metadata().map_err(failed)?.len();
    if size > MAX_FILE {
        return Err("The database of this USB drive is too large.".into());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_FILE)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    Ok(bytes)
}

struct Reader<'a> {
    root: &'a Path,
    pioneer: PathBuf,
    warnings: &'a mut Warnings,
    /// Folders of the drive that are known to be real ones.
    folders: HashSet<PathBuf>,
    markers: usize,
    marks: usize,
    text_left: usize,
}

/// Where each track of the database is in the exchange. `None` for one that was left out and
/// counted.
type Places = HashMap<u32, Option<usize>>;

impl Reader<'_> {
    fn tracks(
        &mut self,
        database: &Database,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Vec<ExchangeTrack>, Places), String> {
        let mut places = Places::new();
        let mut tracks = Vec::new();
        for row in &database.tracks {
            if cancelled() {
                return Err(CANCELLED.into());
            }
            if places.contains_key(&row.id) {
                self.warnings
                    .add(WarningKind::RepeatedTrackId, row.id.to_string());
                continue;
            }
            let place = self.track(database, row).map(|track| {
                tracks.push(track);
                tracks.len() - 1
            });
            places.insert(row.id, place);
            if self.text_left == 0 {
                return Err("The database of this USB drive is too large.".into());
            }
        }
        Ok((tracks, places))
    }

    fn track(&mut self, database: &Database, row: &pdb::Track) -> Option<ExchangeTrack> {
        let title = self.text(&row.title);
        let path = row.path.as_deref().ok().and_then(|path| self.inside(path));
        let Some(path) = path else {
            let example = title.unwrap_or_else(|| row.id.to_string());
            self.warnings.add(WarningKind::UnsupportedLocation, example);
            return None;
        };
        let mut track = ExchangeTrack {
            external_id: Some(row.id.to_string()),
            path,
            title,
            artist: self.name(&database.artists, row.artist),
            album: self.name(&database.albums, row.album),
            genre: self.name(&database.genres, row.genre),
            comments: self.text(&row.comment),
            duration: Some(f64::from(row.seconds)).filter(|seconds| *seconds > 0.0),
            color: color(row.color),
            ..ExchangeTrack::default()
        };
        if row.color != 0 && track.color.is_none() {
            self.warnings.add(WarningKind::InvalidColor, "");
        }
        match f64::from(row.tempo) / 100.0 {
            0.0 => {}
            bpm if is_valid_bpm(bpm) => track.bpm = Some(bpm),
            bpm => self.warnings.add(WarningKind::InvalidBpm, bpm.to_string()),
        }
        if let Some(name) = self.name(&database.keys, row.key) {
            track.key = MusicalKey::parse(&name);
            if track.key.is_none() {
                self.warnings.add(WarningKind::UnknownKey, name);
            }
        }
        match row.rating {
            0 => {}
            rating @ 1..=5 => track.rating = Some(rating),
            _ => self.warnings.add(WarningKind::InvalidRating, ""),
        }
        for name in &row.no_field {
            self.warnings.add(WarningKind::UnsupportedField, *name);
        }
        self.analysis(row, &mut track);
        Some(track)
    }

    fn text(&mut self, text: &Text) -> Option<String> {
        match text {
            Ok(text) => {
                self.text_left = self.text_left.saturating_sub(text.len());
                Some(text.clone()).filter(|text| !text.is_empty())
            }
            Err(_) => {
                self.warnings.add(WarningKind::DamagedText, "");
                None
            }
        }
    }

    /// What a number stands for. 0 is nothing.
    fn name(&mut self, names: &Names, id: u32) -> Option<String> {
        if id == 0 {
            return None;
        }
        match names.get(&id) {
            Some(name) => self.text(name),
            None => {
                self.warnings.add(WarningKind::DamagedRecord, "tags");
                None
            }
        }
    }

    /// A path such as `/Contents/Artist/Album/Track.mp3`, which cannot lead out of the drive.
    /// Neither can a link on it, which could lead to another computer.
    fn inside(&mut self, path: &str) -> Option<PathBuf> {
        let mut found = self.root.to_owned();
        for part in parts(path)? {
            found.push(part);
            if self.folders.contains(&found) {
                continue;
            }
            match fs::symlink_metadata(&found) {
                Ok(step) if step.is_symlink() => return None,
                Ok(step) if step.is_dir() => {
                    self.folders.insert(found.clone());
                }
                _ => {}
            }
        }
        Some(found)
    }

    // ── Cues and grid ─────────────────────────────────────────────────────────────────────

    /// Adds what the analysis files say. A file that is not there or is damaged says nothing, and
    /// that is not the same as a track without cues.
    fn analysis(&mut self, row: &pdb::Track, track: &mut ExchangeTrack) {
        if row.analysis.as_deref() == Ok("") {
            // Rekordbox never analysed it.
            track.marks_unread = true;
            track.grid_unread = true;
            return;
        }
        let files = row
            .analysis
            .as_deref()
            .ok()
            .and_then(|path| self.files(path));
        let [basic, more, extra] = files.unwrap_or_default();
        let basic = basic.unwrap_or(Err(anlz::Refused));
        let more = more.unwrap_or(Err(anlz::Refused));
        // Only drives for the newest players have the third file.
        let extra = extra.unwrap_or(Ok(anlz::Analysis::default()));
        let mut damaged = basic.is_err() || more.is_err() || extra.is_err();
        track.marks_unread = damaged;

        let grid = match (&basic, &more) {
            (Ok(basic), more) => {
                let newer = more.as_ref().ok().and_then(|more| more.grid_2.clone());
                basic.grid.clone().or(newer).unwrap_or(Ok(Vec::new()))
            }
            (Err(refused), _) => Err(*refused),
        };
        match grid {
            Ok(markers) if self.markers + markers.len() <= MAX_MARKERS => {
                self.markers += markers.len();
                if markers
                    .iter()
                    .any(|m| (m.bpm - markers[0].bpm).abs() >= 0.01)
                {
                    self.warnings.add(WarningKind::VariableTempo, label(track));
                }
                track.tempo = markers;
            }
            _ => {
                track.grid_unread = true;
                damaged = true;
            }
        }

        let read: Vec<&anlz::Analysis> = [&extra, &more, &basic]
            .into_iter()
            .filter_map(|file| file.as_ref().ok())
            .collect();
        if !read.iter().any(|file| file.has_marks) {
            track.marks_unread = true;
        }
        let rich = read.iter().map(|file| file.rich.as_slice());
        let plain = read.iter().map(|file| file.plain.as_slice());
        let lists: Vec<&[anlz::Mark]> = rich.chain(plain).collect();
        self.marks += lists.iter().map(|list| list.len()).sum::<usize>();
        if self.marks > MAX_MARKS {
            track.marks_unread = true;
            damaged = true;
        } else {
            anlz::add_marks(track, &lists, self.warnings);
        }
        if damaged {
            self.warnings
                .add(WarningKind::UnreadableMarks, label(track));
        }
    }

    /// Reads the `.DAT` file at `path` and the two beside it. `None` inside for one that is not
    /// there, and `None` for a path that does not lead into `USBANLZ`.
    fn files(&mut self, path: &str) -> Option<[Option<Result<anlz::Analysis, anlz::Refused>>; 3]> {
        let parts = parts(path)?;
        let [pioneer, usbanlz, folders @ .., file] = &parts[..] else {
            return None;
        };
        let is_ours = FOLDERS
            .iter()
            .any(|name| pioneer.eq_ignore_ascii_case(name))
            && usbanlz.eq_ignore_ascii_case("USBANLZ");
        let (stem, extension) = file.rsplit_once('.')?;
        if !is_ours || !extension.eq_ignore_ascii_case("DAT") || folders.len() > MAX_DEPTH {
            return None;
        }
        // No step may be a link, which could lead anywhere.
        let mut folder = self.pioneer.clone();
        for part in [usbanlz].into_iter().chain(folders) {
            folder.push(part);
            if !self.folders.contains(&folder) {
                fs::symlink_metadata(&folder).ok().filter(|f| f.is_dir())?;
                self.folders.insert(folder.clone());
            }
        }
        Some([extension, "EXT", "2EX"].map(|extension| {
            let file = folder.join(format!("{stem}.{extension}"));
            match fs::symlink_metadata(&file) {
                Ok(found) if found.is_file() => Some(anlz::read(&file)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                _ => Some(Err(anlz::Refused)),
            }
        }))
    }

    // ── Playlists ─────────────────────────────────────────────────────────────────────────

    fn playlists(&mut self, database: Database, places: &Places) -> Vec<ExchangePlaylist> {
        let mut entries: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
        for entry in database.entries {
            let list = entries.entry(entry.playlist).or_default();
            list.push((entry.order, entry.track));
        }
        let mut lists = database.playlists;
        lists.sort_by_key(|list| (list.parent, list.order, list.id));
        let mut known = HashSet::new();
        let mut flat = Vec::new();
        for list in lists {
            let name = self.text(&list.name).unwrap_or_else(|| "Untitled".into());
            if !known.insert(list.id) {
                self.warnings.add(WarningKind::DamagedRecord, name);
                continue;
            }
            let mut playlist = ExchangePlaylist::new(name);
            playlist.is_folder = list.is_folder;
            let mut members = entries.remove(&list.id).unwrap_or_default();
            members.sort_by_key(|(order, _)| *order);
            let mut unknown = 0;
            for (_, track) in members {
                match places.get(&track) {
                    Some(Some(place)) => playlist.tracks.push(*place),
                    // Counted with the tracks.
                    Some(None) => {}
                    None => unknown += 1,
                }
            }
            if unknown > 0 {
                let name = playlist.name.clone();
                self.warnings
                    .add_many(WarningKind::UnknownPlaylistTrack, unknown, name);
            }
            flat.push(FlatPlaylist {
                id: list.id,
                parent: (list.parent != 0).then_some(list.parent),
                playlist,
            });
        }
        self.warnings.add_many(
            WarningKind::DamagedRecord,
            entries.len(),
            "entries of a missing playlist",
        );
        let (playlists, lost) = nest(flat);
        for name in lost {
            self.warnings.add(WarningKind::DamagedRecord, name);
        }
        playlists
    }
}

/// The names in a path from the root of the drive. `None` when one of them could lead elsewhere.
fn parts(path: &str) -> Option<Vec<&str>> {
    let inside = path.strip_prefix('/').unwrap_or(path);
    let parts: Vec<&str> = inside.split('/').collect();
    let plain = |part: &&str| {
        !matches!(*part, "" | "." | "..")
            && !part.contains(['\\', ':'])
            && !part.chars().any(char::is_control)
    };
    (path.len() <= 4096 && parts.iter().all(plain)).then_some(parts)
}
