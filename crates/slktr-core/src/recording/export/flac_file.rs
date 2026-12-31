//! 24-bit FLAC, one frame at a time so that memory does not grow with the take.

use super::pcm::{BLOCK_FRAMES, Blocks, quantize};
use super::{ExportControl, ExportError, ExportStage, Meter, damaged, failed};
use flacenc::bitsink::ByteSink;
use flacenc::component::{BitRepr, StreamInfo};
use flacenc::error::Verify;
use flacenc::source::{Context, Fill, FrameBuf};
use std::fs::{File, OpenOptions};
use std::hash::{DefaultHasher, Hasher};
use std::io::{BufWriter, ErrorKind, Seek, SeekFrom, Write};
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::errors::Error;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::probe::Hint;

/// Work per frame, for the progress bar.
pub(super) const WRITE_WEIGHT: u64 = 4;
pub(super) const CHECK_WEIGHT: u64 = 2;

fn encode_failed() -> ExportError {
    ExportError::Failed("The FLAC file could not be made.".into())
}

/// The stream marker and the STREAMINFO block, which is the only and so the last one.
fn head(info: &StreamInfo) -> Result<Vec<u8>, ExportError> {
    let mut sink = ByteSink::new();
    info.write(&mut sink).map_err(|_| encode_failed())?;
    let mut out = b"fLaC\x80\x00\x00\x22".to_vec();
    out.extend_from_slice(sink.as_slice());
    Ok(out)
}

/// What the file must hold when it is read back.
pub(super) struct Written {
    frames: u64,
    hash: u64,
}

pub(super) fn write(
    path: &Path,
    sample_rate: u32,
    gain: f64,
    blocks: &mut Blocks,
    control: &ExportControl,
    meter: &mut Meter,
) -> Result<Written, ExportError> {
    control.set_stage(ExportStage::Writing);
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|_| encode_failed())?;
    let mut info = StreamInfo::new(sample_rate as usize, 2, 24).map_err(|_| encode_failed())?;
    // Also right when the last frame is short: the nominal size is what counts.
    info.set_block_sizes(BLOCK_FRAMES, BLOCK_FRAMES)
        .map_err(|_| encode_failed())?;
    info.set_frame_sizes(0, 0).map_err(|_| encode_failed())?;

    let file = OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| failed(&e))?;
    let mut out = BufWriter::new(file);
    out.write_all(&head(&info)?).map_err(|e| failed(&e))?;

    let mut context = Context::new(24, 2);
    let mut frame_buffer = FrameBuf::with_size(2, BLOCK_FRAMES).map_err(|_| encode_failed())?;
    let mut samples = Vec::with_capacity(BLOCK_FRAMES * 2);
    let mut sink = ByteSink::new();
    let mut hasher = DefaultHasher::new();
    let mut sizes: Option<(usize, usize)> = None;
    let mut number = 0;
    let mut frames = 0_u64;
    while let Some(pair) = blocks.next()? {
        samples.clear();
        samples.extend(pair.iter().map(|&value| quantize(value, gain, 24, 0.0)));
        for sample in &samples {
            hasher.write(&sample.to_le_bytes());
        }
        let length = samples.len() / 2;
        context
            .fill_interleaved(&samples)
            .map_err(|_| encode_failed())?;
        // The encoder takes the frame length from the buffer size.
        if length != frame_buffer.size() {
            frame_buffer.resize(length);
        }
        frame_buffer
            .fill_interleaved(&samples)
            .map_err(|_| encode_failed())?;
        let frame = flacenc::encode_fixed_size_frame(&config, &frame_buffer, number, &info)
            .map_err(|_| encode_failed())?;
        sink.clear();
        frame.write(&mut sink).map_err(|_| encode_failed())?;
        let size = sink.as_slice().len();
        sizes = Some(sizes.map_or((size, size), |(low, high)| (low.min(size), high.max(size))));
        out.write_all(sink.as_slice()).map_err(|e| failed(&e))?;
        number += 1;
        frames += length as u64;
        meter.step(length as u64 * WRITE_WEIGHT)?;
    }

    // Zero means "unknown", for a length that does not fit.
    info.set_total_samples(usize::try_from(frames).unwrap_or(0));
    info.set_md5_digest(&context.md5_digest());
    let (low, high) = sizes.unwrap_or_default();
    info.set_frame_sizes(low, high)
        .map_err(|_| encode_failed())?;
    let mut file = out.into_inner().map_err(|e| failed(e.error()))?;
    file.seek(SeekFrom::Start(0)).map_err(|e| failed(&e))?;
    file.write_all(&head(&info)?).map_err(|e| failed(&e))?;
    file.sync_all().map_err(|e| failed(&e))?;
    Ok(Written {
        frames,
        hash: hasher.finish(),
    })
}

/// Decodes the whole file and hands each block of interleaved 24-bit samples to `block`.
pub(super) fn decode(
    path: &Path,
    mut block: impl FnMut(&[i32]) -> Result<(), ExportError>,
) -> Result<(), ExportError> {
    let file = File::open(path).map_err(|e| failed(&e))?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("flac");
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &Default::default(), &Default::default())
        .map_err(|_| damaged())?
        .format;
    let params = &format.default_track().ok_or_else(damaged)?.codec_params;
    let mut decoder = symphonia::default::get_codecs()
        .make(params, &Default::default())
        .map_err(|_| damaged())?;
    let mut buffer: Option<SampleBuffer<i32>> = None;
    let mut samples = Vec::with_capacity(BLOCK_FRAMES * 2);
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => return Ok(()),
            Err(_) => return Err(damaged()),
        };
        let decoded = decoder.decode(&packet).map_err(|_| damaged())?;
        let spec = *decoded.spec();
        if decoded.frames() > BLOCK_FRAMES || spec.channels.count() != 2 {
            return Err(damaged());
        }
        let buffer = buffer.get_or_insert_with(|| SampleBuffer::new(BLOCK_FRAMES as u64, spec));
        buffer.copy_interleaved_ref(decoded);
        samples.clear();
        // Symphonia puts the 24 bits at the top of the 32.
        samples.extend(buffer.samples().iter().map(|&value| value >> 8));
        block(&samples)?;
    }
}

pub(super) fn check(
    path: &Path,
    written: &Written,
    control: &ExportControl,
    meter: &mut Meter,
) -> Result<(), ExportError> {
    control.set_stage(ExportStage::Checking);
    let mut hasher = DefaultHasher::new();
    let mut frames = 0_u64;
    decode(path, |samples| {
        for sample in samples {
            hasher.write(&sample.to_le_bytes());
        }
        let length = (samples.len() / 2) as u64;
        frames += length;
        meter.step(length * CHECK_WEIGHT)
    })?;
    if frames != written.frames || hasher.finish() != written.hash {
        return Err(damaged());
    }
    Ok(())
}
