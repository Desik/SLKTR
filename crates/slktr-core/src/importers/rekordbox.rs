//! Rekordbox XML importer.
//!
//! Reads a Rekordbox `rekordbox.xml` export with `quick-xml`: the `COLLECTION` tracks (BPM, key,
//! duration, tempo markers, memory/hot cues) and the nested `<PLAYLISTS>` tree. Locations are
//! percent-encoded `file:` URIs and are decoded without a URL crate.
//!
//! Parsing performs filesystem checks (`is_file`, fingerprints) and must stay on the import
//! worker. Malformed XML is a hard error; individual bad tracks or cues only add warnings.

use crate::track_meta::{
    AnalysisSource, BeatGrid, FileFingerprint, HotCue, ImportSource, ImportedCrate,
    ImportedPlaylist, ImportedTrack, MusicalKey, TrackAnalysis, is_valid_bpm,
};
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// One `<TEMPO>` marker: the beat position, its BPM and the meter (beats per bar).
struct TempoMarker {
    inizio: f64,
    bpm: f64,
    metro: u8,
}

/// A `COLLECTION` element while its child markers are still being read.
struct TrackBuilder {
    id: String,
    track: ImportedTrack,
    tempos: Vec<TempoMarker>,
    cues: Vec<HotCue>,
}

/// Parses a Rekordbox XML export.
///
/// The returned crate is named after the file stem (or `Rekordbox`), has
/// [`ImportSource::Rekordbox`] and stores the XML path as its origin. Collection tracks keep
/// their `TrackID` for playlist references; unknown keys and broken locations are reported in
/// `warnings` instead of failing the import.
pub fn parse_rekordbox_xml(path: &Path) -> Result<ImportedCrate, String> {
    let mut reader = Reader::from_file(path)
        .map_err(|error| format!("Could not open Rekordbox XML: {error}"))?;

    let crate_name = path
        .file_stem()
        .and_then(OsStr::to_str)
        .filter(|stem| !stem.is_empty())
        .map_or_else(|| "Rekordbox".to_owned(), str::to_owned);

    let mut collection: HashMap<String, ImportedTrack> = HashMap::new();
    let mut playlists: Vec<ImportedPlaylist> = Vec::new();
    let mut playlist_stack: Vec<ImportedPlaylist> = Vec::new();
    let mut current_track: Option<TrackBuilder> = None;
    let mut in_collection = false;
    let mut in_playlists = false;

    let mut warnings: Vec<String> = Vec::new();
    let mut skipped_locations = 0usize;
    let mut skipped_ids = 0usize;
    let mut skipped_references = 0usize;
    let mut skipped_cues = 0usize;
    let mut skipped_tempos = 0usize;
    let mut variable_grids = 0usize;

    let mut buffer = Vec::new();
    loop {
        let event = reader.read_event_into(&mut buffer).map_err(|error| {
            format!(
                "Malformed Rekordbox XML at byte {}: {error}",
                reader.buffer_position()
            )
        })?;

        match &event {
            Event::Start(element) => {
                let qualified = element.name();
                let name: &str = qualified.as_ref();
                match name {
                    "COLLECTION" => in_collection = true,
                    "PLAYLISTS" => in_playlists = true,
                    "TRACK" if in_collection => {
                        current_track =
                            start_track(element, &mut skipped_locations, &mut skipped_ids);
                    }
                    "TRACK" if in_playlists => {
                        add_playlist_reference(
                            element,
                            &collection,
                            &mut playlist_stack,
                            &mut skipped_references,
                        );
                    }
                    "NODE" if in_playlists => {
                        playlist_stack.push(start_playlist(element));
                    }
                    "TEMPO" => {
                        if let Some(builder) = current_track.as_mut() {
                            read_tempo(element, builder, &mut skipped_tempos);
                        }
                    }
                    "POSITION_MARK" => {
                        if let Some(builder) = current_track.as_mut() {
                            read_position_mark(element, builder, &mut skipped_cues);
                        }
                    }
                    _ => {}
                }
            }
            Event::Empty(element) => {
                let qualified = element.name();
                let name: &str = qualified.as_ref();
                match name {
                    "TRACK" if in_collection => {
                        if let Some(builder) =
                            start_track(element, &mut skipped_locations, &mut skipped_ids)
                        {
                            finish_track(builder, &mut collection, &mut variable_grids);
                        }
                    }
                    "TRACK" if in_playlists => {
                        add_playlist_reference(
                            element,
                            &collection,
                            &mut playlist_stack,
                            &mut skipped_references,
                        );
                    }
                    "NODE" if in_playlists => {
                        let node = start_playlist(element);
                        attach_playlist(node, &mut playlist_stack, &mut playlists);
                    }
                    "TEMPO" => {
                        if let Some(builder) = current_track.as_mut() {
                            read_tempo(element, builder, &mut skipped_tempos);
                        }
                    }
                    "POSITION_MARK" => {
                        if let Some(builder) = current_track.as_mut() {
                            read_position_mark(element, builder, &mut skipped_cues);
                        }
                    }
                    _ => {}
                }
            }
            Event::End(element) => {
                let qualified = element.name();
                let name: &str = qualified.as_ref();
                match name {
                    "TRACK" => {
                        if let Some(builder) = current_track.take() {
                            finish_track(builder, &mut collection, &mut variable_grids);
                        }
                    }
                    "NODE" if in_playlists => {
                        if let Some(node) = playlist_stack.pop() {
                            attach_playlist(node, &mut playlist_stack, &mut playlists);
                        }
                    }
                    "COLLECTION" => in_collection = false,
                    "PLAYLISTS" => in_playlists = false,
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buffer.clear();
    }

    if skipped_locations > 0 {
        warnings.push(format!(
            "Skipped {skipped_locations} track(s) with an unsupported Location."
        ));
    }
    if skipped_ids > 0 {
        warnings.push(format!("Skipped {skipped_ids} track(s) without a TrackID."));
    }
    if skipped_references > 0 {
        warnings.push(format!(
            "Skipped {skipped_references} playlist entry(ies) with unknown track IDs."
        ));
    }
    if skipped_cues > 0 {
        warnings.push(format!(
            "Skipped {skipped_cues} hot cue(s) with invalid start times."
        ));
    }
    if skipped_tempos > 0 {
        warnings.push(format!("Skipped {skipped_tempos} invalid tempo marker(s)."));
    }
    if variable_grids > 0 {
        warnings.push(format!(
            "Imported {variable_grids} variable-tempo beat grid(s); review tempo changes."
        ));
    }

    Ok(ImportedCrate {
        name: crate_name,
        source: ImportSource::Rekordbox,
        origin: Some(path.to_path_buf()),
        playlists: unwrap_root_folder(playlists),
        warnings,
    })
}

fn start_playlist(element: &BytesStart<'_>) -> ImportedPlaylist {
    let name = attribute(element, b"Name")
        .filter(|name| !name.trim().is_empty())
        .map_or_else(|| "Untitled".to_owned(), |name| name.trim().to_owned());
    ImportedPlaylist::new(name)
}

fn attach_playlist(
    node: ImportedPlaylist,
    stack: &mut [ImportedPlaylist],
    playlists: &mut Vec<ImportedPlaylist>,
) {
    match stack.last_mut() {
        Some(parent) => parent.children.push(node),
        None => playlists.push(node),
    }
}

/// Rekordbox wraps every exported playlist in one folder called `ROOT`. Show its children as the
/// crate's top-level playlists instead of an extra level; keep it when it is empty or has tracks.
fn unwrap_root_folder(playlists: Vec<ImportedPlaylist>) -> Vec<ImportedPlaylist> {
    if playlists.len() == 1 {
        let only = &playlists[0];
        if only.name.eq_ignore_ascii_case("ROOT")
            && only.tracks.is_empty()
            && !only.children.is_empty()
        {
            return only.children.clone();
        }
    }
    playlists
}

fn start_track(
    element: &BytesStart<'_>,
    skipped_locations: &mut usize,
    skipped_ids: &mut usize,
) -> Option<TrackBuilder> {
    let id = match attribute(element, b"TrackID").filter(|id| !id.trim().is_empty()) {
        Some(id) => id.trim().to_owned(),
        None => {
            *skipped_ids += 1;
            return None;
        }
    };

    let path = match attribute(element, b"Location")
        .and_then(|location| rekordbox_location_to_path(&location))
    {
        Some(path) => path,
        None => {
            *skipped_locations += 1;
            return None;
        }
    };

    let mut track = ImportedTrack::new(path.clone());
    if let Some(title) = attribute(element, b"Name").filter(|title| !title.trim().is_empty()) {
        track.title = title.trim().to_owned();
    }
    if let Some(artist) = attribute(element, b"Artist") {
        track.artist = artist.trim().to_owned();
    }
    if let Some(duration) = attribute(element, b"TotalTime")
        .and_then(|seconds| seconds.trim().parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
    {
        track.duration = Some(duration);
    }

    let mut analysis = TrackAnalysis::default();
    if let Some(bpm) = attribute(element, b"AverageBpm")
        .or_else(|| attribute(element, b"Bpm"))
        .and_then(|bpm| bpm.trim().parse::<f64>().ok())
        .filter(|bpm| is_valid_bpm(*bpm))
    {
        analysis.set_bpm(bpm, 0.8);
    }
    if let Some(key) =
        attribute(element, b"Tonality").and_then(|tonality| MusicalKey::parse(&tonality))
    {
        analysis.set_key(key, 0.8);
    }

    track.missing = !path.is_file();
    if !track.missing {
        analysis.fingerprint = FileFingerprint::from_path(&path).unwrap_or_default();
    }
    analysis.source = AnalysisSource::Import;
    track.analysis = analysis;

    Some(TrackBuilder {
        id,
        track,
        tempos: Vec::new(),
        cues: Vec::new(),
    })
}

fn read_tempo(element: &BytesStart<'_>, builder: &mut TrackBuilder, skipped: &mut usize) {
    let inizio = attribute(element, b"Inizio")
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0);
    let bpm = attribute(element, b"Bpm")
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|bpm| is_valid_bpm(*bpm));
    let (Some(inizio), Some(bpm)) = (inizio, bpm) else {
        *skipped += 1;
        return;
    };
    let metro = attribute(element, b"Metro")
        .and_then(|value| value.trim().parse::<u8>().ok())
        .unwrap_or(4);
    builder.tempos.push(TempoMarker { inizio, bpm, metro });
}

fn read_position_mark(element: &BytesStart<'_>, builder: &mut TrackBuilder, skipped: &mut usize) {
    let Some(position) = attribute(element, b"Start")
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
    else {
        *skipped += 1;
        return;
    };

    let index = attribute(element, b"Num")
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .map_or_else(
            || builder.cues.len().min(u8::MAX as usize) as u8,
            |value| value.round().clamp(0.0, f64::from(u8::MAX)) as u8,
        );
    let label = attribute(element, b"Name")
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty());
    let color = match (
        attribute(element, b"Red").and_then(|value| value.trim().parse::<u8>().ok()),
        attribute(element, b"Green").and_then(|value| value.trim().parse::<u8>().ok()),
        attribute(element, b"Blue").and_then(|value| value.trim().parse::<u8>().ok()),
    ) {
        (Some(red), Some(green), Some(blue)) => {
            Some(u32::from(red) << 16 | u32::from(green) << 8 | u32::from(blue))
        }
        _ => None,
    };

    builder.cues.push(HotCue {
        index,
        position_seconds: position,
        label,
        color,
    });
}

fn add_playlist_reference(
    element: &BytesStart<'_>,
    collection: &HashMap<String, ImportedTrack>,
    playlist_stack: &mut [ImportedPlaylist],
    skipped: &mut usize,
) {
    let Some(key) = attribute(element, b"Key") else {
        *skipped += 1;
        return;
    };
    let Some(track) = collection.get(key.trim()) else {
        *skipped += 1;
        return;
    };
    match playlist_stack.last_mut() {
        Some(playlist) => playlist.tracks.push(track.clone()),
        None => *skipped += 1,
    }
}

fn finish_track(
    builder: TrackBuilder,
    collection: &mut HashMap<String, ImportedTrack>,
    variable_grids: &mut usize,
) {
    let TrackBuilder {
        id,
        mut track,
        tempos,
        cues,
    } = builder;

    if !cues.is_empty() {
        track.analysis.hot_cues = cues;
    }
    if let Some(outcome) = build_beat_grid(&tempos, track.duration) {
        track.analysis.downbeat_offset = outcome.offset;
        if track.analysis.bpm.is_none() {
            track.analysis.set_bpm(outcome.grid.bpm, 0.8);
        }
        track.analysis.beat_grid = Some(outcome.grid);
        if outcome.variable {
            *variable_grids += 1;
        }
    }

    collection.insert(id, track);
}

struct BeatGridOutcome {
    grid: BeatGrid,
    offset: f64,
    variable: bool,
}

/// Turns Rekordbox tempo markers into a beat grid.
///
/// One marker, or several markers with the same BPM, is a constant grid anchored at the first
/// marker. Changing BPMs produce explicit beat times up to the next marker (and the last marker
/// to the track duration when known), plus downbeats grouped by the first marker's `Metro`.
fn build_beat_grid(tempos: &[TempoMarker], duration: Option<f64>) -> Option<BeatGridOutcome> {
    let mut ordered: Vec<&TempoMarker> = tempos.iter().collect();
    ordered.sort_by(|left, right| {
        left.inizio
            .partial_cmp(&right.inizio)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let first = *ordered.first()?;

    let constant = ordered
        .iter()
        .all(|marker| (marker.bpm - first.bpm).abs() < 0.01);
    if constant {
        let grid = BeatGrid::constant(first.bpm, first.inizio)?;
        return Some(BeatGridOutcome {
            grid,
            offset: first.inizio,
            variable: false,
        });
    }

    let last_end = duration
        .filter(|seconds| seconds.is_finite() && *seconds > first.inizio)
        .unwrap_or(first.inizio + 600.0);
    let meter = if (1..=16).contains(&first.metro) {
        usize::from(first.metro)
    } else {
        4
    };

    let mut beats: Vec<f64> = Vec::new();
    for (index, marker) in ordered.iter().enumerate() {
        let start = marker.inizio;
        let end = ordered
            .get(index + 1)
            .map_or(last_end, |next| next.inizio.min(last_end).max(start));
        let interval = 60.0 / marker.bpm;
        if !(interval > 0.0 && interval.is_finite()) {
            continue;
        }

        let mut time = start;
        let mut guard = 0usize;
        while time < end - 1.0e-9 {
            if beats.last().is_none_or(|last| time - *last > 1.0e-9) {
                beats.push(time);
            }
            time += interval;
            guard += 1;
            if guard > 200_000 {
                break;
            }
        }
    }

    if beats.is_empty() {
        let grid = BeatGrid::constant(first.bpm, first.inizio)?;
        return Some(BeatGridOutcome {
            grid,
            offset: first.inizio,
            variable: false,
        });
    }

    let downbeats: Vec<f64> = beats.iter().step_by(meter).copied().collect();
    let bars = downbeats.clone();
    Some(BeatGridOutcome {
        grid: BeatGrid::variable(first.bpm, first.inizio, beats, downbeats, bars),
        offset: first.inizio,
        variable: true,
    })
}

fn attribute(element: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    element
        .attributes()
        .with_checks(false)
        .flatten()
        .find(|attribute| {
            let key: &str = attribute.key.as_ref();
            key.as_bytes() == name
        })
        .and_then(|attribute| attribute.normalized_value(XmlVersion::Implicit1_0).ok())
        .map(|value| value.into_owned())
}

// ── Location decoding ─────────────────────────────────────────────────────────────────────

/// Converts a Rekordbox `Location` value into a platform path.
///
/// Accepts `file://localhost/...`, `file:///...` and `file:/...` URIs, percent-decodes the path
/// (including UTF-8 sequences, `%20` and `%23`), keeps a literal `+` as `+`, and maps
/// `file://localhost/C:/Music/a%20b.flac` to `C:\Music\a b.flac` on Windows. Other schemes and
/// empty locations return `None`. Plain absolute paths are also accepted as a fallback.
pub fn rekordbox_location_to_path(location: &str) -> Option<PathBuf> {
    let location = location.trim();
    if location.is_empty() {
        return None;
    }

    let text = if location
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:"))
    {
        let rest = &location[5..];
        let (authority, path) = if let Some(rest) = rest.strip_prefix("//") {
            match rest.find('/') {
                Some(index) => (&rest[..index], &rest[index..]),
                None => (rest, ""),
            }
        } else {
            ("", rest)
        };
        if path.is_empty() {
            return None;
        }
        let decoded = percent_decode(path);
        if authority.is_empty() || authority.eq_ignore_ascii_case("localhost") {
            decoded
        } else if is_windows_drive(authority) {
            // Tolerate `file://C:/Music/...` as well as the canonical `file:///C:/...`.
            format!("{authority}{decoded}")
        } else {
            // SMB/UNC style: `file://server/share/x.flac` -> `\\server\share\x.flac` on Windows.
            format!("//{authority}{decoded}")
        }
    } else {
        if has_uri_scheme(location) && !is_windows_drive_path(location) {
            return None;
        }
        location.to_owned()
    };

    platform_path(&text)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (
                bytes.get(index + 1).copied().and_then(hex_value),
                bytes.get(index + 2).copied().and_then(hex_value),
            )
        {
            decoded.push(high * 16 + low);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn has_uri_scheme(text: &str) -> bool {
    let bytes = text.as_bytes();
    let Some(first) = bytes.first() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate().skip(1) {
        match byte {
            b':' => return index > 0,
            b if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.') => continue,
            _ => return false,
        }
    }
    false
}

fn is_windows_drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn is_windows_drive_path(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
}

#[cfg(windows)]
fn platform_path(text: &str) -> Option<PathBuf> {
    if text.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    let drive_with_leading_slash =
        bytes.len() >= 4 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':';
    let text = if drive_with_leading_slash {
        &text[1..]
    } else {
        text
    };
    Some(PathBuf::from(text.replace('/', "\\")))
}

#[cfg(not(windows))]
fn platform_path(text: &str) -> Option<PathBuf> {
    if text.is_empty() {
        None
    } else {
        Some(PathBuf::from(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::{BeatGridKind, ImportSource};

    fn file_uri(path: &Path) -> String {
        let text = path.to_string_lossy().replace('\\', "/");
        let encoded = text
            .replace('%', "%25")
            .replace(' ', "%20")
            .replace('#', "%23");
        if encoded.starts_with('/') {
            format!("file://{encoded}")
        } else {
            format!("file:///{encoded}")
        }
    }

    fn write_xml(name: &str, contents: &str) -> PathBuf {
        let directory = super::super::temp_test_dir("rekordbox-xml");
        let path = directory.join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn rekordbox_imports_locations_grids_and_playlists() {
        {
            // Location decoding maps file uris and rejects non file schemes.
            #[cfg(windows)]
            {
                assert_eq!(
                    rekordbox_location_to_path("file://localhost/C:/Music/a%20b.flac"),
                    Some(PathBuf::from(r"C:\Music\a b.flac")),
                    "percent-encoded space in Windows file URI should decode"
                );
                assert_eq!(
                    rekordbox_location_to_path("file:///C:/Music/a%23b.flac"),
                    Some(PathBuf::from(r"C:\Music\a#b.flac")),
                    "percent-encoded hash in Windows file URI should decode"
                );
                assert_eq!(
                    rekordbox_location_to_path("file://localhost/C:/Music/caf%C3%A9.flac"),
                    Some(PathBuf::from("C:\\Music\\café.flac")),
                    "UTF-8 Windows file URI should decode"
                );
                assert_eq!(
                    rekordbox_location_to_path("file://localhost/C:/Music/a+b.flac"),
                    Some(PathBuf::from(r"C:\Music\a+b.flac")),
                    "plus should stay literal in Windows file URI"
                );
                assert_eq!(
                    rekordbox_location_to_path(r"D:\Sets\track.wav"),
                    Some(PathBuf::from(r"D:\Sets\track.wav")),
                    "plain Windows drive path should pass through"
                );
            }
            #[cfg(unix)]
            {
                assert_eq!(
                    rekordbox_location_to_path("file://localhost/Volumes/Music/a.flac"),
                    Some(PathBuf::from("/Volumes/Music/a.flac")),
                    "localhost POSIX file URI should decode"
                );
                assert_eq!(
                    rekordbox_location_to_path("file:///home/user/a%20b.flac"),
                    Some(PathBuf::from("/home/user/a b.flac")),
                    "percent-encoded space in POSIX file URI should decode"
                );
                assert_eq!(
                    rekordbox_location_to_path("file:///home/user/a%23b.flac"),
                    Some(PathBuf::from("/home/user/a#b.flac")),
                    "percent-encoded hash in POSIX file URI should decode"
                );
                assert_eq!(
                    rekordbox_location_to_path("file:///home/user/caf%C3%A9.flac"),
                    Some(PathBuf::from("/home/user/café.flac")),
                    "UTF-8 POSIX file URI should decode"
                );
                assert_eq!(
                    rekordbox_location_to_path("file:///home/user/a+b.flac"),
                    Some(PathBuf::from("/home/user/a+b.flac")),
                    "plus should stay literal in POSIX file URI"
                );
            }
            assert_eq!(rekordbox_location_to_path(""), None, "empty location");
            assert_eq!(rekordbox_location_to_path("   "), None, "blank location");
            assert_eq!(
                rekordbox_location_to_path("file://"),
                None,
                "empty file URI"
            );
            assert_eq!(
                rekordbox_location_to_path("file://localhost"),
                None,
                "file URI without path"
            );
            assert_eq!(
                rekordbox_location_to_path("https://example.com/a.flac"),
                None,
                "https scheme should be rejected"
            );
            assert_eq!(
                rekordbox_location_to_path("smb://server/share/a.flac"),
                None,
                "smb scheme should be rejected"
            );
        }
        {
            // Rekordbox imports tags cues nested playlists and missing tracks.
            let directory = super::super::temp_test_dir("rekordbox-import");
            let alpha = directory.join("alpha.wav");
            std::fs::write(&alpha, b"RIFFalpha").unwrap();
            let missing = directory.join("missing-beta.flac");

            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<DJ_PLAYLISTS Version="1.0.0">
  <PRODUCT Name="rekordbox" Version="6.8.1"/>
  <COLLECTION Entries="3">
    <TRACK TrackID="1" Name="Alpha" Artist="Tester" Location="{alpha}" AverageBpm="128.5" Tonality="8A" TotalTime="245">
      <TEMPO Inizio="0.250" Bpm="128.5" Metro="4"/>
      <POSITION_MARK Name="Intro" Start="1.5" Num="2" Type="0" Red="255" Green="128" Blue="0"/>
      <POSITION_MARK Name="Broken" Start="oops" Num="3" Type="0" Red="0" Green="0" Blue="0"/>
    </TRACK>
    <TRACK TrackID="2" Name="Beta" Artist="Other" Location="{missing}" TotalTime="180"/>
    <TRACK TrackID="3" Name="Stream" Location="https://example.com/track.flac"/>
  </COLLECTION>
  <PLAYLISTS>
    <NODE Type="0" Name="ROOT" Count="2">
      <NODE Name="House" Type="0">
        <NODE Name="Deep" Type="1" Key="House/Deep" Entries="3">
          <TRACK Key="1"/>
          <TRACK Key="999"/>
          <TRACK Key="2"/>
        </NODE>
      </NODE>
      <NODE Name="Empty" Type="1"/>
    </NODE>
  </PLAYLISTS>
</DJ_PLAYLISTS>"#,
                alpha = file_uri(&alpha),
                missing = file_uri(&missing),
            );
            let path = write_xml("library.xml", &xml);

            let imported = parse_rekordbox_xml(&path).unwrap();
            assert_eq!(imported.name, "library");
            assert_eq!(imported.source, ImportSource::Rekordbox);
            assert_eq!(imported.origin.as_deref(), Some(path.as_path()));
            assert_eq!(imported.playlists.len(), 2);
            assert_eq!(imported.playlists[0].name, "House");
            assert_eq!(imported.playlists[1].name, "Empty");
            assert!(imported.playlists[1].tracks.is_empty());

            let deep = &imported.playlists[0].children[0];
            assert_eq!(deep.name, "Deep");
            assert_eq!(deep.tracks.len(), 2, "unknown TrackID is skipped");

            let alpha = &deep.tracks[0];
            assert_eq!(alpha.title, "Alpha");
            assert_eq!(alpha.artist, "Tester");
            assert_eq!(alpha.duration, Some(245.0));
            assert!(!alpha.missing);
            assert_eq!(alpha.analysis.bpm, Some(128.5));
            assert_eq!(alpha.analysis.key, MusicalKey::parse("8A"));
            assert_eq!(alpha.analysis.source, AnalysisSource::Import);
            assert!(!alpha.analysis.fingerprint.is_empty());
            assert_eq!(alpha.analysis.hot_cues.len(), 1);
            assert_eq!(alpha.analysis.hot_cues[0].index, 2);
            assert_eq!(alpha.analysis.hot_cues[0].position_seconds, 1.5);
            assert_eq!(alpha.analysis.hot_cues[0].label.as_deref(), Some("Intro"));
            assert_eq!(alpha.analysis.hot_cues[0].color, Some(0x00FF8000));
            let grid = alpha.analysis.beat_grid.as_ref().unwrap();
            assert_eq!(grid.kind, BeatGridKind::Constant);
            assert_eq!(grid.bpm, 128.5);
            assert_eq!(grid.first_beat_seconds, 0.25);
            assert_eq!(alpha.analysis.downbeat_offset, 0.25);

            let beta = &deep.tracks[1];
            assert_eq!(beta.title, "Beta");
            assert!(beta.missing);
            assert!(beta.analysis.fingerprint.is_empty());
            assert_eq!(beta.analysis.source, AnalysisSource::Import);

            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("unknown track IDs")),
                "{:?}",
                imported.warnings
            );
            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("unsupported Location")),
                "{:?}",
                imported.warnings
            );
            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("invalid start times")),
                "{:?}",
                imported.warnings
            );
            let _ = std::fs::remove_dir_all(directory);
        }
        {
            // Multiple tempo markers build a variable grid and agreeing bpms stay constant.
            let directory = super::super::temp_test_dir("rekordbox-tempo");
            let first = directory.join("variable.wav");
            let second = directory.join("steady.wav");
            std::fs::write(&first, b"RIFF").unwrap();
            std::fs::write(&second, b"RIFF").unwrap();

            let xml = format!(
                r#"<DJ_PLAYLISTS>
  <COLLECTION>
    <TRACK TrackID="10" Name="Variable" Location="{first}" TotalTime="30">
      <TEMPO Inizio="0" Bpm="120" Metro="4"/>
      <TEMPO Inizio="10" Bpm="128" Metro="4"/>
      <TEMPO Inizio="20" Bpm="140" Metro="4"/>
    </TRACK>
    <TRACK TrackID="11" Name="Steady" Location="{second}" AverageBpm="126" TotalTime="20">
      <TEMPO Inizio="0.5" Bpm="124" Metro="4"/>
      <TEMPO Inizio="9.5" Bpm="124" Metro="4"/>
    </TRACK>
  </COLLECTION>
  <PLAYLISTS><NODE Type="0" Name="ROOT"><NODE Type="1" Name="All"><TRACK Key="10"/><TRACK Key="11"/></NODE></NODE></PLAYLISTS>
</DJ_PLAYLISTS>"#,
                first = file_uri(&first),
                second = file_uri(&second),
            );
            let path = write_xml("tempo.xml", &xml);

            let imported = parse_rekordbox_xml(&path).unwrap();
            let tracks = imported.playlists[0].all_tracks();
            assert_eq!(tracks.len(), 2);

            let variable = tracks[0].analysis.beat_grid.as_ref().unwrap();
            assert_eq!(variable.kind, BeatGridKind::Variable);
            assert!(variable.beats.len() > 40, "{}", variable.beats.len());
            assert_eq!(variable.beats.first(), Some(&0.0));
            assert!(
                variable
                    .beats
                    .iter()
                    .any(|beat| (beat - 10.0).abs() < 1.0e-6)
            );
            assert!(!variable.downbeats.is_empty());
            assert!(!variable.bars.is_empty());
            assert_eq!(tracks[0].analysis.bpm, Some(120.0));
            assert_eq!(tracks[0].analysis.downbeat_offset, 0.0);

            let steady = tracks[1].analysis.beat_grid.as_ref().unwrap();
            assert_eq!(steady.kind, BeatGridKind::Constant);
            assert_eq!(steady.bpm, 124.0);
            assert_eq!(steady.first_beat_seconds, 0.5);
            assert!(
                imported
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("variable-tempo")),
                "{:?}",
                imported.warnings
            );
            let _ = std::fs::remove_dir_all(directory);
        }
    }

    #[test]
    fn rekordbox_parser_handles_malformed_xml_and_empty_playlists() {
        let path = write_xml(
            "broken.xml",
            "<DJ_PLAYLISTS><COLLECTION></PLAYLISTS></COLLECTION>",
        );
        let error = parse_rekordbox_xml(&path).unwrap_err();
        assert!(
            error.contains("Malformed Rekordbox XML"),
            "malformed XML should return an error, got: {error}"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());

        let xml = r#"<DJ_PLAYLISTS>
  <COLLECTION/>
  <PLAYLISTS><NODE Type="0" Name="ROOT"><NODE Type="1" Name="Empty Set"/></NODE></PLAYLISTS>
</DJ_PLAYLISTS>"#;
        let path = write_xml("empty.xml", xml);
        let imported = parse_rekordbox_xml(&path).unwrap();
        assert_eq!(imported.playlists.len(), 1, "empty playlist should be kept");
        assert_eq!(
            imported.playlists[0].name, "Empty Set",
            "empty playlist name should be preserved"
        );
        assert!(
            imported.playlists[0].tracks.is_empty(),
            "empty playlist should have no tracks"
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
