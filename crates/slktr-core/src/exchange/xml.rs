//! What the XML formats, Rekordbox and Traktor, do alike.

use super::model::{ExchangePlaylist, ExchangeTrack, LibraryExchange, file_title};
use super::warning::{WarningKind, Warnings};
use quick_xml::XmlVersion;
use quick_xml::events::BytesStart;
use std::collections::HashSet;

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
