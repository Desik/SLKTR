//! VirtualDJ's `database.xml` and the lists in the folders beside it. Read only.
//!
//! A tempo is stored as the seconds between two beats, not as BPM: `0.468750` is 128 BPM. Points of
//! interest (`Poi`) are cues, loops and grid anchors. Lists are small XML files (`.vdjfolder`) or
//! M3U files, and their folders are folders on the drive.
//!
//! VirtualDJ keeps one database for each drive. A list can name tracks that another one describes.

use super::location::{LocationError, is_stream, parse_entry, parse_location};
use super::model::{
    ExchangeCue, ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange, SavedLoop,
    TempoMarker, file_title,
};
use super::warning::{WarningKind, Warnings};
use super::xml::{Attributes, Document, Text, label};
use super::{check_unchanged, m3u8, source_info};
use crate::track_meta::{MusicalKey, is_valid_bpm, path_cache_key};
use quick_xml::events::Event;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 1_000_000_000;
const MAX_LIST: u64 = 64_000_000;
const MAX_TRACKS: usize = 1_000_000;
const MAX_ENTRIES: usize = 10_000_000;
/// Files and folders of lists.
const MAX_LISTS: usize = 20_000;
const MAX_FOLDER_DEPTH: usize = 32;
/// Per track, for cues, loops and grid anchors together.
const MAX_POINTS: usize = 10_000;
/// Where lists are, in the version of 2024 and in older ones.
const LIST_FOLDERS: [&str; 4] = ["MyLists", "My Lists", "Playlists", "Folders"];
/// A folder that holds the lists inside the list of the same name.
const INSIDE: &str = ".subfolders";
/// `Song Flag`: music of an online service.
const ONLINE: u32 = 256;
/// `Tags` that SLKTR has no field for.
const NO_FIELD: [&str; 9] = [
    "Year",
    "Composer",
    "Label",
    "TrackNumber",
    "Remix",
    "Remixer",
    "Grouping",
    "User1",
    "User2",
];

/// Reads a `database.xml` and its lists. Missing files stay in it. This does not look for the
/// audio files.
///
/// A damaged database is an error. A damaged list only adds a warning.
pub fn read(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<LibraryExchange, String> {
    let mut exchange = LibraryExchange::new(ExchangeFormat::VirtualDj, "VirtualDJ Library");
    exchange.source = source_info(ExchangeFormat::VirtualDj, path);
    let mut library = Library {
        exchange,
        known: HashMap::new(),
        song: None,
        text: Text::default(),
        entries: 0,
        cancelled,
    };
    document(MAX_FILE, cancelled).walk(path, |event, depth| library.event(event, depth))?;

    let (lists, problems) = list_tree(path, &|_| true);
    for problem in &problems {
        let kind = match problem {
            Problem::NoFolder => WarningKind::MissingPart,
            Problem::Unusable(_) | Problem::Elsewhere => WarningKind::DamagedRecord,
        };
        let example = match problem {
            Problem::NoFolder | Problem::Elsewhere => "the folder with the lists",
            Problem::Unusable(name) => name,
        };
        library.exchange.warnings.add(kind, example);
    }
    let playlists = library.lists(lists)?;
    let mut exchange = library.exchange;
    exchange.playlists = playlists;
    exchange.source.vendor = Some("VirtualDJ".into());
    exchange.complete &= !exchange.warnings.say_incomplete();
    check_unchanged(&exchange)?;
    Ok(exchange)
}

fn document(max_file: u64, cancelled: &dyn Fn() -> bool) -> Document<'_> {
    Document {
        program: "VirtualDJ",
        max_file,
        allow_doctype: false,
        cancelled,
    }
}

// ── Lists on the drive ────────────────────────────────────────────────────────────────────

/// A list file, a folder of lists, or both under one name.
#[derive(Default)]
struct ListNode {
    name: String,
    file: Option<PathBuf>,
    folder: Option<PathBuf>,
    children: Vec<ListNode>,
}

#[derive(Debug, PartialEq)]
enum Problem {
    /// None of the folders that VirtualDJ keeps its lists in.
    NoFolder,
    /// A link, an unreadable folder, or more than the limits allow.
    Unusable(String),
    /// A folder that may not be touched.
    Elsewhere,
}

fn is_list(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ["vdjfolder", "xml", "m3u", "m3u8"]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// Finds the lists beside a database. Links are not followed: they can lead anywhere.
fn list_tree(database: &Path, stays_here: &dyn Fn(&Path) -> bool) -> (Vec<ListNode>, Vec<Problem>) {
    let home = database.parent().unwrap_or(Path::new(""));
    let mut problems = Vec::new();
    let mut lists = Vec::new();
    let mut left = MAX_LISTS;
    let mut any = false;
    for name in LIST_FOLDERS {
        let folder = home.join(name);
        if !stays_here(&folder) {
            any = true;
            problems.push(Problem::Elsewhere);
            continue;
        }
        match fs::symlink_metadata(&folder) {
            Ok(found) if found.is_dir() => {
                any = true;
                lists.extend(list_level(&folder, 0, &mut left, &mut problems, stays_here));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => {
                any = true;
                problems.push(Problem::Unusable(name.into()));
            }
        }
    }
    if !any {
        problems.push(Problem::NoFolder);
    }
    (lists, problems)
}

fn list_level(
    folder: &Path,
    depth: usize,
    left: &mut usize,
    problems: &mut Vec<Problem>,
    stays_here: &dyn Fn(&Path) -> bool,
) -> Vec<ListNode> {
    if !stays_here(folder) {
        problems.push(Problem::Elsewhere);
        return Vec::new();
    }
    let shown = || Problem::Unusable(folder.display().to_string());
    let entries = match fs::read_dir(folder) {
        Ok(entries) if depth < MAX_FOLDER_DEPTH => entries,
        _ => {
            problems.push(shown());
            return Vec::new();
        }
    };
    let mut nodes: Vec<ListNode> = Vec::new();
    for entry in entries {
        let Ok((entry, kind)) = entry.and_then(|entry| entry.file_type().map(|kind| (entry, kind)))
        else {
            problems.push(shown());
            continue;
        };
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // macOS leaves a `._name` file of its own beside each file on some drives. Any other name
        // with a dot can be a list.
        if name.starts_with("._") || name == ".DS_Store" {
            continue;
        }
        // It can stand for a folder of lists, and nobody looks where it leads.
        if kind.is_symlink() {
            problems.push(Problem::Unusable(name));
            continue;
        }
        if !(kind.is_dir() || is_list(&path)) {
            continue;
        }
        if *left == 0 {
            problems.push(shown());
            break;
        }
        *left -= 1;
        let name = if kind.is_dir() {
            name.strip_suffix(INSIDE).unwrap_or(&name).to_owned()
        } else {
            file_title(&path, "Untitled")
        };
        let is_dir = kind.is_dir();
        // `Set.vdjfolder` and `Set.subfolders` are one list with others inside.
        let same = nodes.iter_mut().find(|node| {
            node.name == name && if is_dir { &node.folder } else { &node.file }.is_none()
        });
        let node = match same {
            Some(node) => node,
            None => {
                nodes.push(ListNode {
                    name,
                    ..ListNode::default()
                });
                nodes.last_mut().expect("just added")
            }
        };
        if is_dir {
            node.children = list_level(&path, depth + 1, left, problems, stays_here);
            node.folder = Some(path);
        } else {
            node.file = Some(path);
        }
    }
    // Each system lists a folder in an order of its own.
    nodes.sort_by_cached_key(|node| (node.name.to_lowercase(), node.name.clone()));
    nodes
}

/// Every file and folder of the lists, whose size and time belong to the source. `None` when one
/// of the folders may not be touched.
pub(super) fn list_parts(
    database: &Path,
    stays_here: &dyn Fn(&Path) -> bool,
) -> Option<Vec<PathBuf>> {
    fn collect(nodes: Vec<ListNode>, parts: &mut Vec<PathBuf>) {
        for node in nodes {
            parts.extend(node.file.into_iter().chain(node.folder));
            collect(node.children, parts);
        }
    }
    let (nodes, problems) = list_tree(database, stays_here);
    if problems
        .iter()
        .any(|problem| matches!(problem, Problem::Elsewhere))
    {
        return None;
    }
    let home = database.parent().unwrap_or(Path::new(""));
    let mut parts: Vec<PathBuf> = LIST_FOLDERS.iter().map(|name| home.join(name)).collect();
    // A folder that is a link was not read either.
    parts.retain(|folder| fs::symlink_metadata(folder).is_ok_and(|found| found.is_dir()));
    collect(nodes, &mut parts);
    Some(parts)
}

// ── Reading ───────────────────────────────────────────────────────────────────────────────

/// A `Song` that is still open.
#[derive(Default)]
struct Song {
    track: ExchangeTrack,
    location: String,
    online: bool,
    /// From the analysis and from the tags.
    tempo: [Option<f64>; 2],
    key: [Option<String>; 2],
    anchors: Vec<(f64, Option<f64>)>,
    /// Loops with a length in beats, until the tempo is known.
    loops: Vec<SavedLoop>,
    fluid_grid: bool,
    automix: bool,
    points: usize,
}

struct Library<'a> {
    exchange: LibraryExchange,
    /// Places in the exchange, by path.
    known: HashMap<String, usize>,
    song: Option<Song>,
    text: Text,
    entries: usize,
    cancelled: &'a dyn Fn() -> bool,
}

/// BPM from the seconds between two beats. Some tools wrote plain BPM, and no value can be both.
fn bpm_of(stored: f64) -> Option<f64> {
    [60.0 / stored, stored]
        .into_iter()
        .find(|bpm| is_valid_bpm(*bpm))
}

/// `#RRGGBB`, or one number with the opacity in front.
fn color_of(text: &str) -> Option<u32> {
    let color = match text.strip_prefix('#') {
        Some(digits) if matches!(digits.len(), 6 | 8) => u32::from_str_radix(digits, 16).ok(),
        Some(_) => None,
        None => text
            .parse::<i64>()
            .ok()
            .filter(|number| (i64::from(i32::MIN)..=i64::from(u32::MAX)).contains(number))
            .map(|number| number as u32),
    };
    color.map(|color| color & 0xFF_FFFF)
}

fn color(attributes: &Attributes, names: &[&str], warnings: &mut Warnings) -> Option<u32> {
    let text = names.iter().find_map(|name| attributes.text(name))?;
    if text == "0" {
        return None;
    }
    let color = color_of(text);
    if color.is_none() {
        warnings.add(WarningKind::InvalidColor, text);
    }
    color
}

impl Library<'_> {
    fn event(&mut self, event: &Event<'_>, depth: usize) -> Result<(), String> {
        match event {
            Event::Start(element) => {
                let name = element.name();
                let name = name.as_ref();
                if depth == 1 && name != "VirtualDJ_Database" {
                    return Err("This file is not a VirtualDJ database.".into());
                }
                self.text.take();
                let warnings = &mut self.exchange.warnings;
                match &mut self.song {
                    None if depth == 1 => {
                        self.exchange.source.vendor_version =
                            Attributes::read(element, warnings).owned("Version");
                    }
                    None if depth == 2 && name == "Song" => {
                        let song = Attributes::read(element, warnings);
                        self.song = Some(Song {
                            location: song.raw("FilePath").unwrap_or_default().to_owned(),
                            online: song
                                .text("Flag")
                                .and_then(|flag| flag.parse::<u32>().ok())
                                .is_some_and(|flag| flag & ONLINE != 0),
                            ..Song::default()
                        });
                    }
                    None => {}
                    Some(song) if depth == 3 => {
                        song.child(name, &Attributes::read(element, warnings), warnings);
                    }
                    Some(_) => {}
                }
            }
            Event::End(element) if depth == 3 && element.name().as_ref() == "Comment" => {
                let text = self.text.take();
                if let Some(song) = &mut self.song {
                    song.track.comments = Some(text.trim().to_owned()).filter(|t| !t.is_empty());
                }
            }
            Event::End(_) if depth == 2 => {
                if let Some(song) = self.song.take() {
                    self.finish(song)?;
                }
            }
            Event::End(_) => {}
            piece if depth == 3 => self.text.add(piece)?,
            _ => {}
        }
        Ok(())
    }

    fn finish(&mut self, song: Song) -> Result<(), String> {
        if self.exchange.tracks.len() >= MAX_TRACKS {
            return Err("The VirtualDJ database has too many tracks.".into());
        }
        let warnings = &mut self.exchange.warnings;
        let shown = song.track.title.clone().unwrap_or(song.location.clone());
        let location = if song.online || is_stream(&song.location) {
            Err(LocationError::Stream)
        } else {
            parse_location(&song.location)
        };
        let mut track = song.track;
        track.path = match location {
            Ok(path) => path,
            Err(error) => {
                let kind = match error {
                    LocationError::Stream => WarningKind::Stream,
                    LocationError::Unsupported => WarningKind::UnsupportedLocation,
                };
                warnings.add(kind, shown);
                return Ok(());
            }
        };
        track.external_id = Some(song.location);
        let [scan, tag] = song.tempo;
        track.bpm = scan.or(tag);
        if let Some(text) = song.key.into_iter().flatten().next() {
            track.key = MusicalKey::parse(&text);
            if track.key.is_none() {
                warnings.add(WarningKind::UnknownKey, text);
            }
        }
        for (start, bpm) in song.anchors {
            match bpm.or(track.bpm) {
                Some(bpm) if start.abs() < 1.0e6 => {
                    track.tempo.push(TempoMarker::on_beat(start, bpm, 0));
                }
                _ => track.drop_mark(WarningKind::InvalidTempo, warnings),
            }
        }
        track.tempo.sort_by(|a, b| a.start.total_cmp(&b.start));
        if track
            .tempo
            .iter()
            .any(|marker| (marker.bpm - track.tempo[0].bpm).abs() >= 0.01)
        {
            warnings.add(WarningKind::VariableTempo, label(&track));
        }
        if track.tempo.is_empty() && song.fluid_grid {
            track.grid_unread = true;
            warnings.add(WarningKind::UnsupportedField, "Fluid beat grid");
        }
        for mut saved in song.loops {
            // The end is a number of beats so far.
            match track.bpm.map(|bpm| saved.start + saved.end * 60.0 / bpm) {
                Some(end) if end.is_finite() => {
                    saved.end = end;
                    track.loops.push(saved);
                }
                _ => track.drop_mark(WarningKind::InvalidLoop, warnings),
            }
        }
        let index = self.exchange.tracks.len();
        self.known
            .entry(path_cache_key(&track.path))
            .or_insert(index);
        self.exchange.tracks.push(track);
        Ok(())
    }

    fn lists(&mut self, nodes: Vec<ListNode>) -> Result<Vec<ExchangePlaylist>, String> {
        let mut found = Vec::with_capacity(nodes.len());
        for node in nodes {
            let mut playlist = ExchangePlaylist::new(node.name);
            playlist.children = self.lists(node.children)?;
            let has_file = match &node.file {
                Some(file) => self.list(file, &mut playlist)?,
                None => false,
            };
            playlist.is_folder = !has_file;
            // A smart list, a file that is no list, or an empty folder that VirtualDJ made.
            if has_file || !playlist.children.is_empty() || node.file.is_none() {
                found.push(playlist);
            }
        }
        Ok(found)
    }

    /// Reads one list. `false` when it holds no tracks of its own by its nature or is damaged,
    /// which is counted.
    fn list(&mut self, file: &Path, playlist: &mut ExchangePlaylist) -> Result<bool, String> {
        let is_m3u = file.extension().is_some_and(|extension| {
            extension
                .to_string_lossy()
                .to_lowercase()
                .starts_with("m3u")
        });
        let tracks = if is_m3u {
            m3u8::read(file).map(|list| {
                self.exchange.warnings.extend(&list.warnings);
                self.exchange.complete &= list.complete;
                let order = list.playlists.into_iter().flat_map(|list| list.tracks);
                Some((list.tracks, order.collect()))
            })
        } else {
            self.xml_list(file).map(|tracks| {
                tracks.map(|tracks| {
                    let order = (0..tracks.len()).collect();
                    (tracks, order)
                })
            })
        };
        // The tracks, and their order in the list.
        let (tracks, order): (Vec<ExchangeTrack>, Vec<usize>) = match tracks {
            Ok(Some(found)) => found,
            Ok(None) => return Ok(false),
            Err(_) if (self.cancelled)() => return Err(super::sqlite::CANCELLED.into()),
            Err(_) => {
                self.exchange
                    .warnings
                    .add(WarningKind::DamagedRecord, playlist.name.clone());
                return Ok(false);
            }
        };
        self.entries += order.len();
        if self.entries > MAX_ENTRIES || self.exchange.tracks.len() + tracks.len() > MAX_TRACKS {
            return Err("The VirtualDJ lists have too many entries.".into());
        }
        let mut places = Vec::with_capacity(tracks.len());
        for mut track in tracks {
            let exchange = &mut self.exchange;
            let index = *self
                .known
                .entry(path_cache_key(&track.path))
                .or_insert_with(|| {
                    // The database of another drive describes this one.
                    track.details_unread = true;
                    track.marks_unread = true;
                    track.grid_unread = true;
                    exchange.tracks.push(track);
                    exchange.tracks.len() - 1
                });
            places.push(index);
        }
        playlist.tracks = order.into_iter().map(|at| places[at]).collect();
        Ok(true)
    }

    /// `None` for a file that is no list of tracks.
    fn xml_list(&mut self, file: &Path) -> Result<Option<Vec<ExchangeTrack>>, String> {
        let base = file.parent().unwrap_or(Path::new(""));
        let mut songs: Vec<(Option<u64>, ExchangeTrack)> = Vec::new();
        let mut warnings = Warnings::default();
        let mut ordered = false;
        let mut other = None;
        document(MAX_LIST, self.cancelled).walk(file, |event, depth| {
            let Event::Start(element) = event else {
                return Ok(());
            };
            let name = element.name();
            let name = name.as_ref();
            if depth == 1 {
                if name == "VirtualFolder" {
                    ordered = Attributes::read(element, &mut warnings)
                        .text("ordered")
                        .is_some_and(|value| value.eq_ignore_ascii_case("yes"));
                } else {
                    other = Some(name.to_owned());
                }
            } else if depth == 2 && other.is_none() && name.eq_ignore_ascii_case("song") {
                let song = Attributes::read(element, &mut warnings);
                let location = song.raw("path").unwrap_or_default();
                let path = if is_stream(location) {
                    Err(LocationError::Stream)
                } else {
                    parse_entry(location, base)
                };
                match path {
                    Ok(path) => songs.push((
                        song.text("idx").and_then(|index| index.parse().ok()),
                        ExchangeTrack {
                            path,
                            title: song.owned("title"),
                            artist: song.owned("artist"),
                            duration: song.time("songlength").filter(|length| *length > 0.0),
                            ..ExchangeTrack::default()
                        },
                    )),
                    Err(LocationError::Stream) => warnings.add(WarningKind::Stream, location),
                    Err(LocationError::Unsupported) => {
                        warnings.add(WarningKind::UnsupportedLocation, location);
                    }
                }
            }
            Ok(())
        })?;
        self.exchange.warnings.extend(&warnings);
        if let Some(root) = other {
            // Filters are rules, like Smart Crates.
            let kind = if root.contains("Filter") {
                WarningKind::SmartCrate
            } else {
                // A newer kind of list, perhaps. Its tracks are missing here.
                WarningKind::DamagedRecord
            };
            self.exchange.warnings.add(kind, file_title(file, "list"));
            return Ok(None);
        }
        if ordered && songs.iter().all(|(index, _)| index.is_some()) {
            songs.sort_by_key(|(index, _)| *index);
        }
        Ok(Some(songs.into_iter().map(|(_, track)| track).collect()))
    }
}

impl Song {
    /// An element inside a song.
    fn child(&mut self, name: &str, attributes: &Attributes, warnings: &mut Warnings) {
        let track = &mut self.track;
        match name {
            "Tags" => {
                track.title = attributes.owned("Title");
                track.artist = attributes.owned("Author");
                track.album = attributes.owned("Album");
                track.genre = attributes.owned("Genre");
                self.key[1] = attributes.owned("Key");
                self.tempo[1] = tempo(attributes, warnings);
                if let Some(stars) = attributes.text("Stars") {
                    match stars.parse() {
                        Ok(0) => {}
                        Ok(stars @ 1..=5) => track.rating = Some(stars),
                        _ => warnings.add(WarningKind::InvalidRating, stars),
                    }
                }
                for name in NO_FIELD {
                    if attributes.text(name).is_some_and(|value| value != "0") {
                        warnings.add(WarningKind::UnsupportedField, name);
                    }
                }
            }
            "Infos" => {
                track.duration = attributes
                    .time("SongLength")
                    .filter(|seconds| *seconds > 0.0);
                track.color = color(attributes, &["UserColor", "Color"], warnings);
            }
            "Scan" => {
                self.key[0] = attributes.owned("Key");
                self.tempo[0] = tempo(attributes, warnings);
                self.fluid_grid =
                    attributes.text("BeatGrid").is_some() || attributes.text("Phase").is_some();
            }
            "Poi" => self.point(attributes, warnings),
            "CustomMix" => warnings.add(WarningKind::UnsupportedField, name),
            _ => {}
        }
    }

    fn point(&mut self, attributes: &Attributes, warnings: &mut Warnings) {
        let track = &mut self.track;
        let kind = attributes.text("Type").unwrap_or("cue");
        let invalid = match kind {
            "beatgrid" => WarningKind::InvalidTempo,
            "loop" => WarningKind::InvalidLoop,
            "cue" => WarningKind::InvalidCue,
            "automix" => {
                // VirtualDJ sets several of these for every track by itself.
                if !std::mem::replace(&mut self.automix, true) {
                    warnings.add(WarningKind::UnsupportedField, "automix points");
                }
                return;
            }
            other => return warnings.add(WarningKind::UnsupportedField, other),
        };
        self.points += 1;
        if self.points > MAX_POINTS {
            return track.drop_mark(invalid, warnings);
        }
        if kind == "beatgrid" {
            // The grid can start before the track.
            return match attributes.number("Pos") {
                Some(start) => self
                    .anchors
                    .push((start, attributes.number("Bpm").and_then(bpm_of))),
                None => track.drop_mark(invalid, warnings),
            };
        }
        let Some(position) = attributes.time("Pos") else {
            return track.drop_mark(invalid, warnings);
        };
        let number = |name| {
            attributes
                .text(name)
                .and_then(|number| number.parse::<u8>().ok())
                .and_then(|number| number.checked_sub(1))
        };
        let label_text = attributes.owned("Name");
        let color = color(attributes, &["Color"], warnings);
        if kind == "loop" {
            let Some(beats) = attributes.number("Size").filter(|beats| *beats > 0.0) else {
                return track.drop_mark(invalid, warnings);
            };
            let slot = number("Slot").or_else(|| number("Num"));
            let taken = slot.is_some() && self.loops.iter().any(|saved| saved.slot == slot);
            if taken {
                warnings.add(WarningKind::RepeatedCueSlot, label(track));
            }
            self.loops.push(SavedLoop {
                start: position,
                end: beats,
                slot: slot.filter(|_| !taken),
                label: label_text,
                color,
            });
            return;
        }
        let slot = number("Num");
        let taken = slot.is_some() && track.cues.iter().any(|cue| cue.slot == slot);
        if taken {
            warnings.add(WarningKind::RepeatedCueSlot, label(track));
        }
        track.cues.push(ExchangeCue {
            slot: slot.filter(|_| !taken),
            position,
            label: label_text,
            color,
            ..ExchangeCue::default()
        });
    }
}

fn tempo(attributes: &Attributes, warnings: &mut Warnings) -> Option<f64> {
    let text = attributes.text("Bpm")?;
    let stored: f64 = text.parse().unwrap_or(f64::NAN);
    if stored == 0.0 {
        return None;
    }
    let bpm = bpm_of(stored);
    if bpm.is_none() {
        warnings.add(WarningKind::InvalidBpm, text);
    }
    bpm
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// The folders appear only when the check asks about them, so a look before it finds nothing.
    #[test]
    fn a_list_folder_is_checked_before_it_is_opened() {
        let home = std::env::temp_dir().join(format!("slktr-vdj-order-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        let asked = RefCell::new(0);
        let (lists, problems) = list_tree(&home.join("database.xml"), &|folder| {
            *asked.borrow_mut() += 1;
            fs::create_dir_all(folder).unwrap();
            false
        });
        assert!(lists.is_empty());
        assert_eq!(asked.into_inner(), LIST_FOLDERS.len());
        assert!(
            problems
                .iter()
                .all(|problem| *problem == Problem::Elsewhere)
        );
        assert_eq!(problems.len(), LIST_FOLDERS.len());
        fs::remove_dir_all(&home).unwrap();
    }
}
