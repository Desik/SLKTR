//! The analysis files in `USBANLZ`: the beat grid, cues and loops of one track.
//!
//! A file is a list of sections, each with four letters and its size. Numbers have their high byte
//! first. Players and Rekordbox write into these files, also after the export.

use super::super::model::{ExchangeCue, ExchangeTrack, SavedLoop, TempoMarker, markers_from_beats};
use super::super::warning::{WarningKind, Warnings};
use super::color;
use crate::track_meta::is_valid_bpm;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Waveforms are larger, but are not read.
const MAX_SECTION: u32 = 4 * 1024 * 1024;
const MAX_WANTED: u64 = 16 * 1024 * 1024;
const MAX_FILE: u32 = 256 * 1024 * 1024;
const MAX_SECTIONS: usize = 1000;
/// Cues and loops in one file, far above what a DJ sets. They are compared with each other.
const MAX_MARKS: usize = 1000;
/// Letters of a name.
const MAX_LABEL: usize = 256;
/// Times are whole milliseconds.
const STEADY: f64 = 0.0011;

/// A file that is not there, is cut off or cannot be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::exchange) struct Refused;

/// What one analysis file says.
#[derive(Debug, Default, PartialEq)]
pub(in crate::exchange) struct Analysis {
    /// `None` when the file has no section for it.
    pub grid: Option<Result<Vec<TempoMarker>, Refused>>,
    /// The same from the newer section, of which only the start is known.
    pub grid_2: Option<Result<Vec<TempoMarker>, Refused>>,
    /// Cues of the newer kind, with colors and names.
    pub rich: Vec<Mark>,
    pub plain: Vec<Mark>,
    /// There was a section for cues, so none in it means that there are none.
    pub has_marks: bool,
}

/// A cue or a loop.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::exchange) struct Mark {
    /// From 0. `None` is a memory cue or loop.
    slot: Option<u8>,
    start: f64,
    /// `None` for a cue.
    end: Option<f64>,
    label: Option<String>,
    color: Option<u32>,
    /// The entry is there, but is of an unknown kind.
    unknown: bool,
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, Refused> {
    let bytes = bytes.get(at..at.checked_add(2).ok_or(Refused)?);
    let bytes = bytes.ok_or(Refused)?.try_into().map_err(|_| Refused)?;
    Ok(u16::from_be_bytes(bytes))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, Refused> {
    let bytes = bytes.get(at..at.checked_add(4).ok_or(Refused)?);
    let bytes = bytes.ok_or(Refused)?.try_into().map_err(|_| Refused)?;
    Ok(u32::from_be_bytes(bytes))
}

/// Reads the sections with cues and grids, and steps over the rest.
pub(in crate::exchange) fn read(path: &Path) -> Result<Analysis, Refused> {
    let mut file = File::open(path).map_err(|_| Refused)?;
    let real = file.metadata().map_err(|_| Refused)?.len();
    parse(&mut file, real)
}

pub(in crate::exchange) fn parse(
    file: &mut (impl Read + Seek),
    real: u64,
) -> Result<Analysis, Refused> {
    let mut head = [0; 12];
    file.read_exact(&mut head).map_err(|_| Refused)?;
    let (start, size) = (u32_at(&head, 4)?, u32_at(&head, 8)?);
    if !head.starts_with(b"PMAI") || start < 12 || start > size || size > MAX_FILE {
        return Err(Refused);
    }
    if u64::from(size) > real {
        return Err(Refused);
    }
    let mut analysis = Analysis::default();
    let mut at = start;
    let mut wanted = 0;
    let mut sections = 0;
    while at < size {
        sections += 1;
        if sections > MAX_SECTIONS {
            return Err(Refused);
        }
        file.seek(SeekFrom::Start(at.into())).map_err(|_| Refused)?;
        file.read_exact(&mut head).map_err(|_| Refused)?;
        let (header, length) = (u32_at(&head, 4)?, u32_at(&head, 8)?);
        let next = at.checked_add(length).ok_or(Refused)?;
        if header < 12 || length < header || next > size {
            return Err(Refused);
        }
        let kind: [u8; 4] = head[..4].try_into().map_err(|_| Refused)?;
        if matches!(&kind, b"PQTZ" | b"PQT2" | b"PCOB" | b"PCO2") {
            wanted += u64::from(length);
            if length > MAX_SECTION || wanted > MAX_WANTED {
                return Err(Refused);
            }
            let mut bytes = head.to_vec();
            bytes.resize(length as usize, 0);
            file.read_exact(&mut bytes[12..]).map_err(|_| Refused)?;
            let header = header as usize;
            match &kind {
                b"PQTZ" => analysis.grid = Some(grid(&bytes, header)),
                b"PQT2" => analysis.grid_2 = Some(grid_2(&bytes, header)),
                _ => {
                    analysis.has_marks = true;
                    let rich = &kind == b"PCO2";
                    let marks = marks(&bytes, header, rich)?;
                    let known = if rich {
                        &mut analysis.rich
                    } else {
                        &mut analysis.plain
                    };
                    known.extend(marks);
                    if analysis.rich.len() + analysis.plain.len() > MAX_MARKS {
                        return Err(Refused);
                    }
                }
            }
        }
        at = next;
    }
    Ok(analysis)
}

// ── The grid ──────────────────────────────────────────────────────────────────────────────

/// The number of a beat in its bar, its tempo and its time.
fn beat(bytes: &[u8]) -> Result<(u8, f64, f64), Refused> {
    let number = u16_at(bytes, 0)?;
    let bpm = f64::from(u16_at(bytes, 2)?) / 100.0;
    let time = f64::from(u32_at(bytes, 4)?) / 1000.0;
    if !(1..=4).contains(&number) || !is_valid_bpm(bpm) {
        return Err(Refused);
    }
    Ok((number as u8, bpm, time))
}

/// Every beat of the track.
fn grid(bytes: &[u8], header: usize) -> Result<Vec<TempoMarker>, Refused> {
    let count = u32_at(bytes, 0x14)? as usize;
    let entries = bytes.get(header..).ok_or(Refused)?;
    if header < 0x18 || Some(entries.len()) != count.checked_mul(8) {
        return Err(Refused);
    }
    let beats: Vec<_> = entries
        .as_chunks::<8>()
        .0
        .iter()
        .map(|entry| beat(entry))
        .collect::<Result<_, _>>()?;
    if let [(number, bpm, time)] = beats[..] {
        return Ok(vec![TempoMarker::on_beat(time, bpm, i64::from(number) - 1)]);
    }
    if beats.is_empty() {
        return Ok(Vec::new());
    }
    let times: Vec<f64> = beats.iter().map(|beat| beat.2).collect();
    markers_from_beats(
        &times,
        STEADY,
        &|beat| i64::from(beats[beat].0) - 1,
        &|beat| Some(beats[beat].1),
    )
    .ok_or(Refused)
}

/// Two beats of the track, then values that nobody has explained. Two beats that agree make a
/// steady grid. From anything else, no grid can be made.
fn grid_2(bytes: &[u8], header: usize) -> Result<Vec<TempoMarker>, Refused> {
    if header < 0x38 {
        return Err(Refused);
    }
    let first = bytes.get(0x18..0x20).ok_or(Refused).and_then(beat)?;
    let last = bytes.get(0x20..0x28).ok_or(Refused).and_then(beat)?;
    let beats = (last.2 - first.2) * first.1 / 60.0;
    let numbers = i64::from(last.0) - i64::from(first.0);
    let agree = first.1 == last.1
        && beats >= 1.0
        // The tempo is rounded, which adds up over the track.
        && (beats - beats.round()).abs() < 0.2
        && (beats.round() as i64 - numbers).rem_euclid(4) == 0;
    agree
        .then(|| {
            // The beats say the tempo more exactly than its two decimals.
            let bpm = 60.0 * beats.round() / (last.2 - first.2);
            vec![TempoMarker::on_beat(first.2, bpm, i64::from(first.0) - 1)]
        })
        .ok_or(Refused)
}

// ── Cues and loops ────────────────────────────────────────────────────────────────────────

/// Memory cues or hot cues, each a section of its own.
fn marks(bytes: &[u8], header: usize, rich: bool) -> Result<Vec<Mark>, Refused> {
    let (count_at, tag, least) = if rich {
        (0x10, b"PCP2", 0x1C)
    } else {
        (0x12, b"PCPT", 0x28)
    };
    if header < count_at + 2 {
        return Err(Refused);
    }
    let count = u16_at(bytes, count_at)?;
    let mut left = bytes.get(header..).ok_or(Refused)?;
    let mut marks = Vec::new();
    for _ in 0..count {
        let length = u32_at(left, 8)? as usize;
        if !left.starts_with(tag) || length < least {
            return Err(Refused);
        }
        let (entry, rest) = left.split_at_checked(length).ok_or(Refused)?;
        left = rest;
        marks.push(if rich {
            rich_mark(entry)?
        } else {
            mark(entry, entry[0x1C], 0x20)?
        });
    }
    if !left.is_empty() {
        return Err(Refused);
    }
    Ok(marks)
}

fn mark(entry: &[u8], kind: u8, times: usize) -> Result<Mark, Refused> {
    let seconds = |at| Ok(f64::from(u32_at(entry, at)?) / 1000.0);
    let pad = u32_at(entry, 0x0C)?;
    Ok(Mark {
        slot: pad.checked_sub(1).map(|slot| slot.min(255) as u8),
        start: seconds(times)?,
        end: (kind == 2).then(|| seconds(times + 4)).transpose()?,
        label: None,
        color: None,
        unknown: !matches!(kind, 1 | 2) || pad > 64,
    })
}

fn rich_mark(entry: &[u8]) -> Result<Mark, Refused> {
    let mut mark = mark(entry, entry[0x10], 0x14)?;
    if mark.slot.is_none() {
        mark.color = entry.get(0x1C).and_then(|id| color(*id));
    }
    // An entry can end before its name, and one with a name before its color.
    if entry.len() < 0x2C {
        return Ok(mark);
    }
    let length = u32_at(entry, 0x28)? as usize;
    let end = 0x2Cusize.checked_add(length).ok_or(Refused)?;
    let (pairs, []) = entry.get(0x2C..end).ok_or(Refused)?.as_chunks::<2>() else {
        return Err(Refused);
    };
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
    let label = String::from_utf16_lossy(&units);
    let label = label.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    mark.label = (!label.is_empty()).then(|| label.chars().take(MAX_LABEL).collect());
    if mark.slot.is_some()
        && let Some(&[_, red, green, blue]) = entry.get(end..end + 4)
    {
        // A hot cue without a color of its own has nothing here.
        mark.color = Some(u32::from_be_bytes([0, red, green, blue])).filter(|color| *color != 0);
    }
    Ok(mark)
}

/// Puts the marks of all files into the track. Lists with more details come first. The same cue in
/// a later list is not a second one.
pub(in crate::exchange) fn add_marks(
    track: &mut ExchangeTrack,
    lists: &[&[Mark]],
    warnings: &mut Warnings,
) {
    let mut known: Vec<Mark> = Vec::new();
    for list in lists {
        let before = known.len();
        for mark in *list {
            if mark.unknown {
                track.drop_mark(WarningKind::InvalidCue, warnings);
                continue;
            }
            let same = |other: &Mark| {
                let close = |a: f64, b: f64| (a - b).abs() < 0.0015;
                close(other.start, mark.start)
                    && match (other.end, mark.end) {
                        (Some(a), Some(b)) => close(a, b),
                        (a, b) => a.is_none() && b.is_none(),
                    }
            };
            let mut mark = mark.clone();
            match mark.slot {
                None if known
                    .iter()
                    .any(|other| other.slot.is_none() && same(other)) =>
                {
                    continue;
                }
                None => {}
                slot => {
                    match known.iter().position(|other| other.slot == slot) {
                        Some(at) if at < before || same(&known[at]) => continue,
                        Some(_) => {
                            // Twice in one list.
                            warnings.add(WarningKind::RepeatedCueSlot, "");
                            mark.slot = None;
                        }
                        None => {}
                    }
                }
            }
            known.push(mark);
        }
    }
    known.sort_by(|a, b| {
        let order = |mark: &Mark| (mark.slot.is_none(), mark.slot);
        order(a).cmp(&order(b)).then(a.start.total_cmp(&b.start))
    });
    for mark in known {
        match mark.end {
            None => track.cues.push(ExchangeCue {
                slot: mark.slot,
                position: mark.start,
                label: mark.label,
                color: mark.color,
                ..ExchangeCue::default()
            }),
            Some(end) if end > mark.start => track.loops.push(SavedLoop {
                start: mark.start,
                end,
                slot: mark.slot,
                label: mark.label,
                color: mark.color,
            }),
            Some(_) => track.drop_mark(WarningKind::InvalidLoop, warnings),
        }
    }
}
