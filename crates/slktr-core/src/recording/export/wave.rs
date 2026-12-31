//! Stereo WAVE files, as RF64 (EBU Tech 3306) when the sizes do not fit.
//!
//! There is no `slkt` chunk: the recorder treats a file with a take ID as its own.

use super::files::Depth;
use super::pcm::{BLOCK_FRAMES, Blocks, Dither, quantize};
use super::{ExportControl, ExportError, ExportStage, Meter, damaged, failed};
use std::fs::{File, OpenOptions};
use std::hash::{DefaultHasher, Hasher};
use std::io::{BufWriter, Read, Write};
use std::path::Path;

/// In a 32-bit size field this means "see ds64".
const SENTINEL: u32 = u32::MAX;
const TAG_PCM: u16 = 1;
const TAG_FLOAT: u16 = 3;
/// Work per frame, for the progress bar.
pub(super) const WRITE_WEIGHT: u64 = 1;
pub(super) const CHECK_WEIGHT: u64 = 1;

fn sample_bytes(depth: Depth) -> u16 {
    match depth {
        Depth::Int16 => 2,
        Depth::Int24 => 3,
        Depth::Float => 4,
    }
}

fn data_bytes(depth: Depth, frames: u64) -> u64 {
    frames.saturating_mul(u64::from(sample_bytes(depth)) * 2)
}

/// The complete header. The length is known, so it is right from the start.
pub(super) fn header(depth: Depth, sample_rate: u32, frames: u64) -> Vec<u8> {
    let float = depth == Depth::Float;
    let bytes = sample_bytes(depth);
    let data = data_bytes(depth, frames);
    // "WAVE", fmt and the data chunk head. Float adds a longer fmt and fact.
    let fixed: u64 = if float { 4 + 26 + 12 + 8 } else { 4 + 24 + 8 };
    let riff = fixed.saturating_add(data).saturating_add(data & 1);
    let rf64 = riff >= u64::from(SENTINEL);
    let short = |value: u64| {
        if rf64 {
            SENTINEL
        } else {
            u32::try_from(value).unwrap_or(SENTINEL)
        }
    };

    let mut out = Vec::with_capacity(96);
    out.extend_from_slice(if rf64 { b"RF64" } else { b"RIFF" });
    out.extend_from_slice(&short(riff).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    if rf64 {
        out.extend_from_slice(b"ds64");
        out.extend_from_slice(&28_u32.to_le_bytes());
        // The ds64 chunk itself is part of the RIFF size.
        out.extend_from_slice(&riff.saturating_add(36).to_le_bytes());
        out.extend_from_slice(&data.to_le_bytes());
        out.extend_from_slice(&frames.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
    }
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&(if float { 18_u32 } else { 16 }).to_le_bytes());
    out.extend_from_slice(&(if float { TAG_FLOAT } else { TAG_PCM }).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = u64::from(sample_rate) * u64::from(bytes) * 2;
    out.extend_from_slice(&u32::try_from(byte_rate).unwrap_or(SENTINEL).to_le_bytes());
    out.extend_from_slice(&(bytes * 2).to_le_bytes());
    out.extend_from_slice(&(bytes * 8).to_le_bytes());
    if float {
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(b"fact");
        out.extend_from_slice(&4_u32.to_le_bytes());
        out.extend_from_slice(&short(frames).to_le_bytes());
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&short(data).to_le_bytes());
    out
}

fn encode(depth: Depth, gain: f64, pair: &[f32], dither: &mut Dither, out: &mut Vec<u8>) {
    out.clear();
    match depth {
        // Without a gain the samples stay bit for bit.
        Depth::Float if gain == 1.0 => {
            out.extend(pair.iter().flat_map(|value| value.to_le_bytes()));
        }
        Depth::Float => {
            out.extend(
                pair.iter()
                    .flat_map(|&value| ((f64::from(value) * gain) as f32).to_le_bytes()),
            );
        }
        Depth::Int16 => {
            // Digital silence stays silent.
            let silent = pair.iter().all(|&value| value == 0.0);
            for (index, &value) in pair.iter().enumerate() {
                let noise = if silent { 0.0 } else { dither.next(index & 1) };
                let sample = quantize(value, gain, 16, noise);
                out.extend_from_slice(&sample.to_le_bytes()[..2]);
            }
        }
        Depth::Int24 => {
            for &value in pair {
                out.extend_from_slice(&quantize(value, gain, 24, 0.0).to_le_bytes()[..3]);
            }
        }
    }
}

/// What the file must hold when it is read back.
pub(super) struct Written {
    header: Vec<u8>,
    data_bytes: u64,
    frame_bytes: usize,
    hash: u64,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn write(
    path: &Path,
    depth: Depth,
    sample_rate: u32,
    frames: u64,
    gain: f64,
    blocks: &mut Blocks,
    control: &ExportControl,
    meter: &mut Meter,
) -> Result<Written, ExportError> {
    control.set_stage(ExportStage::Writing);
    let file = OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| failed(&e))?;
    let mut out = BufWriter::new(file);
    let head = header(depth, sample_rate, frames);
    out.write_all(&head).map_err(|e| failed(&e))?;
    let mut hasher = DefaultHasher::new();
    let mut dither = Dither::new();
    let mut bytes = Vec::with_capacity(BLOCK_FRAMES * 8);
    while let Some(pair) = blocks.next()? {
        encode(depth, gain, pair, &mut dither, &mut bytes);
        hasher.write(&bytes);
        out.write_all(&bytes).map_err(|e| failed(&e))?;
        meter.step((pair.len() / 2) as u64 * WRITE_WEIGHT)?;
    }
    let data_bytes = data_bytes(depth, frames);
    if data_bytes & 1 == 1 {
        out.write_all(&[0]).map_err(|e| failed(&e))?;
    }
    let file = out.into_inner().map_err(|e| failed(e.error()))?;
    file.sync_all().map_err(|e| failed(&e))?;
    Ok(Written {
        header: head,
        data_bytes,
        frame_bytes: usize::from(sample_bytes(depth)) * 2,
        hash: hasher.finish(),
    })
}

pub(super) fn check(
    path: &Path,
    written: &Written,
    control: &ExportControl,
    meter: &mut Meter,
) -> Result<(), ExportError> {
    control.set_stage(ExportStage::Checking);
    let mut file = File::open(path).map_err(|e| failed(&e))?;
    let length = file.metadata().map_err(|e| failed(&e))?.len();
    let expected = written.header.len() as u64 + written.data_bytes + (written.data_bytes & 1);
    let mut head = vec![0; written.header.len()];
    file.read_exact(&mut head).map_err(|e| failed(&e))?;
    if length != expected || head != written.header {
        return Err(damaged());
    }
    let mut hasher = DefaultHasher::new();
    let mut buffer = vec![0; BLOCK_FRAMES * written.frame_bytes];
    let mut left = written.data_bytes;
    while left > 0 {
        let part = usize::try_from(left).map_or(buffer.len(), |n| n.min(buffer.len()));
        file.read_exact(&mut buffer[..part])
            .map_err(|e| failed(&e))?;
        hasher.write(&buffer[..part]);
        left -= part as u64;
        meter.step((part / written.frame_bytes) as u64 * CHECK_WEIGHT)?;
    }
    if hasher.finish() != written.hash {
        return Err(damaged());
    }
    Ok(())
}
