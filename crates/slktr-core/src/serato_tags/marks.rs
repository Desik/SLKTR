//! The two tags in which Serato keeps hot cues and saved loops.
//!
//! `Serato Markers2` is a list of named entries in base64 text. `Serato Markers_` is an older table
//! with room for five cues and nine loops. Where both exist, the older one wins in Serato, so a
//! change has to reach both. The layouts are from public descriptions of the format, not from
//! Serato itself.

use crate::exchange::SavedLoop;
use crate::track_meta::HotCue;

/// Far above what Serato writes.
const MAX_ENTRIES: usize = 1024;
/// Serato fills a short tag up to this size.
const MIN_SIZE: usize = 470;
/// Bytes of a cue name, without its end mark.
const MAX_LABEL: usize = 50;
const LINE: usize = 72;

const OLD_HEADER: [u8; 6] = [2, 5, 0, 0, 0, 14];
const OLD_CUES: usize = 5;
const OLD_ENTRIES: usize = 14;
const OLD_ENTRY: usize = 22;
const OLD_SIZE: usize = OLD_HEADER.len() + OLD_ENTRIES * OLD_ENTRY + 4;
const OLD_UNSET: [u8; 5] = [0x7F; 5];
const OLD_FILLER: [u8; 6] = [0, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F];

pub(super) const DEFAULT_CUE_COLOR: u32 = 0xCC_00_00;
const LOOP_COLOR: u32 = 0x27_AA_E1;
/// Serato's value for a track without a color.
const NO_COLOR: u32 = 0xFF_FF_FF;

/// The cues and loops of one file, with 0 as the first slot of each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub cues: Vec<HotCue>,
    pub loops: Vec<SavedLoop>,
    /// The track color as the DJ sees it, `0xRRGGBB`. Read only.
    pub color: Option<u32>,
}

/// One entry of `Serato Markers2`, also of a kind that SLKTR does not know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    name: Vec<u8>,
    body: Vec<u8>,
}

pub(super) fn millis(seconds: f64) -> u32 {
    // A cast from a float stops at the limits and turns NaN into 0.
    (seconds * 1000.0).round() as u32
}

fn seconds(millis: u32) -> f64 {
    f64::from(millis) / 1000.0
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn rgb(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]])
}

// ── Base64 ────────────────────────────────────────────────────────────────────────────────

/// Decodes base64 text. Line ends, `=` and NUL are skipped. Any other character refuses it.
pub(super) fn from_base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let (mut bits, mut held) = (0u32, 0u32);
    let mut any = false;
    for byte in text {
        let value = match *byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b'\t' | b' ' | 0 => continue,
            _ => return None,
        };
        any = true;
        bits = (bits << 6) | u32::from(value);
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
            bits &= (1 << held) - 1;
        }
    }
    // Serato can leave one character after the last full group. It stands for one more byte.
    if held == 6 {
        out.push((bits << 2) as u8);
    }
    any.then_some(out)
}

/// Base64 in lines of 72 characters, without `=`.
fn to_base64(bytes: &[u8]) -> Vec<u8> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(bytes.len() * 3 / 2);
    let mut column = 0;
    for group in bytes.chunks(3) {
        if column == LINE {
            out.push(b'\n');
            column = 0;
        }
        let part = |index: usize| u32::from(group.get(index).copied().unwrap_or(0));
        let bits = part(0) << 16 | part(1) << 8 | part(2);
        for index in 0..=group.len() {
            out.push(ALPHABET[(bits >> (18 - 6 * index) & 63) as usize]);
        }
        column += 4;
    }
    out
}

// ── Serato Markers2 ───────────────────────────────────────────────────────────────────────

/// Reads the entries. A damaged end keeps what comes before it, with a warning.
pub(super) fn read_entries(data: &[u8], warnings: &mut Vec<String>) -> Result<Vec<Entry>, String> {
    let inner = data.strip_prefix(&[1, 1]).unwrap_or(data);
    let end = inner.iter().position(|byte| *byte == 0);
    let decoded = from_base64(&inner[..end.unwrap_or(inner.len())]);
    if let Some(entries) = decoded.as_deref().and_then(|d| d.strip_prefix(&[1, 1])) {
        return Ok(split_entries(entries, warnings));
    }
    // Some programs leave out the base64 step.
    let entries = split_entries(inner, warnings);
    if entries.is_empty() {
        return Err("payload is not a list of markers".to_owned());
    }
    warnings.push("payload is not base64-encoded; parsed raw entries".to_owned());
    Ok(entries)
}

fn split_entries(mut rest: &[u8], warnings: &mut Vec<String>) -> Vec<Entry> {
    let mut entries = Vec::new();
    while !rest.is_empty() && rest[0] != 0 {
        if entries.len() == MAX_ENTRIES {
            warnings.push("payload has too many entries; ignoring the rest".to_owned());
            break;
        }
        let entry = rest.iter().position(|byte| *byte == 0).and_then(|end| {
            let size = u32::from_be_bytes(rest.get(end + 1..end + 5)?.try_into().ok()?);
            let start = end + 5;
            let stop = start.checked_add(size as usize)?;
            Some((rest[..end].to_vec(), rest.get(start..stop)?.to_vec(), stop))
        });
        let Some((name, body, stop)) = entry else {
            warnings.push("payload is cut off; ignoring the last entry".to_owned());
            break;
        };
        entries.push(Entry { name, body });
        rest = &rest[stop..];
    }
    entries
}

fn label(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|byte| *byte == 0);
    let text = String::from_utf8_lossy(&bytes[..end.unwrap_or(bytes.len())]);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// `00 index u32-ms 00 r g b 00 00 name 00`
fn cue_of(body: &[u8]) -> Option<HotCue> {
    (body.len() >= 12).then(|| HotCue {
        index: body[1],
        position_seconds: seconds(u32_at(body, 2)),
        label: label(&body[12..]),
        color: Some(rgb(&body[7..10])),
    })
}

/// `00 index u32-start-ms u32-end-ms ff ff ff ff 00 r g b 00 locked name 00`
fn loop_of(body: &[u8]) -> Option<SavedLoop> {
    if body.len() < 20 || u32_at(body, 6) <= u32_at(body, 2) {
        return None;
    }
    Some(SavedLoop {
        start: seconds(u32_at(body, 2)),
        end: seconds(u32_at(body, 6)),
        slot: Some(body[1]),
        label: label(&body[20..]),
        // Every saved loop has the same color in Serato.
        color: None,
    })
}

/// Serato stores the color of its color picker and shows a darker one.
fn shown_color(stored: u32) -> Option<u32> {
    match stored {
        NO_COLOR => None,
        0x99_99_99 => Some(0x09_09_09),
        0 => Some(0x33_33_33),
        stored if stored < 0x66_66_66 => Some(stored + 0x99_99_9A),
        stored => Some(stored - 0x66_66_66),
    }
}

/// Everything both tags say, with the older one winning, as in Serato.
pub(super) fn marks_of(
    entries: &[Entry],
    old: Option<&OldTable>,
    warnings: &mut Vec<String>,
) -> Marks {
    let mut marks = Marks::default();
    for entry in entries {
        match entry.name.as_slice() {
            b"CUE" => match cue_of(&entry.body) {
                Some(cue) if marks.cues.iter().all(|c| c.index != cue.index) => {
                    marks.cues.push(cue);
                }
                _ => warnings.push("CUE entry is damaged or repeated".to_owned()),
            },
            b"LOOP" => match loop_of(&entry.body) {
                Some(new) if marks.loops.iter().all(|l| l.slot != new.slot) => {
                    marks.loops.push(new);
                }
                _ => warnings.push("LOOP entry is damaged or repeated".to_owned()),
            },
            b"COLOR" if entry.body.len() == 4 => marks.color = shown_color(rgb(&entry.body[1..])),
            _ => {}
        }
    }
    if let Some(old) = old.filter(|old| old.is_used()) {
        old.apply(&mut marks);
    }
    marks.cues.sort_by_key(|cue| cue.index);
    marks.loops.sort_by_key(|saved| saved.slot);
    marks
}

/// The part of a name that Serato has room for.
pub(super) fn fit_label(label: &str) -> Option<String> {
    let mut text = label.replace('\0', "");
    while text.len() > MAX_LABEL {
        text.pop();
    }
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn name_bytes(label: Option<&str>) -> Vec<u8> {
    let mut bytes = label.and_then(fit_label).unwrap_or_default().into_bytes();
    bytes.push(0);
    bytes
}

pub(super) fn label_fits(label: &str) -> bool {
    label.len() <= MAX_LABEL && !label.contains('\0')
}

fn cue_body(cue: &HotCue) -> Vec<u8> {
    let mut body = vec![0, cue.index];
    body.extend(millis(cue.position_seconds).to_be_bytes());
    body.push(0);
    body.extend(&cue.color.unwrap_or(DEFAULT_CUE_COLOR).to_be_bytes()[1..]);
    body.extend([0, 0]);
    body.extend(name_bytes(cue.label.as_deref()));
    body
}

fn loop_body(saved: &SavedLoop, slot: u8, locked: u8) -> Vec<u8> {
    let mut body = vec![0, slot];
    body.extend(millis(saved.start).to_be_bytes());
    body.extend(millis(saved.end).to_be_bytes());
    body.extend([0xFF; 4]);
    body.extend(LOOP_COLOR.to_be_bytes());
    body.extend([0, locked]);
    body.extend(name_bytes(saved.label.as_deref()));
    body
}

/// Puts `marks` in place of all cues and loops. Entries of other kinds, and cues and loops that
/// did not change, stay byte for byte.
pub(super) fn replace_marks(entries: &[Entry], marks: &Marks) -> Vec<Entry> {
    let is_mark = |entry: &Entry| matches!(entry.name.as_slice(), b"CUE" | b"LOOP");
    let mut new = Vec::new();
    for cue in &marks.cues {
        let same = entries
            .iter()
            .find(|e| e.name == b"CUE" && cue_of(&e.body).as_ref() == Some(cue));
        new.push(same.cloned().unwrap_or_else(|| Entry {
            name: b"CUE".to_vec(),
            body: cue_body(cue),
        }));
    }
    for saved in &marks.loops {
        let slot = saved.slot.unwrap_or_default();
        let before = entries
            .iter()
            .find(|e| e.name == b"LOOP" && e.body.len() >= 20 && e.body[1] == slot);
        let same = before.filter(|e| loop_of(&e.body).as_ref() == Some(saved));
        let locked = before.map_or(0, |entry| entry.body[19]);
        new.push(same.cloned().unwrap_or_else(|| Entry {
            name: b"LOOP".to_vec(),
            body: loop_body(saved, slot, locked),
        }));
    }
    // Serato writes the color first and everything else after the marks.
    let first = entries.iter().position(is_mark).unwrap_or_else(|| {
        entries
            .iter()
            .take_while(|entry| entry.name == b"COLOR")
            .count()
    });
    let mut out: Vec<Entry> = entries[..first].to_vec();
    out.append(&mut new);
    out.extend(entries[first..].iter().filter(|e| !is_mark(e)).cloned());
    out
}

/// The base64 text with the entries, without the outer header.
pub(super) fn encode_entries(entries: &[Entry]) -> Vec<u8> {
    let mut inner = vec![1, 1];
    for entry in entries {
        inner.extend(&entry.name);
        inner.push(0);
        inner.extend((entry.body.len() as u32).to_be_bytes());
        inner.extend(&entry.body);
    }
    inner.push(0);
    let mut text = to_base64(&inner);
    // Serato drops the last character of an unfinished group. It only holds the end mark.
    if !inner.len().is_multiple_of(3) {
        text.pop();
    }
    text
}

/// The payload of an ID3 `GEOB` frame. `room` is the size of the payload it replaces.
pub(super) fn encode_payload(entries: &[Entry], room: usize) -> Vec<u8> {
    let mut out = vec![1, 1];
    out.extend(encode_entries(entries));
    let size = room.max(MIN_SIZE).max(out.len() + 1);
    out.resize(size, 0);
    out
}

// ── Vorbis comments ───────────────────────────────────────────────────────────────────────

const PREFIX: &[u8] = b"application/octet-stream\0\0Serato Markers2\0";

/// The payload inside a FLAC comment, which repeats the header of an ID3 `GEOB` frame.
pub(super) fn from_flac_text(text: &[u8]) -> Option<Vec<u8>> {
    from_base64(text)?.strip_prefix(PREFIX).map(<[u8]>::to_vec)
}

pub(super) fn to_flac_text(payload: &[u8]) -> Vec<u8> {
    let mut bytes = PREFIX.to_vec();
    bytes.extend(payload);
    while !bytes.len().is_multiple_of(3) {
        bytes.push(0);
    }
    to_base64(&bytes)
}

// ── Serato Markers_ ───────────────────────────────────────────────────────────────────────

/// Seven bits in each byte, with the highest bits first.
fn unpack(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .fold(0, |value, byte| value << 7 | u32::from(byte & 0x7F))
        & 0xFF_FF_FF
}

fn pack(value: u32) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| (value >> shift & 0x7F) as u8)
}

/// The table of `Serato Markers_`: five cues, nine loops, and the track color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OldTable(Vec<u8>);

impl OldTable {
    /// The latest time that fits, in milliseconds.
    pub(super) const MAX_TIME: u32 = 0xFF_FF_FF;

    pub(super) fn read(data: &[u8]) -> Result<Self, String> {
        if data.len() != OLD_SIZE || !data.starts_with(&OLD_HEADER) {
            return Err("unknown layout".to_owned());
        }
        Ok(Self(data.to_vec()))
    }

    pub(super) fn bytes(&self) -> &[u8] {
        &self.0
    }

    fn row(&self, index: usize) -> &[u8] {
        &self.0[OLD_HEADER.len() + index * OLD_ENTRY..][..OLD_ENTRY]
    }

    fn start(&self, index: usize) -> Option<u32> {
        let row = self.row(index);
        (row[0] == 0).then(|| unpack(&row[1..5]))
    }

    fn end(&self, index: usize) -> Option<u32> {
        let row = self.row(index);
        (row[5] == 0).then(|| unpack(&row[6..10]))
    }

    fn is_used(&self) -> bool {
        (0..OLD_ENTRIES).any(|index| self.start(index).is_some())
    }

    /// Overrides what `Serato Markers2` said. Names are only there.
    fn apply(&self, marks: &mut Marks) {
        for index in 0..OLD_CUES {
            let slot = index as u8;
            let known = marks.cues.iter().position(|cue| cue.index == slot);
            let Some(start) = self.start(index) else {
                if let Some(known) = known {
                    marks.cues.remove(known);
                }
                continue;
            };
            let cue = HotCue {
                index: slot,
                position_seconds: seconds(start),
                label: known.and_then(|known| marks.cues[known].label.clone()),
                color: Some(unpack(&self.row(index)[16..20])),
            };
            match known {
                Some(known) => marks.cues[known] = cue,
                None => marks.cues.push(cue),
            }
        }
        for index in OLD_CUES..OLD_ENTRIES {
            let slot = Some((index - OLD_CUES) as u8);
            let (Some(start), Some(end)) = (self.start(index), self.end(index)) else {
                continue;
            };
            if end <= start {
                continue;
            }
            let known = marks.loops.iter().position(|saved| saved.slot == slot);
            let saved = SavedLoop {
                start: seconds(start),
                end: seconds(end),
                slot,
                label: known.and_then(|known| marks.loops[known].label.clone()),
                color: None,
            };
            match known {
                Some(known) => marks.loops[known] = saved,
                None => marks.loops.push(saved),
            }
        }
    }

    /// The same table with other cues and loops. Rows that stay the same keep every byte.
    pub(super) fn with(&self, marks: &Marks) -> Self {
        let mut new = self.clone();
        for index in 0..OLD_ENTRIES {
            let is_loop = index >= OLD_CUES;
            let slot = if is_loop { index - OLD_CUES } else { index } as u8;
            let cue = marks.cues.iter().find(|cue| !is_loop && cue.index == slot);
            let saved = marks
                .loops
                .iter()
                .find(|saved| is_loop && saved.slot == Some(slot));
            let start = cue
                .map(|cue| cue.position_seconds)
                .or(saved.map(|saved| saved.start))
                .map(millis);
            let end = saved.map(|saved| millis(saved.end));
            let color = match (cue, saved) {
                (Some(cue), _) => cue.color.unwrap_or(DEFAULT_CUE_COLOR),
                (_, Some(_)) => LOOP_COLOR,
                _ => 0,
            };
            let same_color = is_loop || unpack(&self.row(index)[16..20]) == color;
            if self.start(index) == start && self.end(index) == end && same_color {
                continue;
            }
            let locked = self.row(index)[21];
            let mut row = Vec::with_capacity(OLD_ENTRY);
            for time in [start, end] {
                match time {
                    Some(time) => {
                        row.push(0);
                        row.extend(pack(time));
                    }
                    None => row.extend(OLD_UNSET),
                }
            }
            row.extend(OLD_FILLER);
            row.extend(pack(color));
            // An empty loop row keeps its kind, an empty cue row does not.
            row.push(match (is_loop, start) {
                (true, _) => 3,
                (false, Some(_)) => 1,
                (false, None) => 0,
            });
            row.push(if start.is_some() { locked } else { 0 });
            let at = OLD_HEADER.len() + index * OLD_ENTRY;
            new.0[at..at + OLD_ENTRY].copy_from_slice(&row);
        }
        new
    }
}

#[cfg(test)]
pub(super) fn test_base64(bytes: &[u8]) -> Vec<u8> {
    to_base64(bytes)
}

#[cfg(test)]
pub(super) fn test_entry(name: &[u8], body: &[u8]) -> Entry {
    Entry {
        name: name.to_vec(),
        body: body.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_older_table_packs_times_and_colors_as_documented() {
        assert_eq!(pack(0xCC_00_00), [0x06, 0x30, 0, 0]);
        assert_eq!(pack(0xCC_88_00), [0x06, 0x32, 0x10, 0]);
        assert_eq!(pack(0x00_00_CC), [0, 0, 1, 0x4C]);
        assert_eq!(pack(NO_COLOR), [7, 0x7F, 0x7F, 0x7F]);
        for value in [0, 1, 0x7F, 0x80, 218_712, 0xAB_CD_EF, OldTable::MAX_TIME] {
            assert_eq!(unpack(&pack(value)), value);
        }
    }

    #[test]
    fn base64_reads_back_at_every_length() {
        let bytes: Vec<u8> = (0..200u8).collect();
        for size in 1..bytes.len() {
            let text = to_base64(&bytes[..size]);
            assert!(text.split(|b| *b == b'\n').all(|line| line.len() <= LINE));
            assert_eq!(from_base64(&text).unwrap(), &bytes[..size]);
        }
        assert_eq!(to_base64(b"SLKTR"), b"U0xLVFI");
        assert_eq!(from_base64(b"!"), None);
    }

    #[test]
    fn other_entries_and_unchanged_marks_keep_their_bytes() {
        let entry = |name: &[u8], body: &[u8]| Entry {
            name: name.to_vec(),
            body: body.to_vec(),
        };
        let cue = |index, at| HotCue {
            index,
            position_seconds: at,
            label: Some("Río".into()),
            color: Some(0x12_34_56),
        };
        let mut odd = cue_body(&cue(1, 2.5));
        odd[10] = 9;
        let old = vec![
            entry(b"COLOR", &[0, 0x99, 0xFF, 0x99]),
            entry(b"CUE", &cue_body(&cue(0, 1.0))),
            entry(b"CUE", &odd),
            entry(b"FLIP", &[1, 2, 3]),
            entry(b"BPMLOCK", &[1]),
        ];
        let marks = Marks {
            cues: vec![cue(0, 9.0), cue(1, 2.5)],
            loops: vec![SavedLoop {
                start: 4.0,
                end: 8.0,
                slot: Some(0),
                label: None,
                color: None,
            }],
            color: None,
        };
        let new = replace_marks(&old, &marks);
        let names: Vec<_> = new.iter().map(|e| e.name.as_slice()).collect();
        let expected: [&[u8]; 6] = [b"COLOR", b"CUE", b"CUE", b"LOOP", b"FLIP", b"BPMLOCK"];
        assert_eq!(names, expected);
        assert_eq!(new[2].body, odd);
        let mut warnings = Vec::new();
        let back = read_entries(&encode_payload(&new, 0), &mut warnings).unwrap();
        assert_eq!(back, new);
        let read = marks_of(&back, None, &mut warnings);
        assert_eq!((read.cues, read.loops), (marks.cues, marks.loops));
        assert_eq!(read.color, Some(0x33_99_33));
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}
