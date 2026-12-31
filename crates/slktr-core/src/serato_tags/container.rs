//! Changes only the Serato markers of an MP3, AIFF, FLAC or Ogg Vorbis file.
//!
//! A tag library writes the whole tag again, and that can change pictures, comments and tags it
//! does not know. This code instead copies every other byte from the old file. It only accepts
//! layouts that it understands completely, and refuses the rest.

use super::marks::{Entry, OldTable, encode_entries, encode_payload, from_flac_text, to_flac_text};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::ops::Range;

/// The largest tag that is held in memory.
const MAX_TAG: u64 = 64 << 20;
/// Free space after a tag that had to grow.
const SPARE: usize = 1024;
const MARKERS2: &str = "Serato Markers2";
const MARKERS_OLD: &str = "Serato Markers_";
const FLAC_KEY: &str = "SERATO_MARKERS_V2";
const OGG_KEY: &str = "SERATO_MARKERS2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Mp3,
    Aiff,
    Flac,
    OggVorbis,
}

/// Something that has to be the same in the new file, with a name that says what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Kept {
    name: [u8; 4],
    data: Piece,
}

/// A part of a file: a range of an existing one, or new bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Piece {
    Range(Range<u64>),
    Bytes(Vec<u8>),
}

/// A file that was understood completely.
pub(super) struct Layout {
    size: u64,
    /// The payload of `Serato Markers2`, without the wrapping of the container.
    pub(super) markers: Option<Vec<u8>>,
    /// The payload of `Serato Markers_`.
    pub(super) old: Option<Vec<u8>>,
    pub(super) kept: Vec<Kept>,
    shape: Shape,
}

enum Shape {
    Id3(Id3),
    Aiff {
        id3: Id3,
        /// The chunk with the tag, or the end of the file.
        chunk: Range<u64>,
    },
    Flac {
        blocks: Vec<(u8, Range<u64>)>,
        comments: Comments,
        audio: Range<u64>,
    },
    Ogg {
        comments: Comments,
        /// The comment packet after its last comment.
        after: Vec<u8>,
        setup: Vec<u8>,
        /// The pages with the comments and the setup.
        header: Range<u64>,
        serial: [u8; 4],
        pages: Vec<Page>,
        first_audio_page: u32,
    },
}

struct Id3 {
    version: u8,
    revision: u8,
    /// The size of the frames and padding, or `None` if there is no tag yet.
    room: Option<usize>,
    end: u64,
    frames: Vec<Frame>,
}

struct Frame {
    bytes: Vec<u8>,
    /// Where the payload starts, for the two frames with Serato markers.
    marks: Option<(usize, bool)>,
}

struct Comments {
    vendor: Vec<u8>,
    list: Vec<Vec<u8>>,
    marks: Option<usize>,
}

struct Page {
    head: Vec<u8>,
    data: Range<u64>,
}

struct Source<'a> {
    file: &'a File,
    size: u64,
}

impl Source<'_> {
    fn read(&self, range: Range<u64>) -> Result<Vec<u8>, String> {
        let size = range.end.checked_sub(range.start);
        let Some(size) = size.filter(|_| range.end <= self.size) else {
            return Err("the file is cut off".to_owned());
        };
        if size > MAX_TAG {
            return Err("a tag is larger than 64 MB".to_owned());
        }
        let mut bytes = vec![0; size as usize];
        let mut file = self.file;
        file.seek(SeekFrom::Start(range.start))
            .and_then(|_| file.read_exact(&mut bytes))
            .map_err(|error| error.to_string())?;
        Ok(bytes)
    }
}

fn kept(name: [u8; 4], range: Range<u64>) -> Kept {
    Kept {
        name,
        data: Piece::Range(range),
    }
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

impl Layout {
    pub(super) fn read(file: &File, kind: Kind) -> Result<Self, String> {
        let size = file.metadata().map_err(|error| error.to_string())?.len();
        let source = Source { file, size };
        match kind {
            Kind::Mp3 => read_mp3(&source),
            Kind::Aiff => read_aiff(&source),
            Kind::Flac => read_flac(&source),
            Kind::OggVorbis => read_ogg(&source),
        }
    }

    /// The parts of a file that has these markers and is otherwise the same.
    pub(super) fn with(
        &self,
        file: &File,
        entries: &[Entry],
        old: Option<&OldTable>,
    ) -> Result<Vec<Piece>, String> {
        let room = self.markers.as_ref().map_or(0, Vec::len);
        let payload = encode_payload(entries, room);
        match &self.shape {
            Shape::Id3(id3) => Ok(vec![
                Piece::Bytes(id3.with(&payload, old)?),
                Piece::Range(id3.end..self.size),
            ]),
            Shape::Aiff { id3, chunk } => {
                let tag = id3.with(&payload, old)?;
                let mut new = b"ID3 ".to_vec();
                new.extend((tag.len() as u32).to_be_bytes());
                new.extend(&tag);
                if !tag.len().is_multiple_of(2) {
                    new.push(0);
                }
                let size = self.size - (chunk.end - chunk.start) + new.len() as u64 - 8;
                let size = u32::try_from(size).map_err(|_| "the file would be too large")?;
                Ok(vec![
                    Piece::Range(0..4),
                    Piece::Bytes(size.to_be_bytes().to_vec()),
                    Piece::Range(8..chunk.start),
                    Piece::Bytes(new),
                    Piece::Range(chunk.end..self.size),
                ])
            }
            Shape::Flac {
                blocks,
                comments,
                audio,
            } => {
                let text = to_flac_text(&payload);
                let list = comments.with(FLAC_KEY, &text);
                let size = list.len() as u32;
                if size > 0xFF_FF_FF {
                    return Err("the comments would be too large".to_owned());
                }
                let mut pieces = vec![Piece::Range(0..4)];
                let new = blocks.iter().all(|(kind, _)| *kind != FLAC_COMMENTS);
                let count = blocks.len() + usize::from(new);
                let mut push = |kind: u8, size: u32, body: Piece| {
                    let last = u8::from(pieces.len() / 2 + 1 == count) << 7;
                    let mut head = size.to_be_bytes();
                    head[0] = kind | last;
                    pieces.push(Piece::Bytes(head.to_vec()));
                    pieces.push(body);
                };
                for (index, (kind, range)) in blocks.iter().enumerate() {
                    if *kind == FLAC_COMMENTS {
                        push(FLAC_COMMENTS, size, Piece::Bytes(list.clone()));
                    } else {
                        let size = (range.end - range.start) as u32;
                        push(*kind, size, Piece::Range(range.clone()));
                    }
                    if new && index == 0 {
                        push(FLAC_COMMENTS, size, Piece::Bytes(list.clone()));
                    }
                }
                pieces.push(Piece::Range(audio.clone()));
                Ok(pieces)
            }
            Shape::Ogg {
                comments,
                after,
                setup,
                header,
                serial,
                pages,
                first_audio_page,
            } => {
                let mut packet = b"\x03vorbis".to_vec();
                packet.extend(comments.with(OGG_KEY, &encode_entries(entries)));
                packet.extend(after);
                let (new, next) = header_pages(&[&packet, setup], *serial);
                let mut pieces = vec![Piece::Range(0..header.start), Piece::Bytes(new)];
                if next == *first_audio_page {
                    pieces.push(Piece::Range(header.end..self.size));
                    return Ok(pieces);
                }
                let source = Source {
                    file,
                    size: self.size,
                };
                for (number, page) in (next..).zip(pages) {
                    let mut head = page.head.clone();
                    head[18..22].copy_from_slice(&number.to_le_bytes());
                    head[22..26].fill(0);
                    let sum = checksum(checksum(0, &head), &source.read(page.data.clone())?);
                    head[22..26].copy_from_slice(&sum.to_le_bytes());
                    pieces.push(Piece::Bytes(head));
                    pieces.push(Piece::Range(page.data.clone()));
                }
                Ok(pieces)
            }
        }
    }
}

pub(super) fn write(file: &File, pieces: &[Piece], out: &mut impl Write) -> io::Result<()> {
    let mut file = file;
    for piece in pieces {
        match piece {
            Piece::Bytes(bytes) => out.write_all(bytes)?,
            Piece::Range(range) => {
                file.seek(SeekFrom::Start(range.start))?;
                let size = range.end - range.start;
                if io::copy(&mut file.take(size), out)? != size {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
            }
        }
    }
    Ok(())
}

/// Whether everything apart from the Serato markers has the same bytes in the same order.
pub(super) fn same_rest(
    (old_file, old): (&File, &Layout),
    (new_file, new): (&File, &Layout),
    cancelled: &dyn Fn() -> bool,
) -> Result<bool, String> {
    const STEP: u64 = 1 << 20;
    if old.kept.len() != new.kept.len() {
        return Ok(false);
    }
    let old_file = Source {
        file: old_file,
        size: old.size,
    };
    let new_file = Source {
        file: new_file,
        size: new.size,
    };
    for (old, new) in old.kept.iter().zip(&new.kept) {
        let (Piece::Range(a), Piece::Range(b)) = (&old.data, &new.data) else {
            if old != new {
                return Ok(false);
            }
            continue;
        };
        if old.name != new.name || a.end - a.start != b.end - b.start {
            return Ok(false);
        }
        let mut done = 0;
        while done < a.end - a.start {
            if cancelled() {
                return Err("stopped".to_owned());
            }
            let step = STEP.min(a.end - a.start - done);
            let part = |range: &Range<u64>| range.start + done..range.start + done + step;
            if old_file.read(part(a))? != new_file.read(part(b))? {
                return Ok(false);
            }
            done += step;
        }
    }
    Ok(true)
}

// ── ID3v2 ─────────────────────────────────────────────────────────────────────────────────

/// Seven bits in each byte.
fn syncsafe(bytes: &[u8]) -> Option<usize> {
    bytes[..4]
        .iter()
        .try_fold(0, |size, byte| {
            (*byte < 0x80).then_some(size << 7 | u32::from(*byte))
        })
        .map(|size| size as usize)
}

fn to_syncsafe(size: usize) -> Option<[u8; 4]> {
    (size < 1 << 28).then(|| [21, 14, 7, 0].map(|shift| (size >> shift & 0x7F) as u8))
}

/// The end of a text and of its end mark.
fn text_end(bytes: &[u8], wide: bool) -> Option<(usize, usize)> {
    if wide {
        let end = bytes
            .as_chunks()
            .0
            .iter()
            .position(|pair| *pair == [0u8, 0])?
            * 2;
        Some((end, end + 2))
    } else {
        let end = bytes.iter().position(|byte| *byte == 0)?;
        Some((end, end + 1))
    }
}

/// The description of a `GEOB` body, and where its payload starts.
fn object_of(body: &[u8]) -> Option<(String, usize)> {
    let wide = match body.first()? {
        0 | 3 => false,
        1 | 2 => true,
        _ => return None,
    };
    let mut at = 1;
    at += text_end(&body[at..], false)?.1;
    at += text_end(&body[at..], wide)?.1;
    let (end, next) = text_end(&body[at..], wide)?;
    let text = &body[at..at + end];
    // Every name that matters is plain ASCII, so the byte order and the mark do not.
    let name = text
        .iter()
        .filter(|byte| !wide || !matches!(byte, 0 | 0xFE | 0xFF))
        .map(|byte| char::from(*byte))
        .collect();
    Some((name, at + next))
}

impl Id3 {
    fn new(at: u64) -> Self {
        Self {
            version: 3,
            revision: 0,
            room: None,
            end: at,
            frames: Vec::new(),
        }
    }

    /// Reads the tag at `at`, which must start with `ID3`.
    fn read(source: &Source, at: u64, kept: &mut Vec<Kept>) -> Result<Self, String> {
        let head = source.read(at..at + 10)?;
        if !head.starts_with(b"ID3") {
            return Err("the ID3 tag is damaged".to_owned());
        }
        let (version, revision) = (head[3], head[4]);
        if !matches!(version, 3 | 4) {
            return Err("only ID3 versions 2.3 and 2.4 can be changed safely".to_owned());
        }
        if head[5] != 0 {
            return Err("the ID3 tag uses a rare layout".to_owned());
        }
        let size = syncsafe(&head[6..]).ok_or("the ID3 tag is damaged")?;
        let body = source.read(at + 10..at + 10 + size as u64)?;
        kept.push(Kept {
            name: *b"ID3v",
            data: Piece::Bytes(vec![version, revision]),
        });
        let mut frames = Vec::new();
        let mut next = 0;
        while next < size && body[next] != 0 {
            let damaged = || "the ID3 tag has a damaged frame".to_owned();
            let head = body.get(next..next + 10).ok_or_else(damaged)?;
            let named = |byte: &u8| byte.is_ascii_uppercase() || byte.is_ascii_digit();
            if !head[..4].iter().all(named) {
                return Err(damaged());
            }
            let size = if version == 4 {
                syncsafe(&head[4..]).ok_or_else(damaged)?
            } else {
                be32(&head[4..]) as usize
            };
            let end = next.checked_add(10 + size).ok_or_else(damaged)?;
            let bytes = body.get(next..end).ok_or_else(damaged)?;
            let mut marks = None;
            // A frame with format flags starts with other data, or is packed.
            let plain = head[9] == 0;
            if head.starts_with(b"GEOB") && plain {
                let (name, start) = object_of(&bytes[10..]).ok_or_else(damaged)?;
                marks = match name.as_str() {
                    MARKERS2 => Some((10 + start, false)),
                    MARKERS_OLD => Some((10 + start, true)),
                    _ => None,
                };
            } else if head.starts_with(b"GEOB") {
                return Err("the ID3 tag has a packed object".to_owned());
            }
            if marks.is_none() {
                let start = at + 10 + next as u64;
                let name = [head[0], head[1], head[2], head[3]];
                let range = start..start + bytes.len() as u64;
                kept.push(Kept {
                    name,
                    data: Piece::Range(range),
                });
            }
            frames.push(Frame {
                bytes: bytes.to_vec(),
                marks,
            });
            next = end;
        }
        if body[next.min(size)..].iter().any(|byte| *byte != 0) {
            return Err("the ID3 tag has unknown data after its last frame".to_owned());
        }
        Ok(Self {
            version,
            revision,
            room: Some(size),
            end: at + 10 + size as u64,
            frames,
        })
    }

    fn payload(&self, old: bool) -> Result<Option<Vec<u8>>, String> {
        let mut found = self
            .frames
            .iter()
            .filter_map(|frame| Some((frame, frame.marks?)))
            .filter(|(_, (_, is_old))| *is_old == old)
            .map(|(frame, (start, _))| frame.bytes[start..].to_vec());
        let first = found.next();
        if found.next().is_some() {
            return Err("the file has Serato markers twice".to_owned());
        }
        Ok(first)
    }

    fn frame(&self, body: &[&[u8]]) -> Result<Vec<u8>, String> {
        let size: usize = body.iter().map(|part| part.len()).sum();
        let size = if self.version == 4 {
            to_syncsafe(size).ok_or("the ID3 tag would be too large")?
        } else {
            (size as u32).to_be_bytes()
        };
        let mut frame = b"GEOB".to_vec();
        frame.extend(size);
        frame.extend([0, 0]);
        for part in body {
            frame.extend(*part);
        }
        Ok(frame)
    }

    fn with(&self, payload: &[u8], old: Option<&OldTable>) -> Result<Vec<u8>, String> {
        let mut frames = Vec::new();
        let mut written = false;
        for frame in &self.frames {
            let (start, new) = match (frame.marks, old) {
                (Some((start, false)), _) => {
                    written = true;
                    (start, payload)
                }
                (Some((start, true)), Some(old)) => (start, old.bytes()),
                _ => {
                    frames.extend(&frame.bytes);
                    continue;
                }
            };
            let mut new = self.frame(&[&frame.bytes[10..start], new])?;
            new[8..10].copy_from_slice(&frame.bytes[8..10]);
            frames.extend(new);
        }
        if !written {
            let head = b"\0application/octet-stream\0\0Serato Markers2\0";
            frames.extend(self.frame(&[head, payload])?);
        }
        let room = match self.room {
            Some(room) if frames.len() <= room => room,
            _ => (frames.len() + SPARE).next_multiple_of(2),
        };
        let mut tag = b"ID3".to_vec();
        tag.extend([self.version, self.revision, 0]);
        tag.extend(to_syncsafe(room).ok_or("the ID3 tag would be too large")?);
        tag.extend(frames);
        tag.resize(10 + room, 0);
        Ok(tag)
    }
}

fn read_mp3(source: &Source) -> Result<Layout, String> {
    let size = source.size;
    let start = source.read(0..10.min(size))?;
    let mut parts = Vec::new();
    let id3 = if start.starts_with(b"ID3") {
        Id3::read(source, 0, &mut parts)?
    } else {
        // A new tag in front would hide the title in an older tag at the end.
        let tail = source.read(size.saturating_sub(160)..size)?;
        let old_tag = tail.len() >= 128 && tail[tail.len() - 128..].starts_with(b"TAG");
        let ape = tail.windows(8).any(|text| text == b"APETAGEX");
        if old_tag || ape {
            return Err("the file has only an older kind of tag".to_owned());
        }
        parts.push(Kept {
            name: *b"ID3v",
            data: Piece::Bytes(vec![3, 0]),
        });
        Id3::new(0)
    };
    let sync = source.read(id3.end..(id3.end + 3).min(size))?;
    if sync == b"ID3" {
        return Err("the file has two ID3 tags".to_owned());
    }
    // Junk is common here, but a changed offset could then change how players find the start.
    if sync.len() < 3 || sync[0] != 0xFF || sync[1] & 0xE0 != 0xE0 {
        return Err("the audio does not start right after the tag".to_owned());
    }
    parts.push(kept(*b"MPEG", id3.end..size));
    Ok(Layout {
        size,
        markers: id3.payload(false)?,
        old: id3.payload(true)?,
        kept: parts,
        shape: Shape::Id3(id3),
    })
}

/// The number of samples that the header of an AIFF file promises, for all channels together.
pub(super) fn aiff_samples(file: &File) -> Option<u64> {
    let size = file.metadata().ok()?.len();
    let source = Source { file, size };
    let mut at = 12;
    while at + 8 <= size {
        let head = source.read(at..at + 8).ok()?;
        let length = u64::from(be32(&head[4..]));
        if head.starts_with(b"COMM") {
            let common = source.read(at + 8..at + 14).ok()?;
            let channels = u64::from(be32(&[0, 0, common[0], common[1]]));
            return Some(channels * u64::from(be32(&common[2..])));
        }
        at += 8 + length + length % 2;
    }
    None
}

fn read_aiff(source: &Source) -> Result<Layout, String> {
    let size = source.size;
    let head = source.read(0..12)?;
    if !head.starts_with(b"FORM") || !matches!(&head[8..], b"AIFF" | b"AIFC") {
        return Err("the file is not AIFF".to_owned());
    }
    if u64::from(be32(&head[4..])) + 8 != size {
        return Err("the file is cut off or has unknown data at its end".to_owned());
    }
    let mut parts = vec![kept(*b"FORM", 8..12)];
    let mut tag = None;
    let mut at = 12;
    while at < size {
        let head = source.read(at..at + 8)?;
        let name = [head[0], head[1], head[2], head[3]];
        let length = u64::from(be32(&head[4..]));
        let end = at + 8 + length + length % 2;
        if end > size {
            return Err("the file is cut off".to_owned());
        }
        if name.eq_ignore_ascii_case(b"ID3 ") {
            if &name != b"ID3 " || tag.is_some() {
                return Err("the file has two or unusual ID3 tags".to_owned());
            }
            let id3 = Id3::read(source, at + 8, &mut parts)?;
            if id3.end != at + 8 + length {
                return Err("the ID3 tag does not fill its place".to_owned());
            }
            tag = Some((id3, at..end));
        } else {
            parts.push(kept(name, at..end));
        }
        at = end;
    }
    let (id3, chunk) = tag.unwrap_or_else(|| {
        parts.push(Kept {
            name: *b"ID3v",
            data: Piece::Bytes(vec![3, 0]),
        });
        (Id3::new(size), size..size)
    });
    Ok(Layout {
        size,
        markers: id3.payload(false)?,
        old: id3.payload(true)?,
        kept: parts,
        shape: Shape::Aiff { id3, chunk },
    })
}

// ── Vorbis comments ───────────────────────────────────────────────────────────────────────

const FLAC_COMMENTS: u8 = 4;

impl Comments {
    /// Reads the comments and returns how many bytes they take.
    fn read(bytes: &[u8], key: &str) -> Result<(Self, usize), String> {
        let size = le32(part(bytes, 0, 4)?) as usize;
        let vendor = part(bytes, 4, size)?.to_vec();
        let mut at = 4 + size;
        let count = le32(part(bytes, at, 4)?);
        at += 4;
        let (mut list, mut marks) = (Vec::new(), None);
        for index in 0..count as usize {
            let size = le32(part(bytes, at, 4)?) as usize;
            let comment = part(bytes, at + 4, size)?;
            at += 4 + size;
            let name = comment.split(|byte| *byte == b'=').next();
            if name.is_some_and(|name| name.eq_ignore_ascii_case(key.as_bytes()))
                && (marks.replace(index).is_some() || name.map(<[u8]>::len) == Some(comment.len()))
            {
                return Err("the Serato markers are there twice or damaged".to_owned());
            }
            list.push(comment.to_vec());
        }
        Ok((
            Self {
                vendor,
                list,
                marks,
            },
            at,
        ))
    }

    fn keep(&self, parts: &mut Vec<Kept>) {
        let mut push = |name: &[u8; 4], bytes: &Vec<u8>| {
            parts.push(Kept {
                name: *name,
                data: Piece::Bytes(bytes.clone()),
            });
        };
        push(b"VEND", &self.vendor);
        for (index, comment) in self.list.iter().enumerate() {
            if self.marks != Some(index) {
                push(b"COMM", comment);
            }
        }
    }

    /// The text of the marker comment.
    fn text(&self) -> Option<&[u8]> {
        let comment = &self.list[self.marks?];
        let equals = comment.iter().position(|byte| *byte == b'=')?;
        Some(&comment[equals + 1..])
    }

    fn with(&self, key: &str, text: &[u8]) -> Vec<u8> {
        let mut list = self.list.clone();
        let new = [key.as_bytes(), b"=", text].concat();
        match self.marks {
            Some(index) => list[index] = new,
            None => list.push(new),
        }
        let mut out = Vec::new();
        let mut push = |bytes: &[u8]| {
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend(bytes);
        };
        push(&self.vendor);
        let count = 4 + self.vendor.len();
        list.iter().for_each(|comment| push(comment));
        let size = (list.len() as u32).to_le_bytes();
        out.splice(count..count, size);
        out
    }
}

fn part(bytes: &[u8], at: usize, size: usize) -> Result<&[u8], String> {
    at.checked_add(size)
        .and_then(|end| bytes.get(at..end))
        .ok_or_else(|| "the comments are cut off".to_owned())
}

fn read_flac(source: &Source) -> Result<Layout, String> {
    if source.read(0..4)? != b"fLaC" {
        return Err("the file does not start as FLAC".to_owned());
    }
    let (mut blocks, mut parts) = (Vec::new(), Vec::new());
    let mut found = None;
    let mut at = 4;
    loop {
        let head = source.read(at..at + 4)?;
        let kind = head[0] & 0x7F;
        let range = at + 4..at + 4 + u64::from(be32(&head) & 0xFF_FF_FF);
        if range.end > source.size || kind == 0x7F || (kind == 0) != blocks.is_empty() {
            return Err("the FLAC header is damaged".to_owned());
        }
        if kind == FLAC_COMMENTS {
            let bytes = source.read(range.clone())?;
            let (comments, used) = Comments::read(&bytes, FLAC_KEY)?;
            if used != bytes.len() || found.is_some() {
                return Err("the FLAC comments have an unusual layout".to_owned());
            }
            found = Some(comments);
        } else {
            parts.push(kept([b'B', b'L', b'K', kind], range.clone()));
        }
        at = range.end;
        blocks.push((kind, range));
        if head[0] & 0x80 != 0 {
            break;
        }
    }
    let sync = source.read(at..(at + 2).min(source.size))?;
    if sync.len() < 2 || sync[0] != 0xFF || sync[1] & 0xFE != 0xF8 {
        return Err("the audio does not start after the FLAC header".to_owned());
    }
    let comments = found.unwrap_or(Comments {
        vendor: Vec::new(),
        list: Vec::new(),
        marks: None,
    });
    comments.keep(&mut parts);
    parts.push(kept(*b"FLAC", at..source.size));
    let markers = match comments.text() {
        Some(text) => Some(from_flac_text(text).ok_or("the Serato markers are damaged")?),
        None => None,
    };
    Ok(Layout {
        size: source.size,
        markers,
        old: None,
        kept: parts,
        shape: Shape::Flac {
            blocks,
            comments,
            audio: at..source.size,
        },
    })
}

// ── Ogg ───────────────────────────────────────────────────────────────────────────────────

const CRC: [u32; 256] = {
    let mut table = [0; 256];
    let mut index = 0;
    while index < 256 {
        let mut value = (index as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            let carry = value >> 31;
            value = (value << 1) ^ (carry * 0x04C1_1DB7);
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
};

fn checksum(start: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(start, |sum, byte| {
        sum << 8 ^ CRC[(sum >> 24) as usize ^ usize::from(*byte)]
    })
}

/// Puts whole packets on pages from number 1, and returns the number of the page after them.
fn header_pages(packets: &[&[u8]], serial: [u8; 4]) -> (Vec<u8>, u32) {
    // The size of each segment, and whether a packet ends with it.
    let mut segments = Vec::new();
    for packet in packets {
        segments.extend(std::iter::repeat_n((255u8, false), packet.len() / 255));
        segments.push(((packet.len() % 255) as u8, true));
    }
    let data = packets.concat();
    let (mut out, mut number, mut at) = (Vec::new(), 1u32, 0);
    let mut continued = false;
    for page in segments.chunks(255) {
        let size: usize = page.iter().map(|(size, _)| usize::from(*size)).sum();
        // A page on which no packet ends has no position.
        let position = if page.iter().any(|(_, end)| *end) {
            0
        } else {
            u64::MAX
        };
        let mut new = b"OggS\0".to_vec();
        new.push(u8::from(continued));
        new.extend(position.to_le_bytes());
        new.extend(serial);
        new.extend(number.to_le_bytes());
        new.extend([0; 4]);
        new.push(page.len() as u8);
        new.extend(page.iter().map(|(size, _)| *size));
        new.extend(&data[at..at + size]);
        let sum = checksum(0, &new);
        new[22..26].copy_from_slice(&sum.to_le_bytes());
        out.extend(new);
        at += size;
        number += 1;
        continued = page.last().is_some_and(|(_, end)| !end);
    }
    (out, number)
}

fn read_ogg(source: &Source) -> Result<Layout, String> {
    let mut pages: Vec<Page> = Vec::new();
    let mut at = 0;
    let mut ended = false;
    while at < source.size {
        let mut head = source.read(at..at + 27)?;
        let table = at + 27..at + 27 + u64::from(head[26]);
        if !head.starts_with(b"OggS\0") {
            return Err("the Ogg file has unknown data between its pages".to_owned());
        }
        head.extend(source.read(table.clone())?);
        let size: u64 = head[27..].iter().map(|size| u64::from(*size)).sum();
        let data = table.end..table.end + size;
        let mut blank = head.clone();
        blank[22..26].fill(0);
        let sum = checksum(checksum(0, &blank), &source.read(data.clone())?);
        if sum != le32(&head[22..]) {
            return Err("the Ogg file has a damaged page".to_owned());
        }
        let same_stream = pages.first().is_none_or(|p| p.head[14..18] == head[14..18]);
        let is_first = head[5] & 2 != 0;
        let number = le32(&head[18..]) as usize;
        if !same_stream || is_first != pages.is_empty() || ended || number != pages.len() {
            return Err("the Ogg file holds more than one stream or misses pages".to_owned());
        }
        ended = head[5] & 4 != 0;
        at = data.end;
        pages.push(Page { head, data });
    }
    let first = pages.first().ok_or("the Ogg file is empty")?;
    let identification = source.read(first.data.clone())?;
    if !identification.starts_with(b"\x01vorbis") || first.head[27..] != [30] {
        return Err("only Ogg files with Vorbis audio can be changed".to_owned());
    }
    // The comments and the setup are two packets, and the audio starts on a new page.
    let mut packets = vec![Vec::new()];
    let mut header = 0;
    for page in &pages[1..] {
        header += 1;
        let data = source.read(page.data.clone())?;
        let mut from = 0;
        for size in &page.head[27..] {
            let to = from + usize::from(*size);
            let packet = packets.last_mut().ok_or("the Ogg header is damaged")?;
            packet.extend(&data[from..to]);
            from = to;
            if *size < 255 {
                packets.push(Vec::new());
            }
        }
        let held: usize = packets.iter().map(Vec::len).sum();
        if packets.len() > 2 || held as u64 > MAX_TAG {
            break;
        }
    }
    let [comment, setup, rest] = packets.as_slice() else {
        return Err("the Ogg header has an unusual layout".to_owned());
    };
    if !comment.starts_with(b"\x03vorbis") || !setup.starts_with(b"\x05vorbis") || !rest.is_empty()
    {
        return Err("the Ogg header has an unusual layout".to_owned());
    }
    let (comments, used) = Comments::read(&comment[7..], OGG_KEY)?;
    let after = comment[7 + used..].to_vec();
    let start = pages[1].head_start();
    let header_range = start..pages[header].data.end;
    let serial = [0, 1, 2, 3].map(|index| first.head[14 + index]);
    let audio: Vec<Page> = pages.drain(header + 1..).collect();
    if audio.is_empty() {
        return Err("the Ogg file has no audio".to_owned());
    }

    let mut parts = vec![kept(*b"IDEN", 0..start)];
    comments.keep(&mut parts);
    for bytes in [&after, setup] {
        parts.push(Kept {
            name: *b"HEAD",
            data: Piece::Bytes(bytes.clone()),
        });
    }
    for page in &audio {
        // All of a page except its number and checksum, which depend on the pages before it.
        let start = page.head_start();
        parts.push(kept(*b"PAGE", start..start + 18));
        parts.push(kept(*b"DATA", start + 26..page.data.end));
    }
    Ok(Layout {
        size: source.size,
        markers: comments.text().map(<[u8]>::to_vec),
        old: None,
        kept: parts,
        shape: Shape::Ogg {
            after,
            setup: setup.clone(),
            comments,
            header: header_range,
            serial,
            pages: audio,
            first_audio_page: header as u32 + 1,
        },
    })
}

impl Page {
    fn head_start(&self) -> u64 {
        self.data.start - self.head.len() as u64
    }
}
