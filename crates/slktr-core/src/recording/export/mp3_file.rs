//! MP3 files. They are decoded again, because an MP3 can play louder than its source.

use super::pcm::{BLOCK_FRAMES, Blocks};
use super::{ExportControl, ExportError, ExportStage, Meter, Mp3Preset, damaged, failed};
use rusty_mp3::{Error, Mp3Decoder, Mp3Encoder, Mp3EncoderConfig, vbr_quality_index};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Work per frame, for the progress bar.
pub(super) const WRITE_WEIGHT: u64 = 6;
pub(super) const CHECK_WEIGHT: u64 = 3;
/// Samples of one MPEG-1 frame, for each channel.
const FRAME: u64 = 1152;

fn encode_failed() -> ExportError {
    ExportError::Failed("The MP3 file could not be made.".into())
}

fn config(preset: Mp3Preset) -> Mp3EncoderConfig {
    match preset {
        Mp3Preset::Kbps320 => Mp3EncoderConfig {
            bitrate_kbps: 320,
            vbr_quality: None,
        },
        Mp3Preset::V0 => Mp3EncoderConfig {
            bitrate_kbps: 0,
            vbr_quality: Some(vbr_quality_index(0.0)),
        },
    }
}

/// Writes the packets that are ready and notes the length of the first one.
fn drain(
    encoder: &mut Mp3Encoder,
    out: &mut impl Write,
    first: &mut Option<usize>,
) -> Result<(), ExportError> {
    // The only errors are "need more" and "done".
    while let Ok(packet) = encoder.next_packet() {
        first.get_or_insert(packet.len());
        out.write_all(&packet).map_err(|e| failed(&e))?;
    }
    Ok(())
}

pub(super) fn write(
    path: &Path,
    preset: Mp3Preset,
    sample_rate: u32,
    gain: f64,
    blocks: &mut Blocks,
    control: &ExportControl,
    meter: &mut Meter,
) -> Result<(), ExportError> {
    control.set_stage(ExportStage::Writing);
    // Truncates, for a second try with a lower gain.
    let file = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|e| failed(&e))?;
    let mut out = BufWriter::new(file);
    let mut encoder = Mp3Encoder::new(config(preset));
    let mut first = None;
    let mut scaled = Vec::with_capacity(BLOCK_FRAMES * 2);
    while let Some(pair) = blocks.next()? {
        scaled.clear();
        scaled.extend(pair.iter().map(|&value| (f64::from(value) * gain) as f32));
        encoder
            .push_pcm_f32(&scaled, 2, sample_rate)
            .map_err(|_| encode_failed())?;
        drain(&mut encoder, &mut out, &mut first)?;
        meter.step((pair.len() / 2) as u64 * WRITE_WEIGHT)?;
    }
    encoder.finish();
    drain(&mut encoder, &mut out, &mut first)?;
    let mut file = out.into_inner().map_err(|e| failed(e.error()))?;
    // The first packet was a placeholder for the tag, which is only known now.
    let tag = encoder
        .lame_tag_frame()
        .filter(|tag| Some(tag.len()) == first)
        .ok_or_else(encode_failed)?;
    file.seek(SeekFrom::Start(0)).map_err(|e| failed(&e))?;
    file.write_all(tag).map_err(|e| failed(&e))?;
    file.sync_all().map_err(|e| failed(&e))
}

/// Decodes the whole file and returns its highest magnitude.
pub(super) fn check(
    path: &Path,
    sample_rate: u32,
    frames: u64,
    heard: bool,
    control: &ExportControl,
    meter: &mut Meter,
) -> Result<f32, ExportError> {
    control.set_stage(ExportStage::Checking);
    let mut file = File::open(path).map_err(|e| failed(&e))?;
    let mut decoder = Mp3Decoder::new();
    let mut chunk = [0; 4096];
    let mut decoded = 0_u64;
    let mut reported = 0_u64;
    let mut peak = 0.0_f32;
    loop {
        let read = file.read(&mut chunk).map_err(|e| failed(&e))?;
        if read == 0 {
            decoder.flush();
        } else {
            decoder.push(&chunk[..read]);
        }
        loop {
            match decoder.next_frame() {
                Ok(audio) => {
                    if audio.sample_rate != sample_rate || audio.channels != 2 {
                        return Err(damaged());
                    }
                    decoded += (audio.samples.len() / 2) as u64;
                    peak = audio
                        .samples
                        .iter()
                        .fold(peak, |peak, value| peak.max(value.abs()));
                }
                Err(Error::Again | Error::Eof) => break,
                Err(_) => return Err(damaged()),
            }
        }
        // The decoded length is a little longer than the source.
        let done = decoded.min(frames);
        meter.step((done - reported) * CHECK_WEIGHT)?;
        reported = done;
        if read == 0 {
            break;
        }
    }
    if decoded < frames
        || decoded > frames + 3 * FRAME
        || decoder.health().concealed_frames != 0
        || (heard && peak == 0.0)
    {
        return Err(damaged());
    }
    Ok(peak)
}
