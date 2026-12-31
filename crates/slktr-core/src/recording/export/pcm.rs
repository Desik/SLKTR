//! Reads a take in blocks, finds its bounds and peaks, and turns samples into integers.

use super::{ExportError, Meter, Normalize, TakeSource, failed};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// Frames per block. It is also the FLAC block size.
pub(super) const BLOCK_FRAMES: usize = 4096;
/// The same level as `TRIM_SILENCE_THRESHOLD_DB` of Auto DJ.
const SILENCE_DB: f64 = -48.0;

/// A frame range of a take, read block by block.
struct Reader {
    file: File,
    frame_bytes: usize,
    left: u64,
    bytes: Vec<u8>,
}

impl Reader {
    fn open(source: &TakeSource, start: u64, end: u64) -> Result<Self, ExportError> {
        let frame_bytes = usize::from(source.format.channels) * 4;
        let mut file = File::open(&source.path).map_err(|e| failed(&e))?;
        let offset = source.data_offset + start * frame_bytes as u64;
        file.seek(SeekFrom::Start(offset)).map_err(|e| failed(&e))?;
        Ok(Self {
            file,
            frame_bytes,
            left: end.saturating_sub(start),
            bytes: vec![0; BLOCK_FRAMES * frame_bytes],
        })
    }

    fn next(&mut self) -> Result<Option<&[u8]>, ExportError> {
        if self.left == 0 {
            return Ok(None);
        }
        let frames = usize::try_from(self.left).map_or(BLOCK_FRAMES, |n| n.min(BLOCK_FRAMES));
        let block = &mut self.bytes[..frames * self.frame_bytes];
        self.file.read_exact(block).map_err(|e| failed(&e))?;
        self.left -= frames as u64;
        Ok(Some(block))
    }
}

fn sample(bytes: &[u8]) -> f32 {
    f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// One stereo pair of a take.
pub(super) struct Blocks {
    reader: Reader,
    /// Where the pair starts in a frame, in bytes.
    at: usize,
    pair: Vec<f32>,
}

impl Blocks {
    pub(super) fn open(
        source: &TakeSource,
        start: u64,
        end: u64,
        first_channel: usize,
    ) -> Result<Self, ExportError> {
        Ok(Self {
            reader: Reader::open(source, start, end)?,
            at: first_channel * 4,
            pair: Vec::with_capacity(BLOCK_FRAMES * 2),
        })
    }

    /// Up to [`BLOCK_FRAMES`] interleaved stereo frames. Only the last block is shorter.
    pub(super) fn next(&mut self) -> Result<Option<&[f32]>, ExportError> {
        let frame_bytes = self.reader.frame_bytes;
        let Some(bytes) = self.reader.next()? else {
            return Ok(None);
        };
        self.pair.clear();
        for frame in bytes.chunks_exact(frame_bytes) {
            self.pair.push(sample(&frame[self.at..]));
            self.pair.push(sample(&frame[self.at + 4..]));
        }
        Ok(Some(&self.pair))
    }
}

pub(super) struct Scan {
    pub(super) start: u64,
    pub(super) end: u64,
    /// The highest magnitude of each stereo pair between `start` and `end`.
    pub(super) peaks: [f32; 3],
    pub(super) silent: bool,
}

struct Pass {
    peaks: [f32; 3],
    /// The first and last frame with sound on any channel.
    loud: Option<(u64, u64)>,
}

fn pass(source: &TakeSource, start: u64, end: u64, meter: &mut Meter) -> Result<Pass, ExportError> {
    let threshold = 10f64.powf(SILENCE_DB / 20.0) as f32;
    let mut reader = Reader::open(source, start, end)?;
    let frame_bytes = reader.frame_bytes;
    let mut peaks = [0.0_f32; 3];
    let mut loud: Option<(u64, u64)> = None;
    let mut frame = start;
    while let Some(bytes) = reader.next()? {
        for values in bytes.chunks_exact(frame_bytes) {
            let mut heard = false;
            for (channel, value) in values.as_chunks::<4>().0.iter().enumerate() {
                let magnitude = sample(value).abs();
                // A broken sample must not decide the level of the whole take.
                if magnitude.is_finite() {
                    peaks[channel / 2] = peaks[channel / 2].max(magnitude);
                    heard |= magnitude >= threshold;
                }
            }
            if heard {
                loud = Some((loud.map_or(frame, |(first, _)| first), frame));
            }
            frame += 1;
        }
        meter.step((bytes.len() / frame_bytes) as u64)?;
    }
    Ok(Pass { peaks, loud })
}

/// Reads the take once, and the kept part a second time if something is cut.
/// It reports `2 * frames` units of work.
pub(super) fn scan(
    source: &TakeSource,
    trim: bool,
    meter: &mut Meter,
) -> Result<Scan, ExportError> {
    let whole = pass(source, 0, source.frames, meter)?;
    let rate = u64::from(source.format.sample_rate);
    let (start, end) = match whole.loud {
        Some((first, last)) if trim => (
            first.saturating_sub(rate / 4),
            last.saturating_add(1 + rate).min(source.frames),
        ),
        _ => (0, source.frames),
    };
    // A quiet stem can have its highest sample in the part that is cut off.
    let peaks = if (start, end) == (0, source.frames) {
        meter.step(source.frames)?;
        whole.peaks
    } else {
        let kept = pass(source, start, end, meter)?;
        meter.step(source.frames - (end - start))?;
        kept.peaks
    };
    Ok(Scan {
        start,
        end,
        peaks,
        silent: whole.loud.is_none(),
    })
}

/// The gain for a group of files, and whether it is only there to prevent clipping.
pub(super) fn level(peak: f32, normalize: Normalize, ceiling: f64) -> (f64, bool) {
    let target = match normalize {
        Normalize::Off => None,
        Normalize::Minus03 => Some(-0.3),
        Normalize::Minus1 => Some(-1.0),
    };
    let peak = f64::from(peak);
    match target {
        // Raising silence would only make its noise loud.
        Some(db) if peak >= 10f64.powf(SILENCE_DB / 20.0) => (10f64.powf(db / 20.0) / peak, false),
        _ if peak > ceiling => (ceiling / peak, true),
        _ => (1.0, false),
    }
}

/// Triangular dither, one independent generator for each channel.
pub(super) struct Dither([u64; 2]);

impl Dither {
    /// A fixed seed, so that the same take always gives the same file.
    pub(super) fn new() -> Self {
        Self([0x534C_4B54_5200_0001, 0xD1CE_BA5E_0BAD_F00D])
    }

    /// Splitmix64, as a number from 0 to 1.
    fn uniform(state: &mut u64) -> f64 {
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// Noise between -1 and 1 steps.
    pub(super) fn next(&mut self, channel: usize) -> f64 {
        let state = &mut self.0[channel];
        Self::uniform(state) - Self::uniform(state)
    }
}

/// Rounds to a signed integer of `bits` bits. The clamp is only a last guard.
pub(super) fn quantize(value: f32, gain: f64, bits: u32, dither: f64) -> i32 {
    let full = f64::from(1_u32 << (bits - 1));
    (f64::from(value) * gain * full + dither)
        .round()
        .clamp(-full, full - 1.0) as i32
}
