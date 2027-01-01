//! Traktor's `collection.nml`.
//!
//! Native Instruments does not publish the format. Times are milliseconds, ratings are 0 to 255 in
//! steps of 51 and hot cue slots start at 0, with -1 for a mark without a pad. A file is named by
//! its volume, its folders (`/:Music/:Dub/:`) and its file name. An address that the file points
//! to is never opened here, and its own definitions are refused.

use super::file::{TagLimit, replace_checked};
use super::location::{LocationError, is_stream, parse_location, to_uri};
use super::model::{
    CueKind, ExchangeCue, ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange,
    SavedLoop, TempoMarker, file_title,
};
use super::warning::{WarningKind, Warnings};
use super::xml::{Attributes, Pairs, allowed, element, label, same_playlists, shared_slots};
use super::{ExportReport, source_info};
use crate::track_meta::{MusicalKey, is_valid_bpm, path_cache_key};
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, Event};
use quick_xml::{Reader, Writer};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Far above a library of 100 000 tracks with cues.
const MAX_FILE: u64 = 2_000_000_000;
const MAX_ELEMENT: usize = 8 * 1024 * 1024;
const MAX_TRACKS: usize = 1_000_000;
const MAX_ENTRIES: usize = 10_000_000;
/// Per track, for cues and loops together.
const MAX_MARKS: usize = 10_000;
/// Per track. A mix of some hours can have a marker on every beat.
const MAX_GRID: usize = 100_000;
const MAX_FOLDER_DEPTH: usize = 64;
/// Hot cue pads 1 to 8.
const TRAKTOR_SLOTS: u8 = 8;
/// What a Mac calls the drive it starts from. Traktor writes it like any other volume.
const MAC_BOOT_VOLUME: &str = "Macintosh HD";
/// Traktor's name for a mark that nobody named.
const NO_NAME: &str = "n.n.";
/// Track colors 1 to 7: red, orange, yellow, green, blue, violet, magenta. Traktor stores the
/// number only, so the exact shades are ours.
const COLORS: [u32; 7] = [
    0xFF_0000, 0xFF_8000, 0xFF_FF00, 0x00_FF00, 0x00_00FF, 0x80_00FF, 0xFF_00FF,
];
/// `INFO` values that Traktor writes and SLKTR has no field for.
const NO_FIELD: [&str; 8] = [
    "LABEL",
    "REMIXER",
    "PRODUCER",
    "MIX",
    "CATALOG_NO",
    "KEY_LYRICS",
    "RELEASE_DATE",
    "PLAYCOUNT",
];

// ── Reading ───────────────────────────────────────────────────────────────────────────────

/// A grid marker before the tempo of its track is known.
struct Grid {
    start: f64,
    bpm: Option<f64>,
}

#[derive(Default)]
struct OpenEntry {
    track: ExchangeTrack,
    /// The text that playlists name the track with, and the file it stands for.
    location: Option<(String, Result<PathBuf, LocationError>)>,
    grids: Vec<Grid>,
    /// Whether the last `CUE_V2` is a grid marker, which a `GRID` element inside belongs to.
    in_grid: bool,
}

/// A `NODE` that is still open.
#[derive(Default)]
struct OpenNode {
    playlist: ExchangePlaylist,
    smart: bool,
    announced: Option<usize>,
    found: usize,
}

#[derive(Default)]
struct State {
    keys: HashMap<String, usize>,
    paths: HashMap<String, usize>,
    streams: HashSet<String>,
    entry: Option<OpenEntry>,
    nodes: Vec<OpenNode>,
    in_collection: bool,
    in_playlists: bool,
    in_sets: bool,
    seen_collection: bool,
    seen_playlists: bool,
    announced: Option<usize>,
    found: usize,
    entries: usize,
}

/// Reads a Traktor collection or an exported playlist. Missing files stay in it. This does not
/// look for the files.
///
/// Damaged XML is an error. A bad value only adds a warning.
pub fn read(path: &Path) -> Result<LibraryExchange, String> {
    let open = |error: io::Error| format!("Could not open the Traktor file: {error}");
    let file = File::open(path).map_err(open)?;
    if file.metadata().map_err(open)?.len() > MAX_FILE {
        return Err("Could not open the Traktor file: the file is too large".into());
    }
    let mut exchange = LibraryExchange::new(ExchangeFormat::Traktor, file_title(path, "Traktor"));
    exchange.source = source_info(ExchangeFormat::Traktor, path);

    let not_traktor = || "This file is not a Traktor collection.".to_owned();
    let mut reader = Reader::from_reader(TagLimit::new(file, MAX_ELEMENT));
    let mut state = State::default();
    let mut depth = 0usize;
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        let event = reader.read_event_into(&mut buffer);
        let at = reader.buffer_position();
        let malformed =
            |error: &dyn std::fmt::Display| format!("Malformed Traktor file at byte {at}: {error}");
        match event.map_err(|error| malformed(&error))? {
            Event::Start(element) => {
                depth += 1;
                if depth == 1 && element.name().as_ref() != "NML" {
                    return Err(not_traktor());
                }
                state.start(&element, &mut exchange)?;
            }
            Event::Empty(element) => {
                if depth == 0 {
                    return Err(not_traktor());
                }
                state.start(&element, &mut exchange)?;
                state.end(element.name().as_ref(), &mut exchange);
            }
            Event::End(element) => {
                depth = depth.saturating_sub(1);
                state.end(element.name().as_ref(), &mut exchange);
            }
            Event::DocType(_) => {
                return Err(malformed(
                    &"it contains its own definitions, which are not allowed",
                ));
            }
            Event::Eof if depth > 0 => return Err(malformed(&"the file ends too early")),
            Event::Eof => break,
            _ => {}
        }
    }
    if !state.seen_collection && !state.seen_playlists {
        return Err(not_traktor());
    }
    let warnings = &exchange.warnings;
    exchange.complete = state.seen_collection
        && state.seen_playlists
        && [
            WarningKind::UnsupportedLocation,
            WarningKind::RepeatedTrackId,
            WarningKind::UnknownPlaylistTrack,
            WarningKind::CountMismatch,
            WarningKind::DamagedText,
            WarningKind::DamagedRecord,
        ]
        .iter()
        .all(|kind| warnings.count(*kind) == 0);
    // Traktor puts everything in one folder called `$ROOT`.
    if let [root] = exchange.playlists.as_mut_slice()
        && root.name == "$ROOT"
        && root.is_folder
    {
        exchange.playlists = std::mem::take(&mut root.children);
    }
    Ok(exchange)
}

impl State {
    fn start(
        &mut self,
        element: &BytesStart<'_>,
        exchange: &mut LibraryExchange,
    ) -> Result<(), String> {
        let name = element.name();
        let name = name.as_ref();
        let source = &mut exchange.source;
        let warnings = &mut exchange.warnings;
        let attributes = |warnings: &mut Warnings| Attributes::read(element, warnings);
        if let Some(entry) = &mut self.entry {
            entry.child(name, &attributes(warnings), warnings);
            return Ok(());
        }
        match name {
            "NML" => source.vendor_version = attributes(warnings).owned("VERSION"),
            "HEAD" => {
                let head = attributes(warnings);
                source.vendor = head.owned("PROGRAM").or_else(|| head.owned("COMPANY"));
            }
            "COLLECTION" => {
                self.in_collection = true;
                self.seen_collection = true;
                self.announced = attributes(warnings)
                    .text("ENTRIES")
                    .and_then(|n| n.parse().ok());
            }
            "PLAYLISTS" => {
                self.in_playlists = true;
                self.seen_playlists = true;
            }
            "SETS" => self.in_sets = true,
            "SET" if self.in_sets => warnings.add(WarningKind::UnsupportedField, "Remix set"),
            "ENTRY" if self.in_collection => {
                self.found += 1;
                if self.found > MAX_TRACKS {
                    return Err("The Traktor collection has too many tracks.".into());
                }
                let entry = attributes(warnings);
                self.entry = Some(OpenEntry {
                    track: ExchangeTrack {
                        title: entry.owned("TITLE"),
                        artist: entry.owned("ARTIST"),
                        ..ExchangeTrack::default()
                    },
                    ..OpenEntry::default()
                });
            }
            "NODE" if self.in_playlists => {
                if self.nodes.len() >= MAX_FOLDER_DEPTH {
                    return Err(
                        "The Traktor playlists have too many folders inside each other.".into(),
                    );
                }
                let node = attributes(warnings);
                let title = node.text("NAME").unwrap_or("Untitled").to_owned();
                let kind = node.text("TYPE").unwrap_or_default();
                if !matches!(kind, "FOLDER" | "PLAYLIST" | "SMARTLIST") {
                    warnings.add(WarningKind::DamagedRecord, title.clone());
                }
                self.nodes.push(OpenNode {
                    playlist: ExchangePlaylist {
                        name: title,
                        is_folder: kind == "FOLDER",
                        ..ExchangePlaylist::default()
                    },
                    smart: kind == "SMARTLIST",
                    ..OpenNode::default()
                });
            }
            "SUBNODES" | "PLAYLIST" if self.in_playlists => {
                let count = if name == "SUBNODES" {
                    "COUNT"
                } else {
                    "ENTRIES"
                };
                if let Some(node) = self.nodes.last_mut() {
                    node.announced = attributes(warnings)
                        .text(count)
                        .and_then(|n| n.parse().ok());
                }
            }
            "ENTRY" if self.in_playlists => {
                self.entries += 1;
                if self.entries > MAX_ENTRIES {
                    return Err("The Traktor playlists have too many entries.".into());
                }
                if let Some(node) = self.nodes.last_mut() {
                    node.found += usize::from(!node.playlist.is_folder);
                }
            }
            "PRIMARYKEY" if self.in_playlists => {
                let key = attributes(warnings);
                self.add_entry(&key, warnings);
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, name: &str, exchange: &mut LibraryExchange) {
        match name {
            "ENTRY" => {
                if let Some(entry) = self.entry.take() {
                    self.finish_track(entry, exchange);
                }
            }
            "NODE" => {
                let Some(node) = self.nodes.pop() else {
                    return;
                };
                if node
                    .announced
                    .is_some_and(|announced| announced != node.found)
                {
                    exchange
                        .warnings
                        .add(WarningKind::CountMismatch, node.playlist.name.clone());
                }
                if let Some(parent) = self.nodes.last_mut() {
                    parent.found += usize::from(parent.playlist.is_folder);
                }
                // Traktor's own lists for loops and recordings. Empty ones say nothing.
                let unused = matches!(node.playlist.name.as_str(), "_LOOPS" | "_RECORDINGS")
                    && node.playlist.tracks.is_empty()
                    && exchange.source.vendor.as_deref() != Some("SLKTR");
                if node.smart {
                    exchange
                        .warnings
                        .add(WarningKind::SmartCrate, node.playlist.name);
                } else if !unused {
                    match self.nodes.last_mut() {
                        Some(parent) => parent.playlist.children.push(node.playlist),
                        None => exchange.playlists.push(node.playlist),
                    }
                }
            }
            "COLLECTION" => {
                self.in_collection = false;
                if self
                    .announced
                    .is_some_and(|announced| announced != self.found)
                {
                    exchange
                        .warnings
                        .add(WarningKind::CountMismatch, "COLLECTION");
                }
            }
            "PLAYLISTS" => self.in_playlists = false,
            "SETS" => self.in_sets = false,
            _ => {}
        }
    }

    fn finish_track(&mut self, entry: OpenEntry, exchange: &mut LibraryExchange) {
        let mut track = entry.track;
        let warnings = &mut exchange.warnings;
        let (key, path) = match entry.location {
            Some((key, Ok(path))) => (key, path),
            Some((key, Err(LocationError::Stream))) => {
                warnings.add(WarningKind::Stream, track.title.unwrap_or_default());
                self.streams.insert(key);
                return;
            }
            _ => {
                warnings.add(
                    WarningKind::UnsupportedLocation,
                    track.title.unwrap_or_default(),
                );
                return;
            }
        };
        track.path = path;
        track.external_id = Some(key.clone());
        for grid in entry.grids {
            match grid.bpm.or(track.bpm).filter(|bpm| is_valid_bpm(*bpm)) {
                Some(bpm) => track.tempo.push(TempoMarker {
                    start: grid.start,
                    bpm,
                    beats_per_bar: 4,
                    beat_in_bar: 1,
                }),
                None => track.drop_mark(WarningKind::InvalidTempo, warnings),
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
        let index = exchange.tracks.len();
        if self.keys.insert(key.clone(), index).is_some() {
            warnings.add(WarningKind::RepeatedTrackId, key);
        }
        self.paths
            .entry(path_cache_key(&track.path))
            .or_insert(index);
        exchange.tracks.push(track);
    }

    fn add_entry(&mut self, attributes: &Attributes, warnings: &mut Warnings) {
        let key = attributes.raw("KEY").unwrap_or_default();
        match attributes.text("TYPE") {
            Some("TRACK") => {}
            // The file of a stem track is in the collection like any other.
            Some("STEM") if self.keys.contains_key(key) => {}
            Some("STREAM") => return warnings.add(WarningKind::Stream, key),
            // A remix set or a missing stem, which SLKTR does not have.
            Some(other) => return warnings.add(WarningKind::UnsupportedField, other),
            None => return warnings.add(WarningKind::DamagedRecord, key),
        }
        let Some(node) = self.nodes.last_mut() else {
            return warnings.add(WarningKind::UnknownPlaylistTrack, key);
        };
        // The same file can be written with another case of a Windows name.
        let track = self.keys.get(key).or_else(|| {
            let (volume, rest) = key.split_once("/:")?;
            let (folders, file) = match rest.rsplit_once("/:") {
                Some((folders, file)) => (format!("/:{folders}/:"), file),
                None => ("/:".to_owned(), rest),
            };
            let path = path_of(volume, &folders, file).ok()?;
            self.paths.get(&path_cache_key(&path))
        });
        match track {
            Some(&index) => node.playlist.tracks.push(index),
            None if self.streams.contains(key) => {}
            None => warnings.add(WarningKind::UnknownPlaylistTrack, key),
        }
    }
}

impl OpenEntry {
    /// An element inside a track.
    fn child(&mut self, name: &str, attributes: &Attributes, warnings: &mut Warnings) {
        let track = &mut self.track;
        match name {
            "LOCATION" => {
                let location = attributes;
                let part = |name| location.raw(name).unwrap_or_default();
                let (volume, folders, file) = (part("VOLUME"), part("DIR"), part("FILE"));
                self.location = Some((
                    format!("{volume}{folders}{file}"),
                    path_of(volume, folders, file),
                ));
            }
            "ALBUM" => track.album = attributes.owned("TITLE"),
            "INFO" => read_info(attributes, track, warnings),
            "TEMPO" => {
                if let Some(text) = attributes.text("BPM") {
                    match text.parse().ok() {
                        Some(bpm) if is_valid_bpm(bpm) => track.bpm = Some(bpm),
                        // A track that was not analyzed.
                        Some(0.0) => {}
                        _ => warnings.add(WarningKind::InvalidBpm, text),
                    }
                }
            }
            "MUSICAL_KEY" => {
                if let Some(text) = attributes.text("VALUE") {
                    match text.parse::<u8>() {
                        Ok(value @ 0..12) => track.key = Some(MusicalKey::major(value)),
                        Ok(value @ 12..24) => track.key = Some(MusicalKey::minor(value - 12)),
                        _ => warnings.add(WarningKind::UnknownKey, text),
                    }
                }
            }
            "CUE_V2" => self.read_mark(attributes, warnings),
            "GRID" if self.in_grid => {
                if let Some(grid) = self.grids.last_mut() {
                    grid.bpm = attributes.number("BPM").filter(|bpm| is_valid_bpm(*bpm));
                }
            }
            "STEMS" => warnings.add(WarningKind::UnsupportedField, "Stems"),
            _ => {}
        }
    }

    fn read_mark(&mut self, attributes: &Attributes, warnings: &mut Warnings) {
        let track = &mut self.track;
        let kind = attributes.text("TYPE").unwrap_or("0");
        self.in_grid = false;
        let invalid = match kind {
            "4" => WarningKind::InvalidTempo,
            "5" => WarningKind::InvalidLoop,
            _ => WarningKind::InvalidCue,
        };
        let full =
            track.cues.len() + track.loops.len() >= MAX_MARKS || self.grids.len() >= MAX_GRID;
        let Some(start) = attributes.time("START").filter(|_| !full) else {
            return track.drop_mark(invalid, warnings);
        };
        let start = start / 1000.0;
        if kind == "4" {
            self.grids.push(Grid { start, bpm: None });
            self.in_grid = true;
        }
        let label_text = attributes.owned("NAME").filter(|name| name != NO_NAME);
        let color = attributes.text("COLOR").and_then(|text| {
            let digits = text.strip_prefix('#').filter(|digits| {
                digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())
            });
            let color = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok());
            if color.is_none() {
                warnings.add(WarningKind::InvalidColor, text);
            }
            color
        });
        let mut slot = match attributes.number("HOTCUE") {
            Some(number) if (0.0..=255.0).contains(&number) => Some(number as u8),
            _ => None,
        };
        // A grid marker is a cue only when it sits on a pad.
        if kind == "4" && slot.is_none() {
            return;
        }
        let taken = |slot| {
            track.cues.iter().any(|cue| cue.slot == slot)
                || track.loops.iter().any(|saved| saved.slot == slot)
        };
        if slot.is_some() && taken(slot) {
            warnings.add(WarningKind::RepeatedCueSlot, label(track));
            slot = None;
        }
        let kind = match kind {
            "0" | "4" => CueKind::Cue,
            "1" => CueKind::FadeIn,
            "2" => CueKind::FadeOut,
            "3" => CueKind::Load,
            "5" => {
                let Some(length) = attributes.number("LEN").filter(|length| *length > 0.0) else {
                    return track.drop_mark(invalid, warnings);
                };
                track.loops.push(SavedLoop {
                    start,
                    end: (start * 1000.0 + length) / 1000.0,
                    slot,
                    label: label_text,
                    color,
                });
                return;
            }
            _ => return track.drop_mark(invalid, warnings),
        };
        track.cues.push(ExchangeCue {
            slot,
            position: start,
            label: label_text,
            color,
            kind,
        });
    }
}

fn read_info(info: &Attributes, track: &mut ExchangeTrack, warnings: &mut Warnings) {
    track.genre = info.owned("GENRE");
    track.comments = info.owned("COMMENT");
    track.duration = info
        .time("PLAYTIME_FLOAT")
        .filter(|seconds| *seconds > 0.0)
        .or_else(|| info.time("PLAYTIME").filter(|seconds| *seconds > 0.0));
    // `MUSICAL_KEY` is what Traktor works with. This is the text a DJ can type.
    if track.key.is_none()
        && let Some(text) = info.text("KEY")
    {
        track.key = MusicalKey::parse(text);
        if track.key.is_none() {
            warnings.add(WarningKind::UnknownKey, text);
        }
    }
    if let Some(text) = info.text("RANKING") {
        match text
            .parse::<u8>()
            .ok()
            .filter(|value| value.is_multiple_of(51))
        {
            Some(0) => {}
            Some(value) => track.rating = Some(value / 51),
            None => warnings.add(WarningKind::InvalidRating, text),
        }
    }
    if let Some(text) = info.text("COLOR") {
        match text.parse::<usize>() {
            Ok(0) => {}
            Ok(number) if number <= COLORS.len() => track.color = Some(COLORS[number - 1]),
            _ => warnings.add(WarningKind::InvalidColor, text),
        }
    }
    for name in NO_FIELD {
        if info.text(name).is_some_and(|value| value != "0") {
            warnings.add(WarningKind::UnsupportedField, name);
        }
    }
}

// ── Locations ─────────────────────────────────────────────────────────────────────────────

/// The path that `VOLUME`, `DIR` and `FILE` name.
///
/// A drive letter is a Windows drive and two slashes a network computer. Any other volume is a
/// Mac drive: the one it starts from is `/`, the others are under `/Volumes`. A Mac also answers
/// under `/Volumes` for a start drive with a changed name.
fn path_of(volume: &str, folders: &str, file: &str) -> Result<PathBuf, LocationError> {
    let unsupported = Err(LocationError::Unsupported);
    if is_stream(volume) || is_stream(file) {
        return Err(LocationError::Stream);
    }
    if volume.contains("://") || file.contains("://") {
        return unsupported;
    }
    let Some(folders) = folders.strip_prefix("/:") else {
        return unsupported;
    };
    if file.is_empty() || !(folders.is_empty() || folders.ends_with("/:")) {
        return unsupported;
    }
    let drive =
        volume.len() == 2 && volume.as_bytes()[0].is_ascii_alphabetic() && volume.ends_with(':');
    let network = volume.starts_with("\\\\") || volume.starts_with("//");
    let windows = drive || network;
    let mut parts: Vec<&str> = folders
        .split("/:")
        .filter(|part| !part.is_empty())
        .collect();
    parts.push(file);
    // A separator inside one name would name another file.
    if parts
        .iter()
        .any(|part| part.contains('/') || (windows && part.contains('\\')))
    {
        return unsupported;
    }
    let start = if drive {
        volume.to_owned()
    } else if network {
        let host: Vec<&str> = volume
            .split(['/', '\\'])
            .filter(|part| !part.is_empty())
            .collect();
        if host.is_empty() {
            return unsupported;
        }
        format!("//{}", host.join("/"))
    } else if volume.is_empty() || volume.contains(['/', '\\']) || matches!(volume, "." | "..") {
        return unsupported;
    } else if volume.eq_ignore_ascii_case(MAC_BOOT_VOLUME) {
        String::new()
    } else {
        format!("/Volumes/{volume}")
    };
    let mut text = format!("{start}/{}", parts.join("/"));
    if windows && cfg!(windows) {
        text = text.replace('/', "\\");
    }
    if text.trim() == text {
        parse_location(&text)
    } else {
        // Plain text is trimmed. An address keeps a space at the end of a name.
        parse_location(&to_uri(Path::new(&text)).ok_or(LocationError::Unsupported)?)
    }
}

struct Location {
    volume: String,
    folders: String,
    file: String,
}

impl Location {
    /// The reverse of [`path_of`]. `None` when Traktor's way of writing cannot name this file.
    fn of(path: &Path) -> Option<Self> {
        let text = path.to_str()?;
        if !text.chars().all(|c| allowed(c) && !c.is_control()) {
            return None;
        }
        let bytes = text.as_bytes();
        let drive = bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/');
        let network = text.starts_with("\\\\") || text.starts_with("//");
        let windows = drive || network;
        if !windows && !text.starts_with('/') {
            return None;
        }
        let mut parts: Vec<&str> = text
            .split(|c| c == '/' || (windows && c == '\\'))
            .filter(|part| !part.is_empty())
            .collect();
        let volume = if drive {
            parts.remove(0).to_owned()
        } else if network {
            if parts.len() < 3 {
                return None;
            }
            format!("\\\\{}", parts.remove(0))
        } else if parts.len() > 2 && parts[0] == "Volumes" {
            parts.remove(0);
            parts.remove(0).to_owned()
        } else {
            MAC_BOOT_VOLUME.to_owned()
        };
        let file = parts.pop()?.to_owned();
        let folders = parts
            .iter()
            .map(|part| format!("{part}/:"))
            .collect::<String>();
        let location = Self {
            volume,
            folders: format!("/:{folders}"),
            file,
        };
        // What is written must name the same file again.
        let back = path_of(&location.volume, &location.folders, &location.file).ok()?;
        let boot = format!("/Volumes/{MAC_BOOT_VOLUME}/");
        (path_cache_key(&back) == path_cache_key(path) || text.starts_with(&boot))
            .then_some(location)
    }

    fn key(&self) -> String {
        format!("{}{}{}", self.volume, self.folders, self.file)
    }
}

// ── Writing ───────────────────────────────────────────────────────────────────────────────

/// Writes a new NML file for the DJ to import into Traktor. The file is read back and compared
/// before it replaces `target`. A collection that SLKTR did not write is never replaced.
pub fn write(exchange: &LibraryExchange, target: &Path) -> Result<ExportReport, String> {
    run(exchange, target, true)
}

/// What [`write`] would report. Writes nothing.
pub(super) fn plan(exchange: &LibraryExchange, target: &Path) -> Result<ExportReport, String> {
    run(exchange, target, false)
}

fn run(exchange: &LibraryExchange, target: &Path, save: bool) -> Result<ExportReport, String> {
    refuse_foreign(target)?;
    let mut out = Out {
        warnings: exchange.warnings.clone(),
        keys: vec![None; exchange.tracks.len()],
    };
    // The tracks to write, and where each track of the exchange ends up in the file.
    let mut written: Vec<(usize, Location)> = Vec::new();
    let mut positions = vec![None; exchange.tracks.len()];
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (index, track) in exchange.tracks.iter().enumerate() {
        let shown = || track.path.display().to_string();
        let Some(location) = Location::of(&track.path) else {
            out.warnings.add(WarningKind::UnwritablePath, shown());
            continue;
        };
        out.keys[index] = Some(location.key());
        // Traktor knows a track by its file, so one file has one entry.
        let same = path_cache_key(
            &path_of(&location.volume, &location.folders, &location.file)
                .map_err(|_| format!("Could not write the path {}", shown()))?,
        );
        if let Some(&position) = seen.get(&same) {
            out.warnings
                .add(WarningKind::NotInFormat, "second entry of one file");
            out.keys[index] = Some(written[position].1.key());
            positions[index] = Some(position);
        } else {
            seen.insert(same, written.len());
            positions[index] = Some(written.len());
            written.push((index, location));
        }
    }
    if save {
        replace_checked(
            target,
            |file| {
                out.library(
                    &mut Writer::new_with_indent(file, b' ', 2),
                    exchange,
                    &written,
                )
            },
            |partial| check(partial, exchange, &written, &positions),
        )?;
    } else {
        out.library(&mut Writer::new(io::sink()), exchange, &written)
            .map_err(|error| error.to_string())?;
    }
    Ok(ExportReport {
        copies: None,
        path: target.to_owned(),
        tracks: written.len(),
        playlists: exchange
            .walk_playlists()
            .iter()
            .filter(|(_, playlist)| !playlist.is_folder)
            .count(),
        warnings: out.warnings,
    })
}

/// Traktor's own collection holds far more than an export. Losing it would lose the DJ's work.
fn refuse_foreign(target: &Path) -> Result<(), String> {
    if !target.is_file() {
        return Ok(());
    }
    let named = target
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("nml"));
    let refuse = || {
        Err(format!(
            "{} was not written by SLKTR and may be your Traktor collection. Choose another name.",
            target.display()
        ))
    };
    let Ok(file) = File::open(target) else {
        return refuse();
    };
    let mut reader = Reader::from_reader(TagLimit::new(file, MAX_ELEMENT));
    let mut buffer = Vec::new();
    let mut nml = false;
    loop {
        buffer.clear();
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(element) | Event::Empty(element)) => match element.name().as_ref() {
                "NML" if !nml => nml = true,
                "HEAD" if nml => {
                    let head = Attributes::read(&element, &mut Warnings::default());
                    if head.text("PROGRAM") == Some("SLKTR") {
                        return Ok(());
                    }
                    return refuse();
                }
                _ if nml => return refuse(),
                _ => break,
            },
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    if nml || named { refuse() } else { Ok(()) }
}

/// Reads the new file back and compares everything that a DJ would miss.
fn check(
    partial: &Path,
    exchange: &LibraryExchange,
    written: &[(usize, Location)],
    positions: &[Option<usize>],
) -> Result<(), String> {
    let back = read(partial)?;
    if !back.complete || back.tracks.len() != written.len() {
        return Err("tracks are missing".into());
    }
    for ((index, location), found) in written.iter().zip(&back.tracks) {
        let track = &exchange.tracks[*index];
        if found.external_id != Some(location.key())
            || track.cues.len() != found.cues.len()
            || track.loops.len() != found.loops.len()
            || track.tempo.iter().filter(|m| is_valid_bpm(m.bpm)).count() != found.tempo.len()
        {
            return Err(format!("{} reads back differently", track.path.display()));
        }
    }
    if same_playlists(&back, exchange, positions) {
        Ok(())
    } else {
        Err("the playlists read back differently".into())
    }
}

struct Out {
    warnings: Warnings,
    /// The playlist key of each track, or `None` for one that is left out.
    keys: Vec<Option<String>>,
}

impl Out {
    fn open<W: Write>(
        &mut self,
        xml: &mut Writer<W>,
        name: &'static str,
        pairs: Pairs,
    ) -> io::Result<()> {
        let element = element(name, pairs, &mut self.warnings);
        xml.write_event(Event::Start(element))
    }

    fn empty<W: Write>(
        &mut self,
        xml: &mut Writer<W>,
        name: &'static str,
        pairs: Pairs,
    ) -> io::Result<()> {
        let element = element(name, pairs, &mut self.warnings);
        xml.write_event(Event::Empty(element))
    }

    fn library<W: Write>(
        &mut self,
        xml: &mut Writer<W>,
        exchange: &LibraryExchange,
        written: &[(usize, Location)],
    ) -> io::Result<()> {
        // Only Traktor 4, with its version 20, keeps a tempo for each grid marker.
        let flexible = exchange.tracks.iter().any(|track| !steady(&track.tempo));
        let version = if flexible { "20" } else { "19" };
        xml.write_event(Event::Decl(BytesDecl::new(
            "1.0",
            Some("UTF-8"),
            Some("no"),
        )))?;
        self.open(xml, "NML", vec![("VERSION", version.into())])?;
        let head = vec![
            ("COMPANY", "www.native-instruments.com".to_owned()),
            ("PROGRAM", "SLKTR".to_owned()),
        ];
        self.empty(xml, "HEAD", head)?;
        self.open(
            xml,
            "COLLECTION",
            vec![("ENTRIES", written.len().to_string())],
        )?;
        for (index, location) in written {
            self.track(xml, &exchange.tracks[*index], location)?;
        }
        close(xml, "COLLECTION")?;
        xml.write_event(Event::Start(BytesStart::new("PLAYLISTS")))?;
        self.folder(xml, "$ROOT", &exchange.playlists, "")?;
        close(xml, "PLAYLISTS")?;
        close(xml, "NML")?;
        xml.get_mut().write_all(b"\n")
    }

    fn track<W: Write>(
        &mut self,
        xml: &mut Writer<W>,
        track: &ExchangeTrack,
        location: &Location,
    ) -> io::Result<()> {
        let mut pairs: Pairs = Vec::new();
        pairs.extend(track.title.clone().map(|title| ("TITLE", title)));
        pairs.extend(track.artist.clone().map(|artist| ("ARTIST", artist)));
        self.open(xml, "ENTRY", pairs)?;
        let pairs = vec![
            ("DIR", location.folders.clone()),
            ("FILE", location.file.clone()),
            ("VOLUME", location.volume.clone()),
        ];
        self.empty(xml, "LOCATION", pairs)?;
        if let Some(album) = &track.album {
            self.empty(xml, "ALBUM", vec![("TITLE", album.clone())])?;
        }

        let mut info: Pairs = Vec::new();
        let mut add = |name, value: Option<String>| info.extend(value.map(|value| (name, value)));
        add("GENRE", track.genre.clone());
        add("COMMENT", track.comments.clone());
        add("KEY", track.key.map(MusicalKey::standard));
        add("PLAYCOUNT", track.plays_to_write(&mut self.warnings));
        add(
            "PLAYTIME",
            track.duration.map(|seconds| format!("{seconds:.0}")),
        );
        add(
            "PLAYTIME_FLOAT",
            track.duration.map(|seconds| format!("{seconds:.6}")),
        );
        add(
            "RANKING",
            track
                .rating
                .map(|stars| (u32::from(stars.min(5)) * 51).to_string()),
        );
        add(
            "COLOR",
            track.color.map(|color| self.color(color).to_string()),
        );
        if !info.is_empty() {
            self.empty(xml, "INFO", info)?;
        }
        if let Some(bpm) = track.bpm {
            let pairs = vec![("BPM", format!("{bpm:.6}")), ("BPM_QUALITY", "100".into())];
            self.empty(xml, "TEMPO", pairs)?;
        }
        if let Some(key) = track.key {
            let value = key.tonic() + if key.is_minor() { 12 } else { 0 };
            self.empty(xml, "MUSICAL_KEY", vec![("VALUE", value.to_string())])?;
        }
        self.grid(xml, track)?;
        self.marks(xml, track)?;
        close(xml, "ENTRY")
    }

    /// The number of the nearest of Traktor's colors.
    fn color(&mut self, color: u32) -> usize {
        let parts = |color: u32| [16, 8, 0].map(|shift| i64::from((color >> shift) & 0xFF));
        let wanted = parts(color);
        let distance = |choice: u32| -> i64 {
            parts(choice)
                .iter()
                .zip(wanted)
                .map(|(a, b)| (a - b).pow(2))
                .sum()
        };
        let index = (0..COLORS.len())
            .min_by_key(|&index| distance(COLORS[index]))
            .unwrap_or_default();
        if COLORS[index] != color & 0xFF_FFFF {
            self.warnings
                .add(WarningKind::NotInFormat, "exact track color");
        }
        index + 1
    }

    /// Traktor's grid markers sit on the first beat of a bar of four.
    fn grid<W: Write>(&mut self, xml: &mut Writer<W>, track: &ExchangeTrack) -> io::Result<()> {
        let steady = steady(&track.tempo);
        for marker in &track.tempo {
            if !is_valid_bpm(marker.bpm) || !marker.start.is_finite() {
                self.warnings.add(WarningKind::InvalidTempo, label(track));
                continue;
            }
            let bar = marker.beats_per_bar.max(1);
            let phase = marker.beat_in_bar.max(1) - 1;
            let mut start = marker.start;
            if bar != 4 {
                self.warnings
                    .add(WarningKind::NotInFormat, "time signature");
            }
            if phase % bar != 0 {
                if steady {
                    // With one tempo, the next first beat says the same.
                    start += f64::from(bar - phase % bar) * 60.0 / marker.bpm;
                } else {
                    self.warnings
                        .add(WarningKind::NotInFormat, "position of the first beat");
                }
            }
            // A grid can begin before the audio does. A later bar says the same.
            if start < 0.0 {
                let seconds = 4.0 * 60.0 / marker.bpm;
                start += (-start / seconds).ceil() * seconds;
            }
            let mut pairs = mark_pairs(4, start, 0.0, None, &None, None);
            pairs[0].1 = "AutoGrid".into();
            self.open(xml, "CUE_V2", pairs)?;
            self.empty(xml, "GRID", vec![("BPM", format!("{:.6}", marker.bpm))])?;
            close(xml, "CUE_V2")?;
        }
        Ok(())
    }

    fn marks<W: Write>(&mut self, xml: &mut Writer<W>, track: &ExchangeTrack) -> io::Result<()> {
        let (cue_slots, loop_slots) = shared_slots(track, TRAKTOR_SLOTS, &mut self.warnings);
        for (cue, slot) in track.cues.iter().zip(cue_slots) {
            let kind = match cue.kind {
                CueKind::Cue => 0,
                CueKind::FadeIn => 1,
                CueKind::FadeOut => 2,
                CueKind::Load => 3,
            };
            let pairs = mark_pairs(kind, cue.position, 0.0, slot, &cue.label, cue.color);
            self.empty(xml, "CUE_V2", pairs)?;
        }
        for (saved, slot) in track.loops.iter().zip(loop_slots) {
            // Rounding must not close a very short loop.
            let length = (saved.end * 1000.0 - saved.start * 1000.0).max(1.0);
            let pairs = mark_pairs(5, saved.start, length, slot, &saved.label, saved.color);
            self.empty(xml, "CUE_V2", pairs)?;
        }
        Ok(())
    }

    /// `path` holds the names above, so that a playlist keeps its ID from one export to the next.
    fn folder<W: Write>(
        &mut self,
        xml: &mut Writer<W>,
        name: &str,
        children: &[ExchangePlaylist],
        path: &str,
    ) -> io::Result<()> {
        let pairs = vec![("TYPE", "FOLDER".into()), ("NAME", name.to_owned())];
        self.open(xml, "NODE", pairs)?;
        self.open(xml, "SUBNODES", vec![("COUNT", children.len().to_string())])?;
        for (index, playlist) in children.iter().enumerate() {
            let path = format!("{path}/{index} {}", playlist.name);
            if playlist.is_folder {
                self.folder(xml, &playlist.name, &playlist.children, &path)?;
            } else {
                self.playlist(xml, playlist, &path)?;
            }
        }
        close(xml, "SUBNODES")?;
        close(xml, "NODE")
    }

    fn playlist<W: Write>(
        &mut self,
        xml: &mut Writer<W>,
        playlist: &ExchangePlaylist,
        path: &str,
    ) -> io::Result<()> {
        let keys: Vec<String> = playlist
            .tracks
            .iter()
            .filter_map(|&index| self.keys.get(index).cloned().flatten())
            .collect();
        let pairs = vec![("TYPE", "PLAYLIST".into()), ("NAME", playlist.name.clone())];
        self.open(xml, "NODE", pairs)?;
        let pairs = vec![
            ("ENTRIES", keys.len().to_string()),
            ("TYPE", "LIST".into()),
            ("UUID", uuid(path)),
        ];
        self.open(xml, "PLAYLIST", pairs)?;
        for key in keys {
            xml.write_event(Event::Start(BytesStart::new("ENTRY")))?;
            self.empty(
                xml,
                "PRIMARYKEY",
                vec![("TYPE", "TRACK".into()), ("KEY", key)],
            )?;
            close(xml, "ENTRY")?;
        }
        close(xml, "PLAYLIST")?;
        close(xml, "NODE")
    }
}

fn close<W: Write>(xml: &mut Writer<W>, name: &'static str) -> io::Result<()> {
    xml.write_event(Event::End(BytesEnd::new(name)))
}

fn steady(markers: &[TempoMarker]) -> bool {
    markers
        .iter()
        .all(|marker| (marker.bpm - markers[0].bpm).abs() < 0.01)
}

fn mark_pairs(
    kind: u8,
    start: f64,
    length: f64,
    slot: Option<u8>,
    name: &Option<String>,
    color: Option<u32>,
) -> Pairs {
    let mut pairs: Pairs = vec![
        ("NAME", name.clone().unwrap_or_else(|| NO_NAME.to_owned())),
        ("DISPL_ORDER", "0".into()),
        ("TYPE", kind.to_string()),
        ("START", format!("{:.6}", start * 1000.0)),
        ("LEN", format!("{length:.6}")),
        ("REPEATS", "-1".into()),
        (
            "HOTCUE",
            slot.map_or("-1".to_owned(), |slot| slot.to_string()),
        ),
    ];
    if let Some(color) = color {
        pairs.push(("COLOR", format!("#{:06X}", color & 0xFF_FFFF)));
    }
    pairs
}

/// 32 hex digits, as Traktor names its playlists. FNV-1a, so that it never changes.
fn uuid(text: &str) -> String {
    let hash = text.bytes().fold(
        0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128,
        |hash, byte| (hash ^ u128::from(byte)).wrapping_mul(0x0100_0000_0000_0000_0000_013b),
    );
    format!("{hash:032x}")
}
