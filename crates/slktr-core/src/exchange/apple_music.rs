//! The library file of Apple Music and iTunes: `Library.xml`, `iTunes Library.xml` or
//! `iTunes Music Library.xml`. Read only.
//!
//! It is a property list: dictionaries of keys and values inside each other. The program writes it
//! on request or beside its own library. There are no cues, keys or grids in it.

use super::location::{LocationError, parse_location};
use super::model::{
    ExchangeFormat, ExchangePlaylist, ExchangeTrack, FlatPlaylist, LibraryExchange, nest,
};
use super::warning::WarningKind;
use super::xml::{Document, Text};
use super::{check_unchanged, source_info};
use crate::track_meta::is_valid_bpm;
use quick_xml::events::Event;
use std::collections::HashMap;
use std::path::Path;

const MAX_FILE: u64 = 1_000_000_000;
const MAX_TRACKS: usize = if cfg!(test) { 1_000 } else { 1_000_000 };
const MAX_PLAYLISTS: usize = 200_000;
const MAX_ENTRIES: usize = 10_000_000;
const MAX_DEPTH: usize = 64;
/// What is read of a track.
const FIELDS: [&str; 20] = [
    "Track ID",
    "Persistent ID",
    "Name",
    "Artist",
    "Album",
    "Genre",
    "Comments",
    "Total Time",
    "BPM",
    "Rating",
    "Rating Computed",
    "Location",
    "Track Type",
    "Kind",
    "Protected",
    "Apple Music",
    "Grouping",
    "Composer",
    "Year",
    "Track Number",
];
/// The ones that SLKTR has no field for.
const NO_FIELD: [&str; 4] = ["Grouping", "Composer", "Year", "Track Number"];

/// Reads a library file. Missing files stay in it. This does not look for the files.
///
/// Damaged XML is an error. A bad value only adds a warning.
pub fn read(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<LibraryExchange, String> {
    let mut exchange = LibraryExchange::new(ExchangeFormat::AppleMusic, "Apple Music Library");
    exchange.source = source_info(ExchangeFormat::AppleMusic, path);
    let mut state = State {
        exchange,
        stack: Vec::new(),
        text: Text::default(),
        ids: HashMap::new(),
        playlists: Vec::new(),
        entries: 0,
        seen: 0,
        seen_tracks: false,
        seen_playlists: false,
    };
    let document = Document {
        program: "Apple Music",
        max_file: MAX_FILE,
        // Every property list has one. It names Apple's definition, which nobody needs.
        allow_doctype: true,
        cancelled,
    };
    document.walk(path, |event, depth| state.event(event, depth))?;
    if !state.seen_tracks {
        return Err("This file is not an Apple Music or iTunes library.".into());
    }
    let seen_playlists = state.seen_playlists;
    let mut exchange = state.finish();
    if !seen_playlists {
        exchange.warnings.add(WarningKind::MissingPart, "Playlists");
    }
    exchange.source.vendor = Some("Apple Music or iTunes".into());
    exchange.complete = !exchange.warnings.say_incomplete();
    check_unchanged(&exchange)?;
    Ok(exchange)
}

/// A dictionary or list that is still open, with what it stands for.
enum Frame {
    Library,
    Tracks,
    Track(HashMap<&'static str, String>),
    Playlists,
    Playlist(Box<List>),
    Items,
    Item,
    /// Nothing in here is used.
    Other,
}

#[derive(Default)]
struct List {
    name: Option<String>,
    id: Option<String>,
    parent: Option<String>,
    folder: bool,
    smart: bool,
    /// One of the program's own views, such as all music.
    built_in: bool,
    items: Vec<u64>,
    damaged: usize,
}

struct State {
    exchange: LibraryExchange,
    /// Each open container with the key that was read last in it.
    stack: Vec<(Frame, Option<String>)>,
    text: Text,
    /// Places in the exchange. `None` for a track that was skipped and counted.
    ids: HashMap<u64, Option<usize>>,
    playlists: Vec<List>,
    entries: usize,
    /// Tracks, also those that were skipped.
    seen: usize,
    seen_tracks: bool,
    seen_playlists: bool,
}

impl State {
    fn event(&mut self, event: &Event<'_>, depth: usize) -> Result<(), String> {
        match event {
            Event::Start(element) => {
                let name = element.name();
                let name = name.as_ref();
                if depth == 1 {
                    return if name == "plist" {
                        Ok(())
                    } else {
                        Err("This file is not an Apple Music or iTunes library.".into())
                    };
                }
                self.text.take();
                if matches!(name, "dict" | "array") {
                    if self.stack.len() >= MAX_DEPTH {
                        return Err("The Apple Music file has too many levels.".into());
                    }
                    let frame = self.open(name == "dict");
                    self.stack.push((frame, None));
                }
                Ok(())
            }
            Event::End(element) => {
                let name = element.name();
                match name.as_ref() {
                    "dict" | "array" => {
                        if let Some((frame, _)) = self.stack.pop() {
                            self.close(frame)?;
                        }
                    }
                    "key" => {
                        let key = self.text.take();
                        if let Some((_, last)) = self.stack.last_mut() {
                            *last = Some(key);
                        }
                    }
                    "true" => self.value("true".into())?,
                    "false" => self.value("false".into())?,
                    "string" | "integer" | "real" | "date" => {
                        let value = self.text.take();
                        self.value(value)?;
                    }
                    // Rules of smart playlists, which only Apple can read.
                    "data" => self.value(String::new())?,
                    "plist" => {}
                    other => self
                        .exchange
                        .warnings
                        .add(WarningKind::DamagedRecord, other),
                }
                Ok(())
            }
            piece => {
                let unused = matches!(self.stack.last(), None | Some((Frame::Other, _)));
                if unused { Ok(()) } else { self.text.add(piece) }
            }
        }
    }

    /// What a new container is, going by the one around it and the key before it.
    fn open(&mut self, dictionary: bool) -> Frame {
        let Some((around, key)) = self.stack.last_mut() else {
            return if dictionary {
                Frame::Library
            } else {
                Frame::Other
            };
        };
        let key = key.take();
        match (around, key.as_deref(), dictionary) {
            (Frame::Library, Some("Tracks"), true) => {
                self.seen_tracks = true;
                Frame::Tracks
            }
            (Frame::Library, Some("Playlists"), false) => {
                self.seen_playlists = true;
                Frame::Playlists
            }
            (Frame::Tracks, _, true) => Frame::Track(HashMap::new()),
            (Frame::Playlists, _, true) => Frame::Playlist(Box::default()),
            (Frame::Playlist(_), Some("Playlist Items"), false) => Frame::Items,
            (Frame::Items, _, true) => Frame::Item,
            _ => Frame::Other,
        }
    }

    fn value(&mut self, value: String) -> Result<(), String> {
        let length = self.stack.len();
        let Some((frame, key)) = self.stack.last_mut() else {
            return Ok(());
        };
        let key = key.take();
        let key = key.as_deref().unwrap_or_default();
        let yes = value == "true";
        match frame {
            Frame::Library if key == "Application Version" => {
                self.exchange.source.vendor_version = Some(value);
            }
            Frame::Track(fields) => {
                if let Some(field) = FIELDS.into_iter().find(|field| *field == key) {
                    fields.insert(field, value);
                }
            }
            Frame::Playlist(list) => match key {
                "Name" => list.name = Some(value),
                "Playlist Persistent ID" => list.id = Some(value),
                "Parent Persistent ID" => list.parent = Some(value),
                "Folder" => list.folder = yes,
                "Master" => list.built_in |= yes,
                "Distinguished Kind" => list.built_in = true,
                "Smart Info" | "Smart Criteria" => list.smart = true,
                _ => {}
            },
            Frame::Item if key == "Track ID" => {
                self.entries += 1;
                if self.entries > MAX_ENTRIES {
                    return Err("The Apple Music playlists have too many entries.".into());
                }
                // Items lie in a list, which lies in a playlist.
                if let Some((Frame::Playlist(list), _)) =
                    length.checked_sub(3).and_then(|at| self.stack.get_mut(at))
                {
                    match value.trim().parse() {
                        Ok(id) => list.items.push(id),
                        Err(_) => list.damaged += 1,
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn close(&mut self, frame: Frame) -> Result<(), String> {
        match frame {
            Frame::Track(fields) => {
                self.seen += 1;
                if self.seen > MAX_TRACKS {
                    return Err("The Apple Music library has too many tracks.".into());
                }
                let id = fields.get("Track ID").and_then(|id| id.trim().parse().ok());
                let place = self.track(fields);
                let warnings = &mut self.exchange.warnings;
                match id {
                    Some(id) if self.ids.contains_key(&id) => {
                        warnings.add(WarningKind::RepeatedTrackId, u64::to_string(&id));
                    }
                    Some(id) => {
                        self.ids.insert(id, place);
                    }
                    None => warnings.add(WarningKind::MissingTrackId, ""),
                }
            }
            Frame::Playlist(list) => {
                if self.playlists.len() >= MAX_PLAYLISTS {
                    return Err("The Apple Music library has too many playlists.".into());
                }
                self.playlists.push(*list);
            }
            _ => {}
        }
        Ok(())
    }

    /// Adds a track, or counts why it was skipped.
    fn track(&mut self, mut fields: HashMap<&'static str, String>) -> Option<usize> {
        let warnings = &mut self.exchange.warnings;
        let mut text = |name: &str| {
            fields
                .remove(name)
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
        };
        let title = text("Name");
        let shown = title.clone().unwrap_or_default();
        let location = text("Location");
        let yes = |value: Option<String>| value.as_deref() == Some("true");
        let kind = text("Kind").unwrap_or_default();
        let rented = yes(text("Apple Music"));
        // "Protected AAC audio file" is in the language of the program, `.m4p` is not.
        let locked = yes(text("Protected"))
            || kind.contains("Protected")
            || location.as_ref().is_some_and(|location| {
                location
                    .get(location.len().saturating_sub(4)..)
                    .is_some_and(|end| end.eq_ignore_ascii_case(".m4p"))
            });
        let online = matches!(text("Track Type").as_deref(), Some("URL" | "Remote"));
        let skipped = match &location {
            _ if locked => Some(WarningKind::ProtectedFile),
            None if online || rented => Some(WarningKind::Stream),
            Some(_) if rented => Some(WarningKind::ProtectedFile),
            None => Some(WarningKind::UnsupportedLocation),
            Some(_) => None,
        };
        if let Some(kind) = skipped {
            warnings.add(kind, shown);
            return None;
        }
        let path = match parse_location(&location.unwrap_or_default()) {
            Ok(path) => path,
            Err(LocationError::Stream) => {
                warnings.add(WarningKind::Stream, shown);
                return None;
            }
            Err(LocationError::Unsupported) => {
                warnings.add(WarningKind::UnsupportedLocation, shown);
                return None;
            }
        };
        let mut track = ExchangeTrack {
            external_id: text("Persistent ID").or_else(|| text("Track ID")),
            path,
            title,
            artist: text("Artist"),
            album: text("Album"),
            genre: text("Genre"),
            comments: text("Comments"),
            duration: text("Total Time")
                .and_then(|time| time.parse::<f64>().ok())
                .filter(|time| time.is_finite() && *time > 0.0)
                .map(|milliseconds| milliseconds / 1000.0),
            ..ExchangeTrack::default()
        };
        if let Some(bpm) = text("BPM") {
            match bpm.parse::<f64>() {
                Ok(0.0) => {}
                Ok(bpm) if is_valid_bpm(bpm) => track.bpm = Some(bpm),
                _ => warnings.add(WarningKind::InvalidBpm, bpm),
            }
        }
        // A computed rating is that of the album. Nobody gave it to this track.
        let computed = yes(text("Rating Computed"));
        if let Some(rating) = text("Rating").filter(|_| !computed) {
            match rating.parse::<u8>() {
                Ok(0) => {}
                Ok(stars @ (20 | 40 | 60 | 80 | 100)) => track.rating = Some(stars / 20),
                _ => warnings.add(WarningKind::InvalidRating, rating),
            }
        }
        for name in NO_FIELD {
            if text(name).is_some() {
                warnings.add(WarningKind::UnsupportedField, name);
            }
        }
        self.exchange.tracks.push(track);
        Some(self.exchange.tracks.len() - 1)
    }

    fn finish(self) -> LibraryExchange {
        let mut exchange = self.exchange;
        let warnings = &mut exchange.warnings;
        let mut numbers: HashMap<String, usize> = HashMap::new();
        for (number, list) in self.playlists.iter().enumerate() {
            if let Some(id) = &list.id
                && numbers.insert(id.clone(), number).is_some()
            {
                warnings.add(
                    WarningKind::DamagedRecord,
                    list.name.clone().unwrap_or_default(),
                );
            }
        }
        let count = self.playlists.len();
        let mut flat = Vec::new();
        for (number, list) in self.playlists.into_iter().enumerate() {
            let name = list.name.unwrap_or_else(|| "Untitled".into());
            if list.built_in {
                continue;
            }
            if list.smart && !list.folder {
                warnings.add(WarningKind::SmartCrate, name);
                continue;
            }
            let mut playlist = ExchangePlaylist::new(name);
            playlist.is_folder = list.folder;
            // A folder repeats everything that is in its playlists.
            if !list.folder {
                for id in list.items {
                    match self.ids.get(&id) {
                        Some(Some(place)) => playlist.tracks.push(*place),
                        Some(None) => {}
                        None => {
                            warnings.add(WarningKind::UnknownPlaylistTrack, playlist.name.clone());
                        }
                    }
                }
                warnings.add_many(
                    WarningKind::DamagedRecord,
                    list.damaged,
                    playlist.name.clone(),
                );
            }
            flat.push(FlatPlaylist {
                id: number,
                // A number that no playlist has stands for a missing folder.
                parent: list
                    .parent
                    .map(|parent| numbers.get(&parent).copied().unwrap_or(count)),
                playlist,
            });
        }
        let (playlists, lost) = nest(flat);
        for name in lost {
            warnings.add(WarningKind::DamagedRecord, name);
        }
        exchange.playlists = playlists;
        exchange
    }
}
