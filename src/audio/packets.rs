//! Packet reader for file-backed decks. Only the current compressed packet and
//! the conversion buffer are retained by the reader.
use std::{fs::File, io::ErrorKind, path::Path};
use symphonia::core::{
    audio::SampleBuffer, codecs::CODEC_TYPE_OPUS, errors::Error, formats::FormatOptions,
    io::MediaSourceStream, probe::Hint,
};

pub(super) fn read_packets(
    path: &Path,
    cancelled: &dyn Fn() -> bool,
    mut consume: impl FnMut(u32, u16, &[f32], Option<u64>) -> Result<(), String>,
) -> Result<(), String> {
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }
    let input = File::open(path).map_err(|e| e.to_string())?;
    let stream = MediaSourceStream::new(Box::new(input), Default::default());
    let options = FormatOptions {
        enable_gapless: true,
        ..Default::default()
    };
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &options, &Default::default())
        .map_err(|e| e.to_string())?
        .format;
    let track = format
        .tracks()
        .iter()
        .find(|t| {
            t.codec_params.codec == CODEC_TYPE_OPUS
                || symphonia::default::get_codecs()
                    .get_codec(t.codec_params.codec)
                    .is_some()
        })
        .ok_or("Missing supported audio stream")?;
    let id = track.id;
    let params = track.codec_params.clone();
    let mut next = || loop {
        if cancelled() {
            return Err("load superseded".to_owned());
        }
        match format.next_packet() {
            Ok(p) if p.track_id() == id => return Ok(Some(p)),
            Ok(_) => continue,
            Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e.to_string()),
        }
    };
    if params.codec == CODEC_TYPE_OPUS {
        let header = params
            .extra_data
            .as_deref()
            .filter(|h| h.len() >= 19 && h.starts_with(b"OpusHead") && h[18] == 0)
            .ok_or("Invalid or unsupported Opus header")?;
        let channels = usize::from(header[9]);
        let layout = match channels {
            1 => opuscule::Channels::Mono,
            2 => opuscule::Channels::Stereo,
            _ => return Err("Unsupported Opus channel count".into()),
        };
        let mut skip = usize::from(u16::from_le_bytes([header[10], header[11]]));
        let gain = 10f32.powf(f32::from(i16::from_le_bytes([header[16], header[17]])) / 5120.);
        let mut decoder = opuscule::Decoder::new(opuscule::SampleRate::Hz48000, layout);
        let mut buffer = vec![0.; 5760 * channels];
        while let Some(packet) = next()? {
            let frames = decoder
                .decode(Some(&packet.data), &mut buffer, false)
                .map_err(|e| e.to_string())?;
            let start = skip.min(frames);
            skip -= start;
            let end = frames.saturating_sub(packet.trim_end() as usize).max(start);
            let pcm = &mut buffer[start * channels..end * channels];
            for sample in pcm.iter_mut() {
                *sample *= gain;
            }
            if !pcm.is_empty() {
                consume(48000, channels as u16, pcm, params.n_frames)?;
            }
        }
        return Ok(());
    }
    let mut decoder = symphonia::default::get_codecs()
        .make(&params, &Default::default())
        .map_err(|e| e.to_string())?;
    let mut buffer: Option<SampleBuffer<f32>> = None;
    while let Some(packet) = next()? {
        let decoded = decoder.decode(&packet).map_err(|e| e.to_string())?;
        let spec = *decoded.spec();
        let channels = spec.channels.count();
        if decoded.frames() == 0 {
            continue;
        }
        if buffer
            .as_ref()
            .is_none_or(|b| b.capacity() < decoded.frames() * channels)
        {
            buffer = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
        }
        let pcm = buffer.as_mut().expect("allocated above");
        pcm.copy_interleaved_ref(decoded);
        consume(spec.rate, channels as u16, pcm.samples(), params.n_frames)?;
    }
    Ok(())
}
