//! What the header of a music file says, for players and for Engine DJ.

use crate::exchange::engine_dj_write::Audio;
use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType};
use lofty::mp4::{Mp4Codec, Mp4File};
use lofty::probe::Probe;
use std::path::Path;

/// Why an older player may not play a file. It is copied as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerNote {
    /// `FLAC`, `ALAC`, `Opus`, `Ogg` or another format that only some players read.
    pub format: Option<&'static str>,
    /// The sample rate in Hz, when it is above 48 kHz.
    pub sample_rate: Option<u32>,
    /// 32-bit WAV and AIFF.
    pub bits: Option<u8>,
}

impl PlayerNote {
    pub fn text(&self) -> String {
        let format = self.format.map(str::to_owned);
        let rate = self
            .sample_rate
            .map(|rate| format!("{} kHz", f64::from(rate) / 1000.0));
        let bits = self.bits.map(|bits| format!("{bits}-bit"));
        let parts: Vec<String> = [format, rate, bits].into_iter().flatten().collect();
        parts.join(", ")
    }
}

pub(super) fn note(path: &Path) -> Option<PlayerNote> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let format = match extension.as_str() {
        // Every player reads these, at every rate they can have.
        "mp3" | "aac" => return None,
        "wav" | "aif" | "aiff" => None,
        "m4a" | "mp4" => is_alac(path).then_some("ALAC"),
        "flac" => Some("FLAC"),
        "opus" => Some("Opus"),
        "ogg" | "oga" => Some("Ogg"),
        _ => Some("rare format"),
    };
    let read = properties(path);
    let note = PlayerNote {
        format,
        sample_rate: read.and_then(|read| read.0).filter(|rate| *rate > 48_000),
        bits: read.and_then(|read| read.1).filter(|bits| *bits > 24),
    };
    (note != PlayerNote::default()).then_some(note)
}

fn is_alac(path: &Path) -> bool {
    std::fs::File::open(path)
        .ok()
        .and_then(|mut file| {
            Mp4File::read_from(&mut file, ParseOptions::new().read_tags(false)).ok()
        })
        .is_some_and(|file| file.properties().codec() == Some(Mp4Codec::ALAC))
}

fn properties(path: &Path) -> Option<(Option<u32>, Option<u8>)> {
    let file = read(path)?;
    let found = file.properties();
    Some((found.sample_rate(), found.bit_depth()))
}

fn read(path: &Path) -> Option<lofty::file::TaggedFile> {
    let options = ParseOptions::new().read_tags(false);
    let probe = Probe::open(path).ok()?.options(options);
    let probe = probe.guess_file_type().ok()?;
    probe.file_type().filter(|kind| *kind != FileType::Ape)?;
    probe.read().ok()
}

pub(super) fn audio(path: &Path) -> Option<Audio> {
    let file = read(path)?;
    let found = file.properties();
    let sample_rate = found.sample_rate().filter(|rate| *rate > 0)?;
    Some(Audio {
        sample_rate,
        samples: (found.duration().as_secs_f64() * f64::from(sample_rate)).round() as u64,
        bitrate: found.audio_bitrate(),
    })
}
