//! Embedded tag and Serato frame parsing.
//!
//! `read_tags` is the only entry point the crate layer needs. It reads standard fields with
//! `lofty`, then pulls the Serato `GEOB` frames out of the format-specific ID3v2 tag. Every
//! decode step is bounds-checked and non-fatal: a malformed Serato frame becomes a warning and
//! the other tags stay usable. Only a file that cannot be opened at all produces `Err`.

use crate::track_meta::{
    AnalysisSource, BeatGrid, FileFingerprint, HotCue, MAX_BPM, MIN_BPM, MusicalKey, TrackAnalysis,
    is_valid_bpm,
};
use lofty::aac::AacFile;
use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::{FileType, TaggedFile};
use lofty::flac::FlacFile;
use lofty::id3::v2::{Frame, FrameFlags, GeneralEncapsulatedObject, Id3v2Tag};
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::WavFile;
use lofty::mpeg::MpegFile;
use lofty::prelude::{Accessor, AudioFile, ItemKey, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{ItemValue, Tag, TagItem, TagType};
use std::path::Path;

/// Everything the crate needs from one file's tags.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TagMetadata {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub duration: Option<f64>,
    pub analysis: TrackAnalysis,
    pub warnings: Vec<String>,
}

/// Read the standard tags and Serato frames from one audio file.
///
/// `Err` means the file could not be opened or fingerprinted at all. Unsupported or malformed
/// tags, including every Serato frame, are reported through [`TagMetadata::warnings`] instead.
pub fn read_tags(path: &Path) -> Result<TagMetadata, String> {
    let fingerprint = FileFingerprint::from_path(path)
        .ok_or_else(|| format!("cannot read file metadata for {}", path.display()))?;
    let mut metadata = TagMetadata {
        analysis: TrackAnalysis {
            fingerprint,
            source: AnalysisSource::Tags,
            ..TrackAnalysis::default()
        },
        ..TagMetadata::default()
    };

    let probe = Probe::open(path)
        .map_err(|error| format!("cannot open {}: {error}", path.display()))?
        .options(ParseOptions::new().parsing_mode(ParsingMode::BestAttempt));
    let probe = match probe.guess_file_type() {
        Ok(probe) => probe,
        Err(error) => {
            metadata
                .warnings
                .push(format!("could not detect the audio format: {error}"));
            return Ok(metadata);
        }
    };
    let tagged = match probe.read() {
        Ok(tagged) => tagged,
        Err(error) => {
            metadata
                .warnings
                .push(format!("could not read the tags: {error}"));
            return Ok(metadata);
        }
    };

    metadata.title = find_tag_string(&tagged, |tag| {
        tag.title().and_then(|title| clean_tag_text(&title))
    });
    metadata.artist = find_tag_string(&tagged, |tag| {
        tag.artist().and_then(|artist| clean_tag_text(&artist))
    });
    metadata.analysis.artist = metadata.artist.clone();
    metadata.analysis.genre = find_tag_string(&tagged, |tag| {
        tag.genre().and_then(|genre| clean_tag_text(&genre))
    });
    let duration = tagged.properties().duration().as_secs_f64();
    if duration.is_finite() && duration > 0.0 {
        metadata.duration = Some(duration);
    }

    if let Some(bpm) = find_tag_value(&tagged, ItemKey::IntegerBpm, bpm_from_item)
        .or_else(|| find_tag_value(&tagged, ItemKey::Bpm, bpm_from_item))
    {
        metadata.analysis.set_bpm(bpm, 0.0);
    }
    if let Some(key) = find_tag_value(&tagged, ItemKey::InitialKey, key_from_item) {
        metadata.analysis.set_key(key, 0.0);
    }

    // `TaggedFile` only exposes the generic `Tag` view, so Serato GEOB frames need a second,
    // format-specific read of the same file. Skip it when there is no ID3v2 tag at all.
    let id3v2 = if tagged
        .tags()
        .iter()
        .any(|tag| tag.tag_type() == TagType::Id3v2)
    {
        match read_id3v2(path, tagged.file_type()) {
            Ok(tag) => tag,
            Err(error) => {
                metadata.warnings.push(error);
                None
            }
        }
    } else {
        None
    };

    if let Some(id3v2) = &id3v2 {
        // `ItemKey` conversion normally covers these; reading the raw frames too keeps older
        // ID3v2.2/2.3 files with unusual encodings usable.
        if metadata.analysis.bpm.is_none()
            && let Some(text) = id3_text_frame(id3v2, "TBPM")
            && let Some(bpm) = parse_bpm_text(&text)
        {
            metadata.analysis.set_bpm(bpm, 0.0);
        }
        if metadata.analysis.key.is_none()
            && let Some(text) = id3_text_frame(id3v2, "TKEY")
            && let Some(key) = MusicalKey::parse(&text)
        {
            metadata.analysis.set_key(key, 0.0);
        }

        for (descriptor, data) in serato_geob_payloads(id3v2, &mut metadata.warnings) {
            match descriptor.as_str() {
                "Serato BeatGrid" => match parse_serato_beatgrid(&data) {
                    Ok(grid) => {
                        // Serato's own grid is more specific than `TBPM`, so it wins when both
                        // are present and the BPM and grid stay consistent with each other.
                        metadata.analysis.set_bpm(grid.bpm, 0.0);
                        metadata.analysis.downbeat_offset = grid.first_beat_seconds;
                        metadata.analysis.beat_grid = Some(grid.beat_grid);
                    }
                    Err(error) => metadata.warnings.push(format!("Serato BeatGrid: {error}")),
                },
                "Serato Markers2" => match parse_serato_markers2(&data) {
                    Ok(markers) => {
                        metadata.warnings.extend(markers.warnings);
                        if !markers.cues.is_empty() {
                            metadata.analysis.hot_cues = markers.cues;
                        }
                    }
                    Err(error) => metadata.warnings.push(format!("Serato Markers2: {error}")),
                },
                _ => {}
            }
        }
    }

    Ok(metadata)
}

// ── Standard fields ───────────────────────────────────────────────────────────────────────

fn clean_tag_text(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn find_tag_string(tagged: &TaggedFile, read: impl Fn(&Tag) -> Option<String>) -> Option<String> {
    tagged
        .primary_tag()
        .and_then(&read)
        .or_else(|| tagged.tags().iter().find_map(read))
}

fn find_tag_value<T>(
    tagged: &TaggedFile,
    key: ItemKey,
    parse: impl Fn(&TagItem) -> Option<T>,
) -> Option<T> {
    let matching = |item: &&TagItem| item.key() == key;
    tagged
        .primary_tag()
        .and_then(|tag| tag.items().filter(matching).find_map(&parse))
        .or_else(|| {
            tagged
                .tags()
                .iter()
                .flat_map(|tag| tag.items())
                .filter(matching)
                .find_map(&parse)
        })
}

/// Parse `"128"`, `"128.0"` and `"128 BPM"` alike into a plausible BPM.
fn parse_bpm_text(text: &str) -> Option<f64> {
    let token = text
        .split(|character: char| character.is_whitespace() || character == ',' || character == ';')
        .find(|part| part.chars().any(|character| character.is_ascii_digit()))?;
    let numeric: String = token
        .chars()
        .skip_while(|character| {
            !character.is_ascii_digit() && *character != '-' && *character != '+'
        })
        .take_while(|character| {
            character.is_ascii_digit()
                || *character == '.'
                || *character == '-'
                || *character == '+'
        })
        .collect();
    let bpm = numeric.parse::<f64>().ok()?;
    is_valid_bpm(bpm).then_some(bpm)
}

/// Numeric BPM items (MP4 `tmpo`, for example) arrive as big-endian binary.
fn parse_bpm_binary(bytes: &[u8]) -> Option<f64> {
    let raw = match bytes.len() {
        1 => u64::from(bytes[0]),
        2 => u64::from(u16::from_be_bytes([bytes[0], bytes[1]])),
        4 => u64::from(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
        8 => u64::from_be_bytes(bytes.try_into().ok()?),
        _ => return None,
    };
    let bpm = raw as f64;
    is_valid_bpm(bpm).then_some(bpm)
}

fn bpm_from_item(item: &TagItem) -> Option<f64> {
    match item.value() {
        ItemValue::Text(text) | ItemValue::Locator(text) => parse_bpm_text(text),
        ItemValue::Binary(bytes) => parse_bpm_binary(bytes),
    }
}

fn key_from_item(item: &TagItem) -> Option<MusicalKey> {
    match item.value() {
        ItemValue::Text(text) | ItemValue::Locator(text) => MusicalKey::parse(text),
        ItemValue::Binary(_) => None,
    }
}

// ── Format-specific ID3v2 access ─────────────────────────────────────────────────────────

/// Read the file again just for its format-specific [`Id3v2Tag`], which the generic
/// [`TaggedFile`] does not expose. Properties are skipped because only frames are needed.
fn read_id3v2(path: &Path, file_type: FileType) -> Result<Option<Id3v2Tag>, String> {
    let options = ParseOptions::new()
        .read_properties(false)
        .parsing_mode(ParsingMode::BestAttempt);
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("could not reopen the file for Serato tags: {error}"))?;
    let tag = match file_type {
        FileType::Mpeg => MpegFile::read_from(&mut file, options).map(|file| file.id3v2().cloned()),
        FileType::Wav => WavFile::read_from(&mut file, options).map(|file| file.id3v2().cloned()),
        FileType::Aiff => AiffFile::read_from(&mut file, options).map(|file| file.id3v2().cloned()),
        FileType::Flac => FlacFile::read_from(&mut file, options).map(|file| file.id3v2().cloned()),
        FileType::Aac => AacFile::read_from(&mut file, options).map(|file| file.id3v2().cloned()),
        // MP4, Ogg and the remaining containers cannot carry Serato's ID3v2 GEOB frames.
        _ => return Ok(None),
    };
    tag.map_err(|error| format!("could not read the ID3v2 frames: {error}"))
}

fn id3_text_frame(tag: &Id3v2Tag, id: &str) -> Option<String> {
    for frame in tag {
        if frame.id().as_str() != id {
            continue;
        }
        if let Frame::Text(text) = frame {
            return Some(text.value.to_string());
        }
    }
    None
}

/// Decode every Serato `GEOB` frame. `GeneralEncapsulatedObject` strips the encoding byte,
/// MIME type, file name and descriptor, leaving the frame payload in `data`.
fn serato_geob_payloads(tag: &Id3v2Tag, warnings: &mut Vec<String>) -> Vec<(String, Vec<u8>)> {
    let mut payloads = Vec::new();
    for frame in tag {
        if frame.id().as_str() != "GEOB" {
            continue;
        }
        let Frame::Binary(binary) = frame else {
            continue;
        };
        match GeneralEncapsulatedObject::parse(
            &binary.data,
            ParsingMode::BestAttempt,
            FrameFlags::default(),
        ) {
            Ok(object) => {
                let Some(descriptor) = object.descriptor else {
                    continue;
                };
                let descriptor = descriptor.trim().to_owned();
                if descriptor == "Serato BeatGrid" || descriptor == "Serato Markers2" {
                    payloads.push((descriptor, object.data));
                }
            }
            Err(error) => warnings.push(format!("could not decode a GEOB frame: {error}")),
        }
    }
    payloads
}

// ── Serato BeatGrid ──────────────────────────────────────────────────────────────────────

/// A decoded Serato grid: the nominal tempo, the first beat and the contract grid.
struct ParsedSeratoBeatGrid {
    bpm: f64,
    first_beat_seconds: f64,
    beat_grid: BeatGrid,
}

/// Upper bound on generated beat times, so a corrupt marker count cannot allocate unboundedly.
const MAX_SERATO_BEATS: usize = 200_000;

/// The documented Serato BeatGrid layout starts with `01 00`. Older exports seen in the wild
/// store a plain marker count followed by `u32` millisecond positions and fixed-point BPMs.
fn parse_serato_beatgrid(data: &[u8]) -> Result<ParsedSeratoBeatGrid, String> {
    if data.starts_with(&[0x01, 0x00]) {
        parse_serato_beatgrid_markers(data)
    } else {
        parse_serato_beatgrid_legacy(data)
    }
}

/// The documented layout:
/// `01 00`, `u32` marker count, 8-byte markers, footer byte.
///
/// Each non-terminal marker is `f32` position in seconds + `u32` beats until the next marker;
/// the terminal marker is `f32` position + `f32` BPM.
fn parse_serato_beatgrid_markers(data: &[u8]) -> Result<ParsedSeratoBeatGrid, String> {
    if data.len() < 7 {
        return Err(format!(
            "frame is {} bytes; expected at least 7",
            data.len()
        ));
    }
    let marker_count = read_u32_be(data, 2)? as usize;
    if marker_count == 0 {
        return Err("frame declares no markers".to_owned());
    }
    let markers_size = marker_count
        .checked_mul(8)
        .ok_or_else(|| "marker count overflows the address space".to_owned())?;
    let markers_end = 6usize
        .checked_add(markers_size)
        .ok_or_else(|| "marker count overflows the address space".to_owned())?;
    if markers_end > data.len() {
        return Err(format!(
            "frame declares {marker_count} markers ({markers_end} bytes) but is only {} bytes",
            data.len()
        ));
    }

    let mut positions = Vec::with_capacity(marker_count);
    let mut beats_to_next = Vec::with_capacity(marker_count.saturating_sub(1));
    let mut terminal_bpm = None;
    for index in 0..marker_count {
        let offset = 6 + index * 8;
        let position = f64::from(read_f32_be(data, offset)?);
        if !position.is_finite() {
            return Err(format!("marker {} has a non-finite position", index + 1));
        }
        positions.push(position);
        if index + 1 == marker_count {
            let bpm = f64::from(read_f32_be(data, offset + 4)?);
            terminal_bpm = Some(bpm);
        } else {
            beats_to_next.push(read_u32_be(data, offset + 4)?);
        }
    }

    let terminal_bpm = terminal_bpm.unwrap_or_default();
    if !is_valid_bpm(terminal_bpm) {
        return Err(format!(
            "terminal marker BPM {terminal_bpm:.2} is outside {MIN_BPM:.0}..={MAX_BPM:.0}"
        ));
    }
    for index in 1..positions.len() {
        if positions[index] <= positions[index - 1] {
            return Err(format!(
                "marker {} at {:.3}s does not follow marker {} at {:.3}s",
                index + 1,
                positions[index],
                index,
                positions[index - 1]
            ));
        }
    }
    for (index, beats) in beats_to_next.iter().enumerate() {
        if *beats == 0 {
            return Err(format!(
                "marker {} has zero beats until the next marker",
                index + 1
            ));
        }
        if *beats as usize > MAX_SERATO_BEATS {
            return Err(format!(
                "marker {} declares {beats} beats until the next marker",
                index + 1
            ));
        }
    }

    if marker_count == 1 {
        let first_beat = positions[0].max(0.0);
        let beat_grid = BeatGrid::constant(terminal_bpm, first_beat)
            .ok_or_else(|| "could not build a constant grid".to_owned())?;
        return Ok(ParsedSeratoBeatGrid {
            bpm: terminal_bpm,
            first_beat_seconds: first_beat,
            beat_grid,
        });
    }

    let mut segment_bpms = Vec::with_capacity(marker_count - 1);
    for index in 0..marker_count - 1 {
        let span = positions[index + 1] - positions[index];
        let bpm = 60.0 * f64::from(beats_to_next[index]) / span;
        if !is_valid_bpm(bpm) {
            return Err(format!(
                "marker {} spans {span:.3}s for {} beats ({bpm:.2} BPM)",
                index + 1,
                beats_to_next[index]
            ));
        }
        segment_bpms.push(bpm);
    }

    let first_bpm = segment_bpms[0];
    let tolerance = 0.1_f64.max(first_bpm * 0.001);
    let consistent = segment_bpms
        .iter()
        .all(|bpm| (*bpm - first_bpm).abs() <= tolerance)
        && (terminal_bpm - first_bpm).abs() <= tolerance;
    if consistent {
        let first_beat = positions[0].max(0.0);
        let beat_grid = BeatGrid::constant(first_bpm, first_beat)
            .ok_or_else(|| "could not build a constant grid".to_owned())?;
        return Ok(ParsedSeratoBeatGrid {
            bpm: first_bpm,
            first_beat_seconds: first_beat,
            beat_grid,
        });
    }

    // Variable grid: expand each non-terminal segment into explicit beat times.
    let mut beats = Vec::new();
    for index in 0..marker_count - 1 {
        let beats_in_segment = beats_to_next[index] as usize;
        let span = positions[index + 1] - positions[index];
        let interval = span / beats_in_segment as f64;
        if !interval.is_finite() || interval <= 0.0 {
            return Err(format!("marker {} has a zero-length segment", index + 1));
        }
        if beats
            .len()
            .saturating_add(beats_in_segment)
            .saturating_add(1)
            > MAX_SERATO_BEATS
        {
            return Err("frame expands to too many beats".to_owned());
        }
        let start = positions[index].max(0.0);
        for beat in 0..beats_in_segment {
            let time = start + beat as f64 * interval;
            if time < 0.0 || time >= positions[index + 1] - 1.0e-9 {
                break;
            }
            beats.push(time);
        }
    }
    beats.push(positions[marker_count - 1].max(0.0));
    let Some(first_beat) = beats.first().copied() else {
        return Err("variable grid produced no beats".to_owned());
    };
    let downbeats: Vec<f64> = beats.iter().step_by(4).copied().collect();
    let bars = downbeats.clone();
    let beat_grid = BeatGrid::variable(first_bpm, first_beat, beats, downbeats, bars);
    Ok(ParsedSeratoBeatGrid {
        bpm: first_bpm,
        first_beat_seconds: first_beat,
        beat_grid,
    })
}

/// Tolerant fallback for the simpler `u32` marker layout:
/// `u32` marker count, then 8-byte markers of `u32` position in milliseconds and a `u32`
/// fixed-point BPM.
fn parse_serato_beatgrid_legacy(data: &[u8]) -> Result<ParsedSeratoBeatGrid, String> {
    if data.len() < 12 {
        return Err(format!(
            "frame is {} bytes and has no Serato BeatGrid header",
            data.len()
        ));
    }
    let marker_count = read_u32_be(data, 0)? as usize;
    if marker_count == 0 {
        return Err("marker count is zero".to_owned());
    }
    let markers_size = marker_count
        .checked_mul(8)
        .ok_or_else(|| "marker count overflows the address space".to_owned())?;
    let markers_end = 4usize
        .checked_add(markers_size)
        .ok_or_else(|| "marker count overflows the address space".to_owned())?;
    if markers_end > data.len() {
        return Err(format!(
            "frame declares {marker_count} markers ({markers_end} bytes) but is only {} bytes",
            data.len()
        ));
    }

    let mut positions = Vec::with_capacity(marker_count);
    let mut bpms = Vec::with_capacity(marker_count);
    for index in 0..marker_count {
        let offset = 4 + index * 8;
        let position_ms = read_u32_be(data, offset)?;
        let raw_bpm = read_u32_be(data, offset + 4)?;
        let bpm = decode_fixed_bpm(raw_bpm)
            .ok_or_else(|| format!("marker {} has an invalid BPM value {raw_bpm}", index + 1))?;
        positions.push(f64::from(position_ms) / 1000.0);
        bpms.push(bpm);
    }
    for index in 1..positions.len() {
        if positions[index] <= positions[index - 1] {
            return Err(format!(
                "marker {} at {:.3}s does not follow marker {} at {:.3}s",
                index + 1,
                positions[index],
                index,
                positions[index - 1]
            ));
        }
    }

    let first_bpm = bpms[0];
    let tolerance = 0.1_f64.max(first_bpm * 0.001);
    let consistent = bpms.iter().all(|bpm| (*bpm - first_bpm).abs() <= tolerance);
    if consistent {
        let first_beat = positions[0];
        let beat_grid = BeatGrid::constant(first_bpm, first_beat)
            .ok_or_else(|| "could not build a constant grid".to_owned())?;
        return Ok(ParsedSeratoBeatGrid {
            bpm: first_bpm,
            first_beat_seconds: first_beat,
            beat_grid,
        });
    }

    let mut beats = Vec::new();
    for index in 0..marker_count - 1 {
        let interval = 60.0 / bpms[index];
        let start = positions[index];
        let end = positions[index + 1];
        let mut time = start;
        while time < end - 1.0e-9 {
            if beats.len() >= MAX_SERATO_BEATS {
                return Err("frame expands to too many beats".to_owned());
            }
            beats.push(time);
            time += interval;
        }
    }
    if beats.len() >= MAX_SERATO_BEATS {
        return Err("frame expands to too many beats".to_owned());
    }
    beats.push(positions.last().copied().unwrap_or(0.0));
    let Some(first_beat) = beats.first().copied() else {
        return Err("variable grid produced no beats".to_owned());
    };
    let downbeats: Vec<f64> = beats.iter().step_by(4).copied().collect();
    let bars = downbeats.clone();
    let beat_grid = BeatGrid::variable(first_bpm, first_beat, beats, downbeats, bars);
    Ok(ParsedSeratoBeatGrid {
        bpm: first_bpm,
        first_beat_seconds: first_beat,
        beat_grid,
    })
}

/// Decode the fallback layout's fixed-point tempo. Values are seen as plain BPM, hundredths
/// and thousandths, so pick the first scale that lands in the contract's valid range.
fn decode_fixed_bpm(raw: u32) -> Option<f64> {
    let raw = f64::from(raw);
    [100.0, 1000.0, 10.0, 1.0]
        .into_iter()
        .map(|scale| raw / scale)
        .find(|bpm| is_valid_bpm(*bpm))
}

// ── Serato Markers2 ─────────────────────────────────────────────────────────────────────

/// Decoded Serato hot cues plus non-fatal messages about individual entries.
struct ParsedSeratoMarkers2 {
    cues: Vec<HotCue>,
    warnings: Vec<String>,
}

/// A hard cap on marker entries, matching Serato's own small entry counts.
const MAX_MARKERS2_ENTRIES: usize = 128;

/// The documented layout is a raw `01 01` header followed by base64 text. The decoded payload
/// starts with another `01 01`, then repeated `name\0 length body` entries. Newlines and NUL
/// padding are ignored. Raw entry bytes directly after the header are accepted as a fallback.
fn parse_serato_markers2(data: &[u8]) -> Result<ParsedSeratoMarkers2, String> {
    let mut warnings = Vec::new();
    let header_stripped = data.strip_prefix(&[0x01, 0x01]);
    let text = header_stripped.unwrap_or(data);
    let text = match text.iter().position(|byte| *byte == 0) {
        Some(end) => &text[..end],
        None => text,
    };

    // Documented path: base64 text decoding to an inner `01 01` header plus entries.
    if let Some(decoded) = base64_decode_lenient(text)
        && let Some(entries) = decoded.strip_prefix(&[0x01, 0x01])
    {
        let mut cues = Vec::new();
        parse_markers2_entries(entries, &mut cues, &mut warnings);
        cues.sort_by_key(|cue| cue.index);
        return Ok(ParsedSeratoMarkers2 { cues, warnings });
    }

    // Some writers store the entries directly after the header instead of base64 text.
    let raw = header_stripped.unwrap_or(data);
    if raw.is_empty() {
        return Err("payload is empty".to_owned());
    }
    let mut cues = Vec::new();
    parse_markers2_entries(raw, &mut cues, &mut warnings);
    if cues.is_empty() && warnings.is_empty() {
        if base64_decode_lenient(text).is_none() {
            return Err("payload is not valid base64".to_owned());
        }
        return Err("payload does not start with the expected 01 01 header".to_owned());
    }
    warnings.push("payload is not base64-encoded; parsed raw entries".to_owned());
    cues.sort_by_key(|cue| cue.index);
    Ok(ParsedSeratoMarkers2 { cues, warnings })
}

fn parse_markers2_entries(entries: &[u8], cues: &mut Vec<HotCue>, warnings: &mut Vec<String>) {
    let mut offset = 0usize;
    let mut parsed_entries = 0usize;
    while offset < entries.len() {
        if entries[offset] == 0 {
            break; // The payload ends with a null byte.
        }
        if parsed_entries >= MAX_MARKERS2_ENTRIES {
            warnings.push(format!(
                "payload has more than {MAX_MARKERS2_ENTRIES} entries; ignoring the rest"
            ));
            break;
        }

        let Some(name_end) = entries[offset..].iter().position(|byte| *byte == 0) else {
            warnings.push(format!(
                "entry at byte {offset} has no null-terminated name"
            ));
            break;
        };
        if name_end == 0 {
            break;
        }
        let name = std::str::from_utf8(&entries[offset..offset + name_end]).ok();
        offset += name_end + 1;

        let Ok(length) = read_u32_be(entries, offset) else {
            warnings.push(format!(
                "entry at byte {offset} is truncated before its length"
            ));
            break;
        };
        offset += 4;
        let Some(end) = (length as usize)
            .checked_add(offset)
            .filter(|end| *end <= entries.len())
        else {
            warnings.push(format!(
                "entry declares {length} bytes but only {} remain",
                entries.len().saturating_sub(offset)
            ));
            break;
        };
        let body = &entries[offset..end];
        offset = end;
        parsed_entries += 1;

        match name {
            Some("CUE") => match parse_cue_entry(body) {
                Ok(cue) => cues.push(cue),
                Err(error) => warnings.push(format!("CUE entry: {error}")),
            },
            // LOOP, FLIP, COLOR, BPMLOCK and unknown entry types are ignored on purpose.
            Some(_) => {}
            None => warnings.push("entry name is not valid UTF-8".to_owned()),
        }
    }
}

/// `CUE` body: `00 index u32-position-ms 00 r g b 00 00 label\0`.
fn parse_cue_entry(body: &[u8]) -> Result<HotCue, String> {
    if body.len() < 12 {
        return Err(format!(
            "body is {} bytes; expected at least 12",
            body.len()
        ));
    }
    let index = body[1];
    let position_ms = u32::from_be_bytes([body[2], body[3], body[4], body[5]]);
    let color = u32::from_be_bytes([0, body[7], body[8], body[9]]);
    let name = &body[12..];
    let name_end = name
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(name.len());
    let label = String::from_utf8_lossy(&name[..name_end]).trim().to_owned();
    Ok(HotCue {
        index,
        position_seconds: f64::from(position_ms) / 1000.0,
        label: (!label.is_empty()).then_some(label),
        color: Some(color),
    })
}

/// Decode base64 while ignoring whitespace, `=` and NUL padding. Invalid characters reject the
/// payload. A trailing single character is padded the way Serato drops the last base64
/// character.
fn base64_decode_lenient(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut values = Vec::with_capacity(bytes.len());
    for byte in bytes {
        let value = match *byte {
            b'A'..=b'Z' => *byte - b'A',
            b'a'..=b'z' => *byte - b'a' + 26,
            b'0'..=b'9' => *byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b'\t' | b' ' | 0 => continue,
            _ => return None,
        };
        values.push(value);
    }
    if values.is_empty() {
        return None;
    }

    let mut output = Vec::with_capacity(values.len() / 4 * 3 + 3);
    for chunk in values.chunks(4) {
        match chunk.len() {
            4 => {
                output.push((chunk[0] << 2) | (chunk[1] >> 4));
                output.push((chunk[1] << 4) | (chunk[2] >> 2));
                output.push((chunk[2] << 6) | chunk[3]);
            }
            3 => {
                output.push((chunk[0] << 2) | (chunk[1] >> 4));
                output.push((chunk[1] << 4) | (chunk[2] >> 2));
            }
            2 => output.push((chunk[0] << 2) | (chunk[1] >> 4)),
            // Serato may leave one character past the last full group; recover its byte.
            1 => output.push(chunk[0] << 2),
            _ => return None,
        }
    }
    Some(output)
}

// ── Byte helpers ─────────────────────────────────────────────────────────────────────────

fn read_u32_be(data: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| "byte offset overflows".to_owned())?;
    let bytes = data
        .get(offset..end)
        .ok_or_else(|| format!("frame ends before byte {end}"))?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_f32_be(data: &[u8], offset: usize) -> Result<f32, String> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| "byte offset overflows".to_owned())?;
    let bytes = data
        .get(offset..end)
        .ok_or_else(|| format!("frame ends before byte {end}"))?;
    Ok(f32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lofty::TextEncoding;
    use lofty::config::WriteOptions;
    use lofty::id3::v2::{BinaryFrame, FrameId, TextInformationFrame};
    use std::borrow::Cow;
    use std::path::PathBuf;

    fn temp_path(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "slktr-analysis-{name}-{}-{stamp}.wav",
            std::process::id()
        ))
    }

    fn write_silent_wav(path: &std::path::Path, seconds: f64) {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        let frames = (seconds * 48_000.0) as usize;
        for _ in 0..frames {
            writer.write_sample(0i16).unwrap();
            writer.write_sample(0i16).unwrap();
        }
        writer.finalize().unwrap();
    }

    fn beatgrid_frame(non_terminal: &[(f32, u32)], terminal: (f32, f32)) -> Vec<u8> {
        let mut data = vec![0x01, 0x00];
        data.extend_from_slice(&((non_terminal.len() + 1) as u32).to_be_bytes());
        for (position, beats_to_next) in non_terminal {
            data.extend_from_slice(&position.to_be_bytes());
            data.extend_from_slice(&beats_to_next.to_be_bytes());
        }
        data.extend_from_slice(&terminal.0.to_be_bytes());
        data.extend_from_slice(&terminal.1.to_be_bytes());
        data.push(0x37);
        data
    }

    fn cue_body(index: u8, position_ms: u32, color: [u8; 3], label: &str) -> Vec<u8> {
        let mut body = vec![0, index];
        body.extend_from_slice(&position_ms.to_be_bytes());
        body.push(0);
        body.extend_from_slice(&color);
        body.extend_from_slice(&[0, 0]);
        body.extend_from_slice(label.as_bytes());
        body.push(0);
        body
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut output = String::new();
        for chunk in bytes.chunks(3) {
            let first = chunk[0];
            let second = chunk.get(1).copied().unwrap_or(0);
            let third = chunk.get(2).copied().unwrap_or(0);
            output.push(ALPHABET[(first >> 2) as usize] as char);
            output.push(ALPHABET[(((first & 0x03) << 4) | (second >> 4)) as usize] as char);
            if chunk.len() > 1 {
                output.push(ALPHABET[(((second & 0x0f) << 2) | (third >> 6)) as usize] as char);
            } else {
                output.push('=');
            }
            if chunk.len() > 2 {
                output.push(ALPHABET[(third & 0x3f) as usize] as char);
            } else {
                output.push('=');
            }
        }
        output
    }

    fn markers2_frame(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut payload = vec![0x01, 0x01];
        for (name, body) in entries {
            payload.extend_from_slice(name.as_bytes());
            payload.push(0);
            payload.extend_from_slice(&(body.len() as u32).to_be_bytes());
            payload.extend_from_slice(body);
        }
        payload.push(0);
        let mut frame = vec![0x01, 0x01];
        frame.extend_from_slice(base64_encode(&payload).as_bytes());
        frame
    }

    fn geob_frame(descriptor: &str, data: Vec<u8>) -> Frame<'static> {
        let object = GeneralEncapsulatedObject::new(
            TextEncoding::Latin1,
            Some("application/octet-stream".to_owned()),
            None,
            Some(descriptor.to_owned()),
            data,
        );
        let bytes = object.as_bytes(WriteOptions::default()).unwrap();
        Frame::Binary(BinaryFrame::new(
            FrameId::Valid(Cow::Borrowed("GEOB")),
            bytes,
        ))
    }

    fn text_frame(id: &'static str, value: &str) -> Frame<'static> {
        Frame::Text(TextInformationFrame::new(
            FrameId::Valid(Cow::Borrowed(id)),
            TextEncoding::UTF8,
            value.to_owned(),
        ))
    }

    #[test]
    fn tag_text_and_files_read_safely() {
        {
            // Bpm text accepts plain decimal and suffixed values.
            assert_eq!(parse_bpm_text("128"), Some(128.0));
            assert_eq!(parse_bpm_text("128.0"), Some(128.0));
            assert_eq!(parse_bpm_text("128 BPM"), Some(128.0));
            assert_eq!(parse_bpm_text("174.00 bpm"), Some(174.0));
            assert_eq!(parse_bpm_text("0"), None);
            assert_eq!(parse_bpm_text("900"), None);
            assert_eq!(parse_bpm_text("n/a"), None);
            assert_eq!(parse_bpm_binary(&120u16.to_be_bytes()), Some(120.0));
            assert_eq!(parse_bpm_binary(&128u32.to_be_bytes()), Some(128.0));
        }
        {
            // Read tags handles tagless and missing files.
            let path = temp_path("tagless");
            write_silent_wav(&path, 0.1);
            let metadata = read_tags(&path).unwrap();
            assert_eq!(metadata.title, None);
            assert_eq!(metadata.artist, None);
            assert!(
                metadata
                    .duration
                    .is_some_and(|duration| (duration - 0.1).abs() < 0.01),
                "duration should come from the WAV header"
            );
            assert_eq!(metadata.analysis.source, AnalysisSource::Tags);
            assert!(!metadata.analysis.fingerprint.is_empty());
            assert!(metadata.warnings.is_empty(), "{:?}", metadata.warnings);
            let _ = std::fs::remove_file(path);

            let path = std::env::temp_dir().join("slktr-analysis-definitely-missing.wav");
            let _ = std::fs::remove_file(&path);
            assert!(read_tags(&path).is_err(), "missing file should be rejected");
        }
    }

    #[test]
    fn serato_blobs_parse_and_never_panic_when_damaged() {
        {
            // Serato beatgrid parses constant variable and legacy frames.
            // Three 4-beat markers two seconds apart: 120 BPM, first beat at 0.25 s.
            let data = beatgrid_frame(&[(0.25, 4), (2.25, 4), (4.25, 4)], (6.25, 120.0));
            let parsed = parse_serato_beatgrid(&data).unwrap();
            assert_eq!(parsed.bpm, 120.0);
            assert_eq!(parsed.first_beat_seconds, 0.25);
            assert!(
                parsed.beat_grid.is_constant(),
                "uniform markers should produce a constant grid"
            );
            assert_eq!(parsed.beat_grid.bpm, 120.0);
            assert!((parsed.beat_grid.first_beat_seconds - 0.25).abs() < 1.0e-6);

            // A single terminal marker is also a valid constant grid.
            let data = beatgrid_frame(&[], (0.4, 91.0));
            let parsed = parse_serato_beatgrid(&data).unwrap();
            assert_eq!(parsed.bpm, 91.0);
            assert!((parsed.first_beat_seconds - 0.4).abs() < 1.0e-6);

            let data = beatgrid_frame(&[(0.0, 4), (2.0, 4)], (4.0, 140.0));
            let parsed = parse_serato_beatgrid(&data).unwrap();
            assert_eq!(parsed.bpm, 120.0, "the first segment tempo is kept");
            assert!(
                !parsed.beat_grid.is_constant(),
                "changing tempo should produce a variable grid"
            );
            assert!(parsed.beat_grid.beats.len() >= 9);
            assert_eq!(parsed.beat_grid.beats.first(), Some(&0.0));
            assert!(
                parsed
                    .beat_grid
                    .beats
                    .windows(2)
                    .all(|pair| pair[0] < pair[1]),
                "variable grid beats should be strictly increasing"
            );
            assert_eq!(parsed.beat_grid.downbeats.first(), Some(&0.0));

            let mut data = 2u32.to_be_bytes().to_vec();
            data.extend_from_slice(&0u32.to_be_bytes());
            data.extend_from_slice(&12_800u32.to_be_bytes());
            data.extend_from_slice(&2_000u32.to_be_bytes());
            data.extend_from_slice(&12_800u32.to_be_bytes());
            let parsed = parse_serato_beatgrid(&data).unwrap();
            assert_eq!(parsed.bpm, 128.0, "legacy fixed-point BPM should parse");
            assert_eq!(parsed.first_beat_seconds, 0.0);
            assert!(
                parsed.beat_grid.is_constant(),
                "legacy fixed-point grid should be constant"
            );
        }
        {
            // Markers2 extracts cues from framed and raw entries.
            let data = markers2_frame(&[
                ("COLOR", vec![0, 0x99, 0xff, 0x99]),
                ("CUE", cue_body(3, 60_000, [0xcc, 0x00, 0x00], "Drop")),
                ("CUE", cue_body(1, 1_500, [0x00, 0x00, 0xcc], "")),
                ("BPMLOCK", vec![1]),
            ]);
            let parsed = parse_serato_markers2(&data).unwrap();
            assert_eq!(parsed.cues.len(), 2, "unknown entries should be ignored");
            assert_eq!(parsed.cues[0].index, 1);
            assert!((parsed.cues[0].position_seconds - 1.5).abs() < 1.0e-9);
            assert_eq!(parsed.cues[0].label, None);
            assert_eq!(parsed.cues[0].color, Some(0x0000cc));
            assert_eq!(parsed.cues[1].index, 3);
            assert!((parsed.cues[1].position_seconds - 60.0).abs() < 1.0e-9);
            assert_eq!(parsed.cues[1].label.as_deref(), Some("Drop"));
            assert_eq!(parsed.cues[1].color, Some(0xcc0000));
            assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);

            let mut data = vec![0x01, 0x01];
            data.extend_from_slice(b"CUE\0");
            let body = cue_body(2, 30_000, [0x00, 0xcc, 0x00], "Raw");
            data.extend_from_slice(&(body.len() as u32).to_be_bytes());
            data.extend_from_slice(&body);
            data.push(0);
            let parsed = parse_serato_markers2(&data).unwrap();
            assert_eq!(parsed.cues.len(), 1, "raw fallback should find cue");
            assert_eq!(parsed.cues[0].index, 2);
            assert_eq!(parsed.cues[0].label.as_deref(), Some("Raw"));
            assert!(
                parsed
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("raw")),
                "raw fallback should warn: {:?}",
                parsed.warnings
            );
        }
        {
            // Geob frames are found by descriptor.
            let mut tag = Id3v2Tag::new();
            tag.insert(geob_frame(
                "Serato BeatGrid",
                beatgrid_frame(&[], (0.0, 120.0)),
            ));
            tag.insert(geob_frame(
                "Serato Markers2",
                markers2_frame(&[("CUE", cue_body(0, 2_000, [1, 2, 3], "Intro"))]),
            ));
            tag.insert(geob_frame("Unrelated", vec![1, 2, 3]));
            tag.insert(text_frame("TIT2", "Test title"));
            let mut warnings = Vec::new();
            let payloads = serato_geob_payloads(&tag, &mut warnings);
            assert_eq!(payloads.len(), 2);
            assert_eq!(payloads[0].0, "Serato BeatGrid");
            assert_eq!(payloads[1].0, "Serato Markers2");
            assert!(warnings.is_empty());
        }
        {
            // Malformed and truncated beatgrid and markers2 never panic.
            let data = beatgrid_frame(&[(0.25, 4), (2.25, 4), (4.25, 4)], (6.25, 120.0));
            for end in 0..data.len() {
                // Every prefix must return without panicking.
                let _ = parse_serato_beatgrid(&data[..end]);
            }
            assert!(
                parse_serato_beatgrid(&data[..data.len() - 5]).is_err(),
                "truncated beatgrid should be an error"
            );
            assert!(parse_serato_beatgrid(&[]).is_err());
            assert!(parse_serato_beatgrid(&[0x01, 0x00]).is_err());

            for data in [
                &[][..],
                &[0x01, 0x01][..],
                &[0x01, 0x01, 0xff, 0xfe, 0xfd][..],
                &[0x01, 0x01, b'!', b'!', b'!'][..],
                &[0xff; 9][..],
            ] {
                let _ = parse_serato_markers2(data);
                let _ = parse_serato_beatgrid(data);
            }

            // A truncated entry after one complete cue keeps the cue and adds a warning.
            let mut entries = vec![0x01, 0x01];
            entries.extend_from_slice(b"CUE\0");
            let body = cue_body(0, 1_000, [1, 2, 3], "A");
            entries.extend_from_slice(&(body.len() as u32).to_be_bytes());
            entries.extend_from_slice(&body);
            entries.extend_from_slice(b"LOOP\0\x00\x00\x00\x20short");
            let mut frame = vec![0x01, 0x01];
            frame.extend_from_slice(base64_encode(&entries).as_bytes());
            let parsed = parse_serato_markers2(&frame).unwrap();
            assert_eq!(parsed.cues.len(), 1);
            assert!(
                !parsed.warnings.is_empty(),
                "truncated entry should add a warning"
            );
        }
    }
}
