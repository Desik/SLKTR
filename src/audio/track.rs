//! Decoded tracks, normalized to the engine's stereo 48 kHz format.

use rune::AudioClip;
use std::path::Path;
use std::sync::Arc;

pub const ENGINE_RATE: u32 = 48_000;

#[derive(Clone)]
pub struct Track {
    name: String,
    samples: Arc<[f32]>,
    frames: u64,
}

impl Track {
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        let clip = AudioClip::from_file(path).map_err(|error| format!("{error}"))?;
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Untitled")
            .to_owned();
        Self::from_pcm(&name, clip.sample_rate(), clip.channels(), clip.samples())
    }

    pub fn from_pcm(
        name: &str,
        sample_rate: u32,
        channels: u16,
        samples: &[f32],
    ) -> Result<Self, String> {
        if samples.is_empty() || channels == 0 {
            return Err("the track contains no audio".into());
        }
        if sample_rate == 0 {
            return Err("the track has no sample rate".into());
        }
        let source_frames = samples.len() / usize::from(channels);
        if source_frames == 0 {
            return Err("the track contains no frames".into());
        }
        let output_frames = ((source_frames as f64) * f64::from(ENGINE_RATE)
            / f64::from(sample_rate))
        .round() as usize;
        let mut output = Vec::with_capacity(output_frames * 2);
        let channel_count = usize::from(channels);
        let ratio = f64::from(sample_rate) / f64::from(ENGINE_RATE);

        for frame in 0..output_frames {
            let position = frame as f64 * ratio;
            let index = position.floor() as usize;
            let frac = (position - index as f64) as f32;
            let current = index.min(source_frames - 1) * channel_count;
            let next = (index + 1).min(source_frames - 1) * channel_count;

            let read = |channel: usize| -> f32 {
                let channel = channel.min(channel_count - 1);
                let a = samples[current + channel];
                let b = samples[next + channel];
                a + (b - a) * frac
            };

            let left = read(0);
            let right = if channel_count > 1 { read(1) } else { left };
            output.push(left);
            output.push(right);
        }

        Ok(Self {
            name: name.to_owned(),
            samples: output.into(),
            frames: output_frames as u64,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn duration(&self) -> f64 {
        self.frames as f64 / f64::from(ENGINE_RATE)
    }

    /// Reads one normalized stereo frame.
    #[inline]
    pub fn frame(&self, index: u64) -> [f32; 2] {
        if index >= self.frames {
            return [0.0, 0.0];
        }
        let offset = index as usize * 2;
        [self.samples[offset], self.samples[offset + 1]]
    }

    /// Reads a fractional frame with linear interpolation for varispeed playback.
    #[inline]
    pub fn interpolated_frame(&self, position: f64) -> [f32; 2] {
        if !position.is_finite() || position < 0.0 {
            return [0.0, 0.0];
        }
        let index = position.floor() as u64;
        if index >= self.frames {
            return [0.0, 0.0];
        }
        let frac = (position - index as f64) as f32;
        let a = self.frame(index);
        let b = self.frame((index + 1).min(self.frames - 1));
        [a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_mono_to_stereo_48k() {
        let source = vec![0.5f32; 441];
        let track = Track::from_pcm("test", 44_100, 1, &source).unwrap();
        assert_eq!(track.frames(), 480);
        assert_eq!(track.frame(0), [0.5, 0.5]);
        assert!((track.duration() - 0.01).abs() < 0.0001);
    }

    #[test]
    fn rejects_empty_audio() {
        assert!(Track::from_pcm("empty", 48_000, 2, &[]).is_err());
    }
}
