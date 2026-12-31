//! Rekordbox XML, the file that Rekordbox exports and imports.
//!
//! The format is described in Pioneer DJ's "rekordbox XML format list". Times are seconds, ratings
//! are 0 to 255 in steps of 51 and slots start at 0, with -1 for a memory cue. An address that
//! the file points to is never opened here, and its own definitions are refused.

use super::file::{TagLimit, replace_checked};
use super::location::{LocationError, parse_location, to_uri};
use super::model::{
    CueKind, ExchangeCue, ExchangeFormat, ExchangePlaylist, ExchangeTrack, LibraryExchange,
    SavedLoop, TempoMarker, file_title,
};
use super::warning::{WarningKind, Warnings};
use super::{ExportReport, source_info};
use crate::track_meta::{MusicalKey, is_valid_bpm, path_cache_key};
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, Event};
use quick_xml::{Reader, Writer, XmlVersion};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

/// Far above a library of 100 000 tracks with cues.
const MAX_FILE: u64 = 2_000_000_000;
const MAX_ELEMENT: usize = 8 * 1024 * 1024;
const MAX_TRACKS: usize = 1_000_000;
const MAX_ENTRIES: usize = 10_000_000;
/// Per track, for cues and loops together, and for tempo markers.
const MAX_MARKS: usize = 10_000;
const MAX_FOLDER_DEPTH: usize = 64;
/// Hot cue pads A to H.
const REKORDBOX_SLOTS: u8 = 8;

/// Track attributes that Rekordbox writes and SLKTR has no field for. Technical ones, such as the
/// bit rate, are left out here, because the audio file itself has them.
const NO_FIELD: [&str; 9] = [
    "Composer",
    "Grouping",
    "Remixer",
    "Label",
    "Mix",
    "Year",
    "DiscNumber",
    "TrackNumber",
    "PlayCount",
];

struct Attributes(Vec<(String, String)>);

impl Attributes {
    fn read(element: &BytesStart<'_>, warnings: &mut Warnings) -> Self {
        let mut found: Vec<(String, String)> = Vec::new();
        for attribute in element.attributes().with_checks(false) {
            let decoded = attribute.ok().and_then(|attribute| {
                let value = attribute.normalized_value(XmlVersion::Implicit1_0).ok()?;
                let name: &str = attribute.key.as_ref();
                Some((name.to_owned(), value.into_owned()))
            });
            match decoded {
                Some(pair) => found.push(pair),
                None => warnings.add(WarningKind::DamagedText, ""),
            }
        }
        Self(found)
    }

    /// The trimmed value, unless it is empty.
    fn text(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.trim())
            .filter(|value| !value.is_empty())
    }

    fn owned(&self, name: &str) -> Option<String> {
        self.text(name).map(str::to_owned)
    }

    fn number(&self, name: &str) -> Option<f64> {
        self.text(name)?
            .parse()
            .ok()
            .filter(|n: &f64| n.is_finite())
    }

    /// Seconds from the start of the track.
    fn time(&self, name: &str) -> Option<f64> {
        self.number(name).filter(|seconds| *seconds >= 0.0)
    }

    fn color(&self) -> Option<u32> {
        let part = |name| self.text(name)?.parse::<u8>().ok().map(u32::from);
        Some(part("Red")? << 16 | part("Green")? << 8 | part("Blue")?)
    }
}

/// A playlist element that is still open.
struct OpenNode {
    playlist: ExchangePlaylist,
    /// Playlist entries hold a location instead of a track ID.
    by_location: bool,
    announced: Option<usize>,
    found: usize,
}

#[derive(Default)]
struct State {
    tracks: HashMap<String, usize>,
    locations: HashMap<String, usize>,
    streams: HashSet<String>,
    /// `None` inside a track that is being skipped.
    track: Option<Option<ExchangeTrack>>,
    nodes: Vec<OpenNode>,
    in_collection: bool,
    in_playlists: bool,
    seen_collection: bool,
    seen_playlists: bool,
    announced: Option<usize>,
    found: usize,
    entries: usize,
}

/// Reads a Rekordbox XML file. Missing files stay in it. This does not look for the files.
///
/// Damaged XML is an error. A bad value only adds a warning.
pub fn read(path: &Path) -> Result<LibraryExchange, String> {
    let open = |error: io::Error| format!("Could not open Rekordbox XML: {error}");
    let file = File::open(path).map_err(open)?;
    if file.metadata().map_err(open)?.len() > MAX_FILE {
        return Err("Could not open Rekordbox XML: the file is too large".into());
    }
    let mut exchange =
        LibraryExchange::new(ExchangeFormat::Rekordbox, file_title(path, "Rekordbox"));
    exchange.source = source_info(path);

    let mut reader = Reader::from_reader(TagLimit::new(file, MAX_ELEMENT));
    let mut state = State::default();
    let mut depth = 0usize;
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        let event = reader.read_event_into(&mut buffer);
        let at = reader.buffer_position();
        let malformed = |error: &dyn std::fmt::Display| {
            format!("Malformed Rekordbox XML at byte {at}: {error}")
        };
        match event.map_err(|error| malformed(&error))? {
            Event::Start(element) => {
                depth += 1;
                if depth == 1 && element.name().as_ref() != "DJ_PLAYLISTS" {
                    return Err("This XML file is not a Rekordbox library.".into());
                }
                state.start(&element, &mut exchange)?;
            }
            Event::Empty(element) => {
                if depth == 0 {
                    return Err("This XML file is not a Rekordbox library.".into());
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
        return Err("This XML file is not a Rekordbox library.".into());
    }
    let warnings = &exchange.warnings;
    exchange.complete = state.seen_collection
        && state.seen_playlists
        && [
            WarningKind::UnsupportedLocation,
            WarningKind::MissingTrackId,
            WarningKind::RepeatedTrackId,
            WarningKind::UnknownPlaylistTrack,
            WarningKind::CountMismatch,
            WarningKind::DamagedText,
        ]
        .iter()
        .all(|kind| warnings.count(*kind) == 0);
    exchange.playlists = unwrap_root(std::mem::take(&mut exchange.playlists));
    Ok(exchange)
}

/// Rekordbox puts everything in one folder called `ROOT`.
fn unwrap_root(mut playlists: Vec<ExchangePlaylist>) -> Vec<ExchangePlaylist> {
    match playlists.as_mut_slice() {
        [root] if root.name.eq_ignore_ascii_case("ROOT") && root.tracks.is_empty() => {
            std::mem::take(&mut root.children)
        }
        _ => playlists,
    }
}

impl State {
    fn start(
        &mut self,
        element: &BytesStart<'_>,
        exchange: &mut LibraryExchange,
    ) -> Result<(), String> {
        let name = element.name();
        let warnings = &mut exchange.warnings;
        match name.as_ref() {
            "PRODUCT" => {
                let attributes = Attributes::read(element, warnings);
                exchange.source.vendor = attributes.owned("Name");
                exchange.source.vendor_version = attributes.owned("Version");
            }
            "COLLECTION" => {
                self.in_collection = true;
                self.seen_collection = true;
                let attributes = Attributes::read(element, warnings);
                self.announced = attributes.text("Entries").and_then(|n| n.parse().ok());
            }
            "PLAYLISTS" => {
                self.in_playlists = true;
                self.seen_playlists = true;
            }
            "TRACK" if self.in_collection => {
                self.found += 1;
                if self.found > MAX_TRACKS {
                    return Err("The Rekordbox library has too many tracks.".into());
                }
                let attributes = Attributes::read(element, warnings);
                self.track = Some(read_track(&attributes, &mut self.streams, warnings));
            }
            "TRACK" if self.in_playlists => {
                self.entries += 1;
                if self.entries > MAX_ENTRIES {
                    return Err("The Rekordbox playlists have too many entries.".into());
                }
                let attributes = Attributes::read(element, warnings);
                self.add_entry(&attributes, warnings);
            }
            "NODE" if self.in_playlists => {
                if self.nodes.len() >= MAX_FOLDER_DEPTH {
                    return Err(
                        "The Rekordbox playlists have too many folders inside each other.".into(),
                    );
                }
                let attributes = Attributes::read(element, warnings);
                let is_folder = attributes.text("Type") == Some("0");
                let announced = if is_folder { "Count" } else { "Entries" };
                self.nodes.push(OpenNode {
                    playlist: ExchangePlaylist {
                        name: attributes.text("Name").unwrap_or("Untitled").to_owned(),
                        is_folder,
                        ..ExchangePlaylist::default()
                    },
                    by_location: attributes.text("KeyType") == Some("1"),
                    announced: attributes.text(announced).and_then(|n| n.parse().ok()),
                    found: 0,
                });
            }
            "TEMPO" => {
                if let Some(Some(track)) = &mut self.track {
                    let attributes = Attributes::read(element, warnings);
                    read_tempo(&attributes, track, warnings);
                }
            }
            "POSITION_MARK" => {
                if let Some(Some(track)) = &mut self.track {
                    let attributes = Attributes::read(element, warnings);
                    read_mark(&attributes, track, warnings);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, name: &str, exchange: &mut LibraryExchange) {
        match name {
            "TRACK" if self.in_collection => {
                if let Some(Some(track)) = self.track.take() {
                    self.finish_track(track, exchange);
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
                match self.nodes.last_mut() {
                    Some(parent) => {
                        parent.found += usize::from(parent.playlist.is_folder);
                        parent.playlist.children.push(node.playlist);
                    }
                    None => exchange.playlists.push(node.playlist),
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
            _ => {}
        }
    }

    fn finish_track(&mut self, mut track: ExchangeTrack, exchange: &mut LibraryExchange) {
        track.tempo.sort_by(|a, b| a.start.total_cmp(&b.start));
        if track
            .tempo
            .iter()
            .any(|marker| (marker.bpm - track.tempo[0].bpm).abs() >= 0.01)
        {
            exchange
                .warnings
                .add(WarningKind::VariableTempo, label(&track));
        }
        let index = exchange.tracks.len();
        let id = track.external_id.clone().unwrap_or_default();
        match self.tracks.entry(id) {
            Entry::Vacant(free) => {
                free.insert(index);
            }
            Entry::Occupied(taken) => exchange
                .warnings
                .add(WarningKind::RepeatedTrackId, taken.key().clone()),
        }
        self.locations
            .entry(path_cache_key(&track.path))
            .or_insert(index);
        exchange.tracks.push(track);
    }

    fn add_entry(&mut self, attributes: &Attributes, warnings: &mut Warnings) {
        let Some(node) = self.nodes.last_mut() else {
            warnings.add(WarningKind::UnknownPlaylistTrack, "");
            return;
        };
        node.found += usize::from(!node.playlist.is_folder);
        let key = attributes.text("Key").unwrap_or_default();
        let track = if node.by_location {
            parse_location(key)
                .ok()
                .and_then(|path| self.locations.get(&path_cache_key(&path)))
        } else {
            self.tracks.get(key)
        };
        match track {
            Some(&index) => node.playlist.tracks.push(index),
            None if self.streams.contains(key) => {}
            None => warnings.add(WarningKind::UnknownPlaylistTrack, key),
        }
    }
}

fn label(track: &ExchangeTrack) -> String {
    track
        .title
        .clone()
        .unwrap_or_else(|| file_title(&track.path, "Track"))
}

/// `streams` collects the IDs of internet tracks, so that playlists can skip them knowingly.
fn read_track(
    attributes: &Attributes,
    streams: &mut HashSet<String>,
    warnings: &mut Warnings,
) -> Option<ExchangeTrack> {
    let title = attributes.owned("Name");
    let Some(id) = attributes.owned("TrackID") else {
        warnings.add(WarningKind::MissingTrackId, title.unwrap_or_default());
        return None;
    };
    let location = attributes.text("Location").unwrap_or_default();
    let path = match parse_location(location) {
        Ok(path) => path,
        Err(error) => {
            let example = title.unwrap_or_else(|| location.to_owned());
            if error == LocationError::Stream {
                warnings.add(WarningKind::Stream, example);
                streams.insert(id);
            } else {
                warnings.add(WarningKind::UnsupportedLocation, example);
            }
            return None;
        }
    };
    let mut track = ExchangeTrack {
        external_id: Some(id),
        path,
        title,
        artist: attributes.owned("Artist"),
        album: attributes.owned("Album"),
        genre: attributes.owned("Genre"),
        comments: attributes.owned("Comments"),
        duration: attributes
            .time("TotalTime")
            .filter(|seconds| *seconds > 0.0),
        ..ExchangeTrack::default()
    };
    if let Some(text) = attributes.text("AverageBpm").or(attributes.text("Bpm")) {
        match text.parse().ok() {
            Some(bpm) if is_valid_bpm(bpm) => track.bpm = Some(bpm),
            // Rekordbox writes 0.00 for a track it has not analyzed.
            Some(0.0) => {}
            _ => warnings.add(WarningKind::InvalidBpm, text),
        }
    }
    if let Some(text) = attributes.text("Tonality") {
        track.key = MusicalKey::parse(text);
        if track.key.is_none() {
            warnings.add(WarningKind::UnknownKey, text);
        }
    }
    if let Some(text) = attributes.text("Rating") {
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
    if let Some(text) = attributes.text("Colour") {
        let digits = text.strip_prefix("0x").or(text.strip_prefix("0X"));
        track.color = digits
            .filter(|digits| digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|digits| u32::from_str_radix(digits, 16).ok());
        if track.color.is_none() {
            warnings.add(WarningKind::InvalidColor, text);
        }
    }
    for name in NO_FIELD {
        if attributes.text(name).is_some_and(|value| value != "0") {
            warnings.add(WarningKind::UnsupportedField, name);
        }
    }
    Some(track)
}

fn read_tempo(attributes: &Attributes, track: &mut ExchangeTrack, warnings: &mut Warnings) {
    let start = attributes.time("Inizio");
    let bpm = attributes.number("Bpm").filter(|bpm| is_valid_bpm(*bpm));
    let (Some(start), Some(bpm)) = (start, bpm) else {
        warnings.add(WarningKind::InvalidTempo, label(track));
        return;
    };
    if track.tempo.len() >= MAX_MARKS {
        warnings.add(WarningKind::InvalidTempo, label(track));
        return;
    }
    // `4/4`. Older files have only the first number.
    let beats_per_bar = attributes
        .text("Metro")
        .and_then(|metro| metro.split('/').next()?.trim().parse().ok())
        .filter(|beats| (1..=16).contains(beats))
        .unwrap_or(4);
    let beat_in_bar = attributes
        .text("Battito")
        .and_then(|beat| beat.parse().ok())
        .filter(|beat| (1..=beats_per_bar).contains(beat))
        .unwrap_or(1);
    track.tempo.push(TempoMarker {
        start,
        bpm,
        beats_per_bar,
        beat_in_bar,
    });
}

fn read_mark(attributes: &Attributes, track: &mut ExchangeTrack, warnings: &mut Warnings) {
    let kind = attributes.text("Type").unwrap_or("0");
    let is_loop = kind == "4";
    let invalid = if is_loop {
        WarningKind::InvalidLoop
    } else {
        WarningKind::InvalidCue
    };
    let full = track.cues.len() + track.loops.len() >= MAX_MARKS;
    let Some(start) = attributes.time("Start").filter(|_| !full) else {
        warnings.add(invalid, label(track));
        return;
    };
    let name = attributes.owned("Name");
    let color = attributes.color();
    let mut slot = match attributes.number("Num") {
        // A file from another program can leave this out. Every mark was a hot cue then.
        None => (0..=u8::MAX).find(|slot| !slot_used(track, *slot)),
        Some(number) if (0.0..=255.0).contains(&number) => Some(number as u8),
        Some(_) => None,
    };
    if slot.is_some_and(|slot| slot_used(track, slot)) {
        warnings.add(WarningKind::RepeatedCueSlot, label(track));
        slot = None;
    }
    if is_loop {
        let Some(end) = attributes.time("End").filter(|end| *end > start) else {
            warnings.add(invalid, label(track));
            return;
        };
        track.loops.push(SavedLoop {
            start,
            end,
            slot,
            label: name,
            color,
        });
        return;
    }
    let kind = match kind {
        "0" => CueKind::Cue,
        "1" => CueKind::FadeIn,
        "2" => CueKind::FadeOut,
        "3" => CueKind::Load,
        _ => {
            warnings.add(invalid, label(track));
            return;
        }
    };
    track.cues.push(ExchangeCue {
        slot,
        position: start,
        label: name,
        color,
        kind,
    });
}

fn slot_used(track: &ExchangeTrack, slot: u8) -> bool {
    track.cues.iter().any(|cue| cue.slot == Some(slot))
        || track.loops.iter().any(|saved| saved.slot == Some(slot))
}

// ── Writing ───────────────────────────────────────────────────────────────────────────────

/// Writes the whole exchange. The file is read back and compared before it replaces `target`.
pub fn write(exchange: &LibraryExchange, target: &Path) -> Result<ExportReport, String> {
    let mut out = Out {
        warnings: exchange.warnings.clone(),
        ids: vec![None; exchange.tracks.len()],
    };
    let mut uris = Vec::new();
    for (index, track) in exchange.tracks.iter().enumerate() {
        match to_uri(&track.path) {
            Some(uri) => {
                uris.push((index, uri));
                out.ids[index] = Some(uris.len());
            }
            None => out.warnings.add(
                WarningKind::UnwritablePath,
                track.path.display().to_string(),
            ),
        }
    }
    replace_checked(
        target,
        |file| out.library(&mut Writer::new_with_indent(file, b' ', 2), exchange, &uris),
        |partial| check(partial, exchange, &uris),
    )?;
    Ok(ExportReport {
        path: target.to_owned(),
        tracks: uris.len(),
        playlists: exchange
            .walk_playlists()
            .iter()
            .filter(|(_, playlist)| !playlist.is_folder)
            .count(),
        warnings: out.warnings,
    })
}

/// Reads the new file back and compares everything that a DJ would miss.
fn check(
    partial: &Path,
    exchange: &LibraryExchange,
    uris: &[(usize, String)],
) -> Result<(), String> {
    let back = read(partial)?;
    if !back.complete || back.tracks.len() != uris.len() {
        return Err("tracks are missing".into());
    }
    let mut positions = vec![None; exchange.tracks.len()];
    for (position, ((index, _), found)) in uris.iter().zip(&back.tracks).enumerate() {
        positions[*index] = Some(position);
        let track = &exchange.tracks[*index];
        if path_cache_key(&track.path) != path_cache_key(&found.path)
            || track.cues.len() != found.cues.len()
            || track.loops.len() != found.loops.len()
        {
            return Err(format!("{} reads back differently", track.path.display()));
        }
    }
    let list = |playlists: Vec<(usize, &ExchangePlaylist)>, positions: Option<&[Option<usize>]>| {
        playlists
            .into_iter()
            .map(|(depth, playlist)| {
                let tracks: Vec<usize> = match positions {
                    Some(positions) => playlist
                        .tracks
                        .iter()
                        .filter_map(|&index| positions[index])
                        .collect(),
                    None => playlist.tracks.clone(),
                };
                (depth, tracks)
            })
            .collect::<Vec<_>>()
    };
    if list(back.walk_playlists(), None) == list(exchange.walk_playlists(), Some(&positions)) {
        Ok(())
    } else {
        Err("the playlists read back differently".into())
    }
}

struct Out {
    warnings: Warnings,
    /// The `TrackID` of each track, or `None` for one that is left out.
    ids: Vec<Option<usize>>,
}

type Pairs = Vec<(&'static str, String)>;

impl Out {
    fn element(&mut self, name: &'static str, pairs: Pairs) -> BytesStart<'static> {
        let mut element = BytesStart::new(name);
        for (key, value) in pairs {
            let allowed = |c: char| {
                matches!(c, '\t' | '\n' | '\r')
                    || (c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
            };
            let clean: String = value.chars().filter(|c| allowed(*c)).collect();
            if clean != value {
                self.warnings
                    .add(WarningKind::RemovedCharacters, clean.clone());
            }
            element.push_attribute((key, clean.as_str()));
        }
        element
    }

    fn library<W: Write>(
        &mut self,
        xml: &mut Writer<W>,
        exchange: &LibraryExchange,
        uris: &[(usize, String)],
    ) -> io::Result<()> {
        xml.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;
        let root = self.element("DJ_PLAYLISTS", vec![("Version", "1.0.0".into())]);
        xml.write_event(Event::Start(root))?;
        let product = vec![
            ("Name", "SLKTR".to_owned()),
            ("Version", env!("CARGO_PKG_VERSION").to_owned()),
            ("Company", String::new()),
        ];
        let product = self.element("PRODUCT", product);
        xml.write_event(Event::Empty(product))?;
        let collection = self.element("COLLECTION", vec![("Entries", uris.len().to_string())]);
        xml.write_event(Event::Start(collection))?;
        for (index, uri) in uris {
            let id = self.ids[*index].unwrap_or_default();
            self.track(xml, &exchange.tracks[*index], id, uri)?;
        }
        xml.write_event(Event::End(BytesEnd::new("COLLECTION")))?;
        xml.write_event(Event::Start(BytesStart::new("PLAYLISTS")))?;
        self.folder(xml, "ROOT", &exchange.playlists)?;
        xml.write_event(Event::End(BytesEnd::new("PLAYLISTS")))?;
        xml.write_event(Event::End(BytesEnd::new("DJ_PLAYLISTS")))?;
        xml.get_mut().write_all(b"\n")
    }

    fn track<W: Write>(
        &mut self,
        xml: &mut Writer<W>,
        track: &ExchangeTrack,
        id: usize,
        uri: &str,
    ) -> io::Result<()> {
        let mut pairs: Pairs = vec![
            ("TrackID", id.to_string()),
            ("Name", label(track)),
            ("Artist", track.artist.clone().unwrap_or_default()),
        ];
        let mut add = |name, value: Option<String>| pairs.extend(value.map(|value| (name, value)));
        add("Album", track.album.clone());
        add("Genre", track.genre.clone());
        add("Kind", file_kind(&track.path));
        add(
            "TotalTime",
            track.duration.map(|seconds| format!("{seconds:.0}")),
        );
        add("AverageBpm", track.bpm.map(|bpm| format!("{bpm:.2}")));
        add("Comments", track.comments.clone());
        add(
            "Rating",
            track
                .rating
                .map(|stars| (u32::from(stars.min(5)) * 51).to_string()),
        );
        add("Location", Some(uri.to_owned()));
        add("Tonality", track.key.map(MusicalKey::standard));
        add(
            "Colour",
            track
                .color
                .map(|color| format!("0x{:06X}", color & 0xFF_FFFF)),
        );

        let rounded = |bpm: f64| ((bpm * 100.0).round() / 100.0 - bpm).abs() > 0.0005;
        if track.bpm.is_some_and(rounded) || track.tempo.iter().any(|marker| rounded(marker.bpm)) {
            self.warnings.add(WarningKind::RoundedTempo, label(track));
        }
        let element = self.element("TRACK", pairs);
        if track.tempo.is_empty() && track.cues.is_empty() && track.loops.is_empty() {
            return xml.write_event(Event::Empty(element));
        }
        xml.write_event(Event::Start(element))?;
        for marker in &track.tempo {
            let pairs = vec![
                ("Inizio", format!("{:.3}", marker.start)),
                ("Bpm", format!("{:.2}", marker.bpm)),
                ("Metro", format!("{}/4", marker.beats_per_bar)),
                ("Battito", marker.beat_in_bar.to_string()),
            ];
            let element = self.element("TEMPO", pairs);
            xml.write_event(Event::Empty(element))?;
        }
        for pairs in self.marks(track) {
            let element = self.element("POSITION_MARK", pairs);
            xml.write_event(Event::Empty(element))?;
        }
        xml.write_event(Event::End(BytesEnd::new("TRACK")))
    }

    /// Rekordbox keeps hot cues and hot loops in the same eight slots.
    fn marks(&mut self, track: &ExchangeTrack) -> Vec<Pairs> {
        let mut used: HashSet<u8> = HashSet::new();
        let mut marks = Vec::new();
        let mark = |kind: u8,
                    start: f64,
                    end: Option<f64>,
                    slot: Option<u8>,
                    name: &Option<String>,
                    color: Option<u32>| {
            let mut pairs: Pairs = vec![
                ("Name", name.clone().unwrap_or_default()),
                ("Type", kind.to_string()),
                ("Start", format!("{start:.3}")),
            ];
            if let Some(end) = end {
                pairs.push(("End", format!("{end:.3}")));
            }
            let slot = slot.map_or("-1".to_owned(), |slot| slot.to_string());
            pairs.push(("Num", slot));
            if let Some(color) = color {
                for (name, shift) in [("Red", 16), ("Green", 8), ("Blue", 0)] {
                    pairs.push((name, ((color >> shift) & 0xFF).to_string()));
                }
            }
            pairs
        };
        for cue in &track.cues {
            let slot = cue
                .slot
                .filter(|slot| *slot < REKORDBOX_SLOTS && used.insert(*slot));
            if slot != cue.slot {
                self.warnings.add(WarningKind::MovedToMemory, label(track));
            }
            let kind = match cue.kind {
                CueKind::Cue => 0,
                CueKind::FadeIn => 1,
                CueKind::FadeOut => 2,
                CueKind::Load => 3,
            };
            marks.push(mark(kind, cue.position, None, slot, &cue.label, cue.color));
        }
        // Loops that can stay come first, so that a moved one does not take their slot.
        let mut slots: Vec<Option<u8>> = track
            .loops
            .iter()
            .map(|saved| {
                saved
                    .slot
                    .filter(|slot| *slot < REKORDBOX_SLOTS && used.insert(*slot))
            })
            .collect();
        for (saved, slot) in track.loops.iter().zip(&mut slots) {
            if saved.slot.is_some() && slot.is_none() {
                *slot = (0..REKORDBOX_SLOTS).find(|free| used.insert(*free));
                let kind = if slot.is_some() {
                    WarningKind::MovedSlot
                } else {
                    WarningKind::MovedToMemory
                };
                self.warnings.add(kind, label(track));
            }
            // Rounding must not close a very short loop.
            let end = saved.end.max(saved.start + 0.001);
            marks.push(mark(
                4,
                saved.start,
                Some(end),
                *slot,
                &saved.label,
                saved.color,
            ));
        }
        marks
    }

    fn folder<W: Write>(
        &mut self,
        xml: &mut Writer<W>,
        name: &str,
        children: &[ExchangePlaylist],
    ) -> io::Result<()> {
        let pairs = vec![
            ("Type", "0".to_owned()),
            ("Name", name.to_owned()),
            ("Count", children.len().to_string()),
        ];
        let element = self.element("NODE", pairs);
        xml.write_event(Event::Start(element))?;
        for playlist in children {
            self.playlist(xml, playlist)?;
        }
        xml.write_event(Event::End(BytesEnd::new("NODE")))
    }

    fn playlist<W: Write>(
        &mut self,
        xml: &mut Writer<W>,
        playlist: &ExchangePlaylist,
    ) -> io::Result<()> {
        if playlist.is_folder {
            return self.folder(xml, &playlist.name, &playlist.children);
        }
        let ids: Vec<usize> = playlist
            .tracks
            .iter()
            .filter_map(|&index| self.ids.get(index).copied().flatten())
            .collect();
        let pairs = vec![
            ("Name", playlist.name.clone()),
            ("Type", "1".to_owned()),
            ("KeyType", "0".to_owned()),
            ("Entries", ids.len().to_string()),
        ];
        let element = self.element("NODE", pairs);
        xml.write_event(Event::Start(element))?;
        for id in ids {
            let element = self.element("TRACK", vec![("Key", id.to_string())]);
            xml.write_event(Event::Empty(element))?;
        }
        xml.write_event(Event::End(BytesEnd::new("NODE")))
    }
}

/// The names that Rekordbox itself uses.
fn file_kind(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    let extension = text.rsplit_once('.')?.1.to_ascii_uppercase();
    match extension.as_str() {
        "MP3" | "WAV" | "AIFF" | "FLAC" | "M4A" => Some(format!("{extension} File")),
        "AIF" => Some("AIFF File".into()),
        _ => None,
    }
}
