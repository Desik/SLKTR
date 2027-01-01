//! The WAVE and RF64 layout of a take (EBU Tech 3306).
//!
//! ```text
//! RIFF|RF64, size, WAVE
//! JUNK|ds64 (28 bytes)   reserved, so that a stereo take can grow past 4 GB in place
//! fmt, fact, slkt (take ID), data
//! ```
//!
//! A stereo take starts as plain WAVE. Every other channel count is RF64 from the first header.

use super::TakeFormat;
use std::io::{self, Read, Seek, SeekFrom, Write};

/// In a 32-bit size field this means "see ds64".
const SENTINEL: u32 = u32::MAX;
const DS64_BYTES: u32 = 28;
const BUFFER_BYTES: usize = 64 * 1024;
/// More chunks than this in front of the audio is not a take.
const MAX_CHUNKS: usize = 64;
const TAG_FLOAT: u16 = 3;
const TAG_EXTENSIBLE: u16 = 0xFFFE;
const FLOAT_GUID: [u8; 16] = [
    0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

/// What the header of a take says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WavInfo {
    pub format: TakeFormat,
    /// Where the first sample is.
    pub data_offset: u64,
    /// As declared. The file can hold less or more after a crash.
    pub data_bytes: u64,
    pub rf64: bool,
    pub take_id: Option<[u8; 16]>,
}

fn invalid() -> String {
    "The file is not a complete recording.".into()
}

fn read_array<const N: usize>(reader: &mut impl Read) -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    reader.read_exact(&mut bytes).map_err(|_| invalid())?;
    Ok(bytes)
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// Reads a float WAVE or RF64 header. Only fixed-size pieces are read, whatever the file says.
pub fn read_header<R: Read + Seek>(reader: &mut R) -> Result<WavInfo, String> {
    reader.seek(SeekFrom::Start(0)).map_err(|_| invalid())?;
    let start: [u8; 12] = read_array(reader)?;
    let rf64 = match &start[..4] {
        b"RIFF" => false,
        b"RF64" => true,
        _ => return Err(invalid()),
    };
    if &start[8..] != b"WAVE" {
        return Err(invalid());
    }
    let mut position = 12_u64;
    let mut format = None;
    let mut take_id = None;
    let mut long_data_bytes = None;
    for _ in 0..MAX_CHUNKS {
        reader
            .seek(SeekFrom::Start(position))
            .map_err(|_| invalid())?;
        let head: [u8; 8] = read_array(reader)?;
        let size = u32_at(&head, 4);
        let body = position + 8;
        match &head[..4] {
            b"ds64" if size >= DS64_BYTES => {
                let ds64: [u8; 28] = read_array(reader)?;
                let mut data = [0; 8];
                data.copy_from_slice(&ds64[8..16]);
                long_data_bytes = Some(u64::from_le_bytes(data));
            }
            b"fmt " if size >= 16 => format = Some(read_format(reader, size)?),
            b"slkt" if size == 16 => take_id = Some(read_array::<16>(reader)?),
            b"data" => {
                let data_bytes = if rf64 && size == SENTINEL {
                    long_data_bytes.ok_or_else(invalid)?
                } else {
                    u64::from(size)
                };
                return Ok(WavInfo {
                    format: format.ok_or_else(invalid)?,
                    data_offset: body,
                    data_bytes,
                    rf64,
                    take_id,
                });
            }
            _ => {}
        }
        // Chunks start on even offsets.
        position = body
            .checked_add(u64::from(size) + u64::from(size & 1))
            .ok_or_else(invalid)?;
    }
    Err(invalid())
}

fn read_format(reader: &mut impl Read, size: u32) -> Result<TakeFormat, String> {
    let mut fmt = [0; 40];
    let length = (size as usize).min(fmt.len());
    reader
        .read_exact(&mut fmt[..length])
        .map_err(|_| invalid())?;
    let tag = u16_at(&fmt, 0);
    let float =
        tag == TAG_FLOAT || (tag == TAG_EXTENSIBLE && length == 40 && fmt[24..40] == FLOAT_GUID);
    let format = TakeFormat {
        channels: u16_at(&fmt, 2),
        sample_rate: u32_at(&fmt, 4),
    };
    if !float
        || !format.is_usable()
        || u64::from(u16_at(&fmt, 12)) != format.frame_bytes()
        || u16_at(&fmt, 14) != 32
    {
        return Err(invalid());
    }
    Ok(format)
}

/// Where the audio starts in a take that this module wrote.
pub(crate) fn data_offset(format: TakeFormat) -> u64 {
    if format.channels == 2 { 118 } else { 140 }
}

pub(crate) fn needs_rf64(format: TakeFormat, data_bytes: u64) -> bool {
    format.channels != 2
        || (data_offset(format) - 8).saturating_add(data_bytes) >= u64::from(SENTINEL)
}

fn chunk(out: &mut Vec<u8>, id: &[u8; 4], size: u32) {
    out.extend_from_slice(id);
    out.extend_from_slice(&size.to_le_bytes());
}

/// The complete header for a take of `frames` frames.
pub(crate) fn header_bytes(
    format: TakeFormat,
    take_id: [u8; 16],
    frames: u64,
    rf64: bool,
) -> Vec<u8> {
    let frame_bytes = format.frame_bytes();
    let data_bytes = frames.saturating_mul(frame_bytes);
    let riff_bytes = (data_offset(format) - 8).saturating_add(data_bytes);
    // A RIFF header is only asked for while the sizes fit.
    let short = |value: u64| {
        if rf64 {
            SENTINEL
        } else {
            u32::try_from(value).unwrap_or(SENTINEL)
        }
    };
    let mut out = Vec::with_capacity(data_offset(format) as usize);
    chunk(
        &mut out,
        if rf64 { b"RF64" } else { b"RIFF" },
        short(riff_bytes),
    );
    out.extend_from_slice(b"WAVE");

    if rf64 {
        chunk(&mut out, b"ds64", DS64_BYTES);
        out.extend_from_slice(&riff_bytes.to_le_bytes());
        out.extend_from_slice(&data_bytes.to_le_bytes());
        out.extend_from_slice(&frames.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
    } else {
        chunk(&mut out, b"JUNK", DS64_BYTES);
        out.extend_from_slice(&[0; DS64_BYTES as usize]);
    }

    let extensible = format.channels != 2;
    chunk(&mut out, b"fmt ", if extensible { 40 } else { 18 });
    let tag = if extensible {
        TAG_EXTENSIBLE
    } else {
        TAG_FLOAT
    };
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&format.channels.to_le_bytes());
    out.extend_from_slice(&format.sample_rate.to_le_bytes());
    let byte_rate = u64::from(format.sample_rate) * frame_bytes;
    out.extend_from_slice(&u32::try_from(byte_rate).unwrap_or(SENTINEL).to_le_bytes());
    out.extend_from_slice(&(frame_bytes as u16).to_le_bytes());
    out.extend_from_slice(&32_u16.to_le_bytes());
    if extensible {
        out.extend_from_slice(&22_u16.to_le_bytes());
        out.extend_from_slice(&32_u16.to_le_bytes());
        // No speaker positions: the channels are stems, named in the manifest.
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&FLOAT_GUID);
    } else {
        out.extend_from_slice(&0_u16.to_le_bytes());
    }

    chunk(&mut out, b"fact", 4);
    out.extend_from_slice(&short(frames).to_le_bytes());
    chunk(&mut out, b"slkt", 16);
    out.extend_from_slice(&take_id);
    chunk(&mut out, b"data", short(data_bytes));
    out
}

/// Writes one take. It tracks the end of the audio itself and never asks the OS for the file size.
pub(crate) struct TakeWriter<W> {
    sink: W,
    format: TakeFormat,
    take_id: [u8; 16],
    rf64: bool,
    /// Payload bytes that the sink accepted.
    written: u64,
    pending: Vec<u8>,
}

impl<W: Write + Seek> TakeWriter<W> {
    pub(crate) fn new(mut sink: W, format: TakeFormat, take_id: [u8; 16]) -> io::Result<Self> {
        let rf64 = needs_rf64(format, 0);
        sink.seek(SeekFrom::Start(0))?;
        sink.write_all(&header_bytes(format, take_id, 0, rf64))?;
        Ok(Self {
            sink,
            format,
            take_id,
            rf64,
            written: 0,
            pending: Vec::with_capacity(BUFFER_BYTES * 2),
        })
    }

    pub(crate) fn sink(&self) -> &W {
        &self.sink
    }

    /// Complete frames that reached the sink.
    pub(crate) fn frames(&self) -> u64 {
        self.written / self.format.frame_bytes()
    }

    /// The caller passes whole frames.
    pub(crate) fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        for part in samples.chunks(BUFFER_BYTES / 4) {
            self.flush_if_full()?;
            self.pending
                .extend(part.iter().flat_map(|sample| sample.to_le_bytes()));
        }
        Ok(())
    }

    /// Adds silence without holding all of it in memory.
    pub(crate) fn write_gap(&mut self, frames: u64) -> io::Result<()> {
        let mut left = frames.saturating_mul(self.format.frame_bytes());
        while left > 0 {
            self.flush_if_full()?;
            let room = BUFFER_BYTES - self.pending.len();
            let part = usize::try_from(left).map_or(room, |left| left.min(room));
            self.pending.resize(self.pending.len() + part, 0);
            left -= part as u64;
        }
        Ok(())
    }

    fn flush_if_full(&mut self) -> io::Result<()> {
        if self.pending.len() >= BUFFER_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    /// Hands the buffered audio to the sink. After an error the rest stays buffered.
    pub(crate) fn flush(&mut self) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let after = self.written + self.pending.len() as u64;
        if !self.rf64 && needs_rf64(self.format, after) {
            self.promote()?;
        }
        self.seek_to_end()?;
        let mut done = 0;
        let result = loop {
            if done == self.pending.len() {
                break Ok(());
            }
            match self.sink.write(&self.pending[done..]) {
                Ok(0) => break Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => done += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => break Err(error),
            }
        };
        self.pending.drain(..done);
        self.written += done as u64;
        result
    }

    /// Makes the header sizes match the frames in the sink.
    pub(crate) fn update_header(&mut self) -> io::Result<()> {
        let header = header_bytes(self.format, self.take_id, self.frames(), self.rf64);
        if self.rf64 {
            self.patch(&header, 12, 36)?;
        } else {
            let data = header.len();
            self.patch(&header, 4, 4)?;
            self.patch(&header, data - 36, 4)?;
            self.patch(&header, data - 4, 4)?;
        }
        self.sink.flush()?;
        self.seek_to_end()
    }

    /// Turns RIFF into RF64. The file stays readable after each step.
    fn promote(&mut self) -> io::Result<()> {
        let header = header_bytes(self.format, self.take_id, self.frames(), true);
        let data = header.len();
        // To a RIFF reader, ds64 is just one more chunk to skip.
        self.patch(&header, 12, 36)?;
        self.sink.flush()?;
        self.patch(&header, 0, 8)?;
        self.sink.flush()?;
        self.patch(&header, data - 36, 4)?;
        self.patch(&header, data - 4, 4)?;
        self.sink.flush()?;
        self.rf64 = true;
        Ok(())
    }

    fn patch(&mut self, header: &[u8], at: usize, length: usize) -> io::Result<()> {
        self.sink.seek(SeekFrom::Start(at as u64))?;
        self.sink.write_all(&header[at..at + length])
    }

    fn seek_to_end(&mut self) -> io::Result<()> {
        let end = data_offset(self.format) + self.written;
        self.sink.seek(SeekFrom::Start(end)).map(|_| ())
    }

    /// Lets a test reach 4 GB without writing it.
    #[cfg(test)]
    pub(crate) fn assume_frames(&mut self, frames: u64) {
        self.written = frames * self.format.frame_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const ID: [u8; 16] = [7; 16];
    const HEAD: usize = 256;

    /// Keeps only the header region, and can run out of space.
    struct Virtual {
        head: [u8; HEAD],
        position: u64,
        length: u64,
        capacity: u64,
    }

    impl Virtual {
        fn new(capacity: u64) -> Self {
            Self {
                head: [0; HEAD],
                position: 0,
                length: 0,
                capacity,
            }
        }
    }

    impl Write for Virtual {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let room = self.capacity.saturating_sub(self.position);
            if room == 0 {
                return Err(io::ErrorKind::StorageFull.into());
            }
            let count = bytes.len().min(usize::try_from(room).unwrap_or(usize::MAX));
            for (index, byte) in bytes[..count].iter().enumerate() {
                let at = self.position + index as u64;
                if at < HEAD as u64 {
                    self.head[at as usize] = *byte;
                }
            }
            self.position += count as u64;
            self.length = self.length.max(self.position);
            Ok(count)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for Virtual {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let start = usize::try_from(self.position).map_or(HEAD, |p| p.min(HEAD));
            let count = out.len().min(HEAD - start);
            out[..count].copy_from_slice(&self.head[start..start + count]);
            self.position += count as u64;
            Ok(count)
        }
    }

    impl Seek for Virtual {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            let SeekFrom::Start(position) = to else {
                return Err(io::ErrorKind::Unsupported.into());
            };
            self.position = position;
            Ok(position)
        }
    }

    fn stereo() -> TakeFormat {
        TakeFormat {
            sample_rate: 48_000,
            channels: 2,
        }
    }

    fn u64_at(bytes: &[u8], at: usize) -> u64 {
        u64::from(u32_at(bytes, at)) | u64::from(u32_at(bytes, at + 4)) << 32
    }

    #[test]
    fn stereo_take_becomes_rf64_at_four_gigabytes() {
        let mut writer = TakeWriter::new(Virtual::new(u64::MAX), stereo(), ID).unwrap();
        // The last frame count whose RIFF size is still below the sentinel.
        let last = (u64::from(u32::MAX) - 1 - 110) / 8;

        writer.assume_frames(last - 1);
        writer.write(&[0.5, -0.5]).unwrap();
        writer.flush().unwrap();
        writer.update_header().unwrap();
        let info = read_header(&mut writer.sink).unwrap();
        assert!(!info.rf64);
        assert_eq!(info.data_bytes, last * 8);
        assert_eq!(&writer.sink.head[12..16], b"JUNK");
        assert_eq!(u64::from(u32_at(&writer.sink.head, 4)), 110 + last * 8);

        writer.write(&[0.5, -0.5]).unwrap();
        writer.flush().unwrap();
        writer.update_header().unwrap();
        let info = read_header(&mut writer.sink).unwrap();
        let head = writer.sink.head;
        assert!(info.rf64);
        assert_eq!(info.data_bytes, (last + 1) * 8);
        assert_eq!(info.data_offset, 118);
        assert_eq!(info.take_id, Some(ID));
        assert_eq!(&head[..4], b"RF64");
        assert_eq!(&head[12..16], b"ds64");
        assert_eq!(u64_at(&head, 20), 110 + (last + 1) * 8);
        assert_eq!(u64_at(&head, 28), (last + 1) * 8);
        assert_eq!(u64_at(&head, 36), last + 1);
        assert_eq!(u32_at(&head, 44), 0);
        for at in [4, 82, 114] {
            assert_eq!(u32_at(&head, at), u32::MAX);
        }
        assert_eq!(writer.sink.length, 118 + (last + 1) * 8);
    }

    /// A program that ends at any write leaves a header that can be read, also while the take
    /// becomes RF64. The sizes are those of before or after.
    #[test]
    fn a_crash_at_any_write_around_four_gigabytes_leaves_a_readable_header() {
        struct Crash {
            file: Virtual,
            writes_left: usize,
        }
        impl Write for Crash {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.writes_left == 0 {
                    return Err(io::ErrorKind::Other.into());
                }
                self.writes_left -= 1;
                self.file.write(bytes)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl Seek for Crash {
            fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
                self.file.seek(to)
            }
        }

        let last = (u64::from(u32::MAX) - 1 - 110) / 8;
        let mut finished = false;
        for writes in 0..32 {
            let sink = Crash {
                file: Virtual::new(u64::MAX),
                writes_left: usize::MAX,
            };
            let mut writer = TakeWriter::new(sink, stereo(), ID).unwrap();
            writer.assume_frames(last);
            writer.update_header().unwrap();
            writer.sink.writes_left = writes;
            writer.write(&[0.5; 20]).unwrap();
            let whole = writer.flush().and_then(|()| writer.update_header()).is_ok();

            let info = read_header(&mut writer.sink.file).unwrap();
            assert_eq!(
                (info.take_id, info.data_offset),
                (Some(ID), 118),
                "{writes}"
            );
            let (before, after) = (last * 8, (last + 10) * 8);
            assert!(
                info.data_bytes == before || info.data_bytes == after,
                "{writes}: {info:?}"
            );
            assert!(!whole || (info.rf64 && info.data_bytes == after));
            finished = whole;
        }
        assert!(finished, "the last round had room for every write");
    }

    #[test]
    fn six_channel_take_is_extensible_rf64_from_the_start() {
        let format = TakeFormat {
            sample_rate: 44_100,
            channels: 6,
        };
        let mut writer = TakeWriter::new(Cursor::new(Vec::new()), format, ID).unwrap();
        assert_eq!(&writer.sink.get_ref()[..4], b"RF64");
        writer.write(&[0.25; 12]).unwrap();
        writer.write_gap(3).unwrap();
        writer.flush().unwrap();
        writer.update_header().unwrap();

        let info = read_header(&mut writer.sink).unwrap();
        assert_eq!(
            (info.format, info.data_offset, info.data_bytes, info.rf64),
            (format, 140, 5 * 24, true)
        );
        let bytes = writer.sink.get_ref();
        assert_eq!(bytes.len(), 140 + 5 * 24);
        assert_eq!(u16_at(bytes, 56), TAG_EXTENSIBLE);
        assert_eq!(u32_at(bytes, 76), 0);
        assert_eq!(bytes[80..96], FLOAT_GUID);
        assert_eq!(u64_at(bytes, 20), bytes.len() as u64 - 8);
        assert_eq!(u64_at(bytes, 36), 5);
    }

    #[test]
    fn full_drive_keeps_complete_frames() {
        let sink = Virtual::new(118 + 10 * 8 + 3);
        let mut writer = TakeWriter::new(sink, stereo(), ID).unwrap();
        writer.write(&[0.5; 40]).unwrap();
        let error = writer.flush().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::StorageFull);
        assert_eq!(writer.frames(), 10);
        writer.update_header().unwrap();
        assert_eq!(read_header(&mut writer.sink).unwrap().data_bytes, 80);
    }

    #[test]
    fn broken_headers_are_errors() {
        let good = header_bytes(stereo(), ID, 0, false);
        for length in 0..good.len() {
            assert!(read_header(&mut Cursor::new(&good[..length])).is_err());
        }
        let mut huge = good;
        huge[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_header(&mut Cursor::new(huge)).is_err());
    }
}
