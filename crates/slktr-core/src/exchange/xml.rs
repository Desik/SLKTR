//! What the XML formats do alike.

use super::file::TagLimit;
use super::model::{ExchangePlaylist, ExchangeTrack, LibraryExchange, file_title};
use super::warning::{WarningKind, Warnings};
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use std::collections::HashSet;
use std::fs::File;
use std::path::Path;

/// What a reader needs to know to walk through a file.
pub(super) struct Document<'a> {
    /// The program, for messages.
    pub program: &'a str,
    pub max_file: u64,
    /// Whether a `DOCTYPE` may stand at the start. Only one that names a public definition, which
    /// is never fetched. Definitions inside the file are always refused.
    pub allow_doctype: bool,
    pub cancelled: &'a dyn Fn() -> bool,
}

const MAX_ELEMENT: usize = 8 * 1024 * 1024;
/// More than this between two tags is no text that anyone wrote.
const MAX_TEXT: usize = 1024 * 1024;

impl Document<'_> {
    /// Gives `each` every start tag, end tag and piece of text, with the depth of its element from
    /// 1. An empty element gives a start and an end. Damaged or unfinished XML is an error.
    pub(super) fn walk(
        &self,
        path: &Path,
        mut each: impl FnMut(&Event<'_>, usize) -> Result<(), String>,
    ) -> Result<(), String> {
        let program = self.program;
        let open = |error: std::io::Error| format!("Could not open the {program} file: {error}");
        let file = File::open(path).map_err(open)?;
        let size = file.metadata().map_err(open)?.len();
        if size > self.max_file {
            return Err(format!(
                "Could not open the {program} file: it is too large."
            ));
        }
        // It can still grow while it is read.
        let file = std::io::Read::take(file, self.max_file);
        let mut reader = Reader::from_reader(TagLimit::new(file, MAX_ELEMENT));
        reader.config_mut().expand_empty_elements = true;
        let mut buffer = Vec::new();
        let (mut depth, mut roots, mut count) = (0usize, 0usize, 0usize);
        loop {
            count += 1;
            if count % 1024 == 1 && (self.cancelled)() {
                return Err(super::sqlite::CANCELLED.into());
            }
            buffer.clear();
            let event = reader.read_event_into(&mut buffer);
            let at = reader.buffer_position();
            let malformed = |error: &dyn std::fmt::Display| {
                format!("Malformed {program} file at byte {at}: {error}")
            };
            let event = event.map_err(|error| malformed(&error))?;
            match &event {
                Event::Start(_) => {
                    depth += 1;
                    roots += usize::from(depth == 1);
                    if roots > 1 {
                        return Err(malformed(&"there is something after the end"));
                    }
                    each(&event, depth)?;
                }
                Event::End(_) => {
                    each(&event, depth)?;
                    depth = depth.saturating_sub(1);
                }
                Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) if depth > 0 => {
                    each(&event, depth)?;
                }
                Event::DocType(text) => {
                    let inside = text.xml10_content().contains('[');
                    if !self.allow_doctype || inside || roots > 0 {
                        return Err(malformed(
                            &"it contains its own definitions, which are not allowed",
                        ));
                    }
                }
                Event::Eof if depth > 0 || roots == 0 => {
                    return Err(malformed(&"the file ends too early"));
                }
                Event::Eof => return Ok(()),
                _ => {}
            }
        }
    }
}

/// The text of one element, which arrives in pieces.
#[derive(Default)]
pub(super) struct Text(String);

impl Text {
    /// Adds a piece. An entity that XML itself does not know is an error, because only a
    /// definition from elsewhere could explain it.
    pub(super) fn add(&mut self, event: &Event<'_>) -> Result<(), String> {
        match event {
            Event::Text(text) => self.0.push_str(&text.xml10_content()),
            Event::CData(text) => self.0.push_str(&text.xml10_content()),
            Event::GeneralRef(name) => match name.resolve_char_ref() {
                Ok(Some(character)) => self.0.push(character),
                Ok(None) => {
                    let name = name.xml10_content();
                    self.0.push_str(
                        resolve_predefined_entity(&name)
                            .ok_or_else(|| format!("The file uses the unknown entity {name}."))?,
                    );
                }
                Err(error) => return Err(format!("The file has a damaged character: {error}")),
            },
            _ => {}
        }
        if self.0.len() > MAX_TEXT {
            return Err("The file has a text that is too long.".into());
        }
        Ok(())
    }

    pub(super) fn take(&mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

pub(super) struct Attributes(Vec<(String, String)>);

impl Attributes {
    pub(super) fn read(element: &BytesStart<'_>, warnings: &mut Warnings) -> Self {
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

    /// The value as it is. Names of files and folders can begin or end with a space.
    pub(super) fn raw(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The trimmed value, unless it is empty.
    pub(super) fn text(&self, name: &str) -> Option<&str> {
        self.raw(name)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub(super) fn owned(&self, name: &str) -> Option<String> {
        self.text(name).map(str::to_owned)
    }

    pub(super) fn number(&self, name: &str) -> Option<f64> {
        self.text(name)?
            .parse()
            .ok()
            .filter(|n: &f64| n.is_finite())
    }

    /// A time from the start of the track, which is never negative.
    pub(super) fn time(&self, name: &str) -> Option<f64> {
        self.number(name).filter(|time| *time >= 0.0)
    }
}

pub(super) type Pairs = Vec<(&'static str, String)>;

/// Whether XML can hold this character.
pub(super) fn allowed(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
}

/// An element with its attributes. Characters that XML cannot hold are removed and counted.
pub(super) fn element(
    name: &'static str,
    pairs: Pairs,
    warnings: &mut Warnings,
) -> BytesStart<'static> {
    let mut element = BytesStart::new(name);
    for (key, value) in pairs {
        let clean: String = value.chars().filter(|c| allowed(*c)).collect();
        if clean != value {
            warnings.add(WarningKind::RemovedCharacters, clean.clone());
        }
        element.push_attribute((key, clean.as_str()));
    }
    element
}

/// The name of a track in a warning.
pub(super) fn label(track: &ExchangeTrack) -> String {
    track
        .title
        .clone()
        .unwrap_or_else(|| file_title(&track.path, "Track"))
}

/// Hot cue slots for a program that keeps cues and loops in the same `count` slots. Returns one
/// entry for each cue and one for each loop. A cue that does not fit becomes a memory cue.
pub(super) fn shared_slots(
    track: &ExchangeTrack,
    count: u8,
    warnings: &mut Warnings,
) -> (Vec<Option<u8>>, Vec<Option<u8>>) {
    let mut used: HashSet<u8> = HashSet::new();
    let cues = track
        .cues
        .iter()
        .map(|cue| {
            let slot = cue.slot.filter(|slot| *slot < count && used.insert(*slot));
            if slot != cue.slot {
                warnings.add(WarningKind::MovedToMemory, label(track));
            }
            slot
        })
        .collect();
    // Loops that can stay come first, so that a moved one does not take their slot.
    let mut loops: Vec<Option<u8>> = track
        .loops
        .iter()
        .map(|saved| {
            saved
                .slot
                .filter(|slot| *slot < count && used.insert(*slot))
        })
        .collect();
    for (saved, slot) in track.loops.iter().zip(&mut loops) {
        if saved.slot.is_some() && slot.is_none() {
            *slot = (0..count).find(|free| used.insert(*free));
            let kind = if slot.is_some() {
                WarningKind::MovedSlot
            } else {
                WarningKind::MovedToMemory
            };
            warnings.add(kind, label(track));
        }
    }
    (cues, loops)
}

/// Whether the playlists of a file read back are those of the exchange. `positions` says where
/// each track of the exchange is in the file, or `None` for one that was left out.
pub(super) fn same_playlists(
    back: &LibraryExchange,
    exchange: &LibraryExchange,
    positions: &[Option<usize>],
) -> bool {
    let shape = |(depth, playlist): (usize, &ExchangePlaylist)| (depth, playlist.tracks.clone());
    let expected = exchange.walk_playlists().into_iter().map(|(depth, list)| {
        let tracks: Vec<usize> = list
            .tracks
            .iter()
            .filter_map(|&index| positions.get(index).copied().flatten())
            .collect();
        (depth, tracks)
    });
    back.walk_playlists().into_iter().map(shape).eq(expected)
}
