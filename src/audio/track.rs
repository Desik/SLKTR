//! Decoded tracks, normalized to the engine's stereo 48 kHz format.

use rune::AudioClip;
use std::path::Path;
use std::sync::Arc;

pub const ENGINE_RATE: u32 = 48_000;
/// Fixed resolution of the stereo peak envelope carried with every decoded [`Track`].
///
/// The overview is built on the decoding thread, so the audio callback and Rune UI only ever
/// read an `Arc<[f32]>` alongside the PCM. 384 buckets give the widest deck well a crisp
/// waveform without making a rebuild expensive.
pub const TRACK_OVERVIEW_BUCKETS: usize = 384;

#[derive(Clone)]
pub struct Track {
    name: String,
    samples: Arc<[f32]>,
    overview: Arc<[f32]>,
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

        let overview = peak_overview(&output, output_frames);
        Ok(Self {
            name: name.to_owned(),
            samples: output.into(),
            overview,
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

    /// A fixed-size stereo peak envelope in `0.0..=1.0`, built off the audio thread.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn overview(&self) -> &[f32] {
        &self.overview
    }

    /// Cheap shared handle to the same overview for the UI.
    pub fn overview_arc(&self) -> Arc<[f32]> {
        self.overview.clone()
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

/// Builds the fixed-size peak envelope from normalized stereo frames.
///
/// Every bucket gathers the absolute peak of its frame span. Short tracks stretch their frames
/// across the full bucket array so the overview stays a usable waveform instead of a lone spike;
/// silent or empty spans produce a finite zero.
///
/// The extraction is defensive: an inconsistent `frames` count is clamped to the frames actually
/// present, `NaN` samples are skipped, and infinite or oversized magnitudes clamp to full scale.
/// The result is always exactly [`TRACK_OVERVIEW_BUCKETS`] finite values in `0.0..=1.0`.
fn peak_overview(samples: &[f32], frames: usize) -> Arc<[f32]> {
    let mut overview = vec![0.0f32; TRACK_OVERVIEW_BUCKETS];
    // `from_pcm` always passes matching counts, but a stale or malformed `frames` must never make
    // the bucket math overflow or read past an odd-length buffer.
    let frames = frames.min(samples.len() / 2);
    if frames == 0 {
        return overview.into();
    }
    for (bucket, peak) in overview.iter_mut().enumerate() {
        let start = bucket * frames / TRACK_OVERVIEW_BUCKETS;
        let end = ((bucket + 1) * frames / TRACK_OVERVIEW_BUCKETS)
            .max(start + 1)
            .min(frames);
        let mut local = 0.0f32;
        for frame in start..end {
            let offset = frame * 2;
            let magnitude = samples[offset].abs().max(samples[offset + 1].abs());
            // `f32::max` already ignores a single NaN operand; skip the bucket's NaN frames
            // explicitly so they cannot blank out valid peaks gathered from the same span.
            if !magnitude.is_nan() {
                local = local.max(magnitude.min(1.0));
            }
        }
        *peak = local.clamp(0.0, 1.0);
    }
    overview.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn assert_overview_invariants(overview: &[f32]) {
        assert_eq!(overview.len(), TRACK_OVERVIEW_BUCKETS);
        for (bucket, peak) in overview.iter().enumerate() {
            assert!(peak.is_finite(), "bucket {bucket} is not finite: {peak}");
            assert!(
                (0.0..=1.0).contains(peak),
                "bucket {bucket} is out of range: {peak}"
            );
        }
    }

    #[test]
    fn resamples_mono_to_stereo_48k() {
        let source = vec![0.5f32; 441];
        let track = Track::from_pcm("test", 44_100, 1, &source).unwrap();
        assert_eq!(track.frames(), 480);
        assert_eq!(track.frame(0), [0.5, 0.5]);
        assert!((track.duration() - 0.01).abs() < 0.0001);
    }

    #[test]
    fn overview_is_zero_for_silence() {
        let source = vec![0.0f32; 64];
        let track = Track::from_pcm("short", 48_000, 2, &source).unwrap();
        assert_overview_invariants(track.overview());
        assert!(track.overview().iter().all(|peak| *peak == 0.0));
    }

    #[test]
    fn overview_is_zero_for_empty_or_truncated_buffers() {
        for (samples, frames) in [
            (&[][..], 0),
            (&[0.5f32][..], 1),
            (&[0.5f32, -0.5][..], 0),
            (&[][..], 10),
        ] {
            let overview = peak_overview(samples, frames);
            assert_overview_invariants(&overview);
            assert!(overview.iter().all(|peak| *peak == 0.0));
        }
    }

    #[test]
    fn overview_stretches_short_tracks_across_all_buckets() {
        // Tracks shorter than the overview must not leave most buckets empty or exceed range.
        for frames in [1usize, 2, 3, 17, 64, 100, 191, 255, 383] {
            let source = vec![0.25f32; frames * 2];
            let track = Track::from_pcm("tiny", 48_000, 2, &source).unwrap();
            assert_eq!(track.frames(), frames as u64);
            assert_overview_invariants(track.overview());
            assert!(
                track
                    .overview()
                    .iter()
                    .all(|peak| (*peak - 0.25).abs() < 1.0e-6),
                "short track of {frames} frames lost its peak"
            );
        }
    }

    #[test]
    fn overview_tracks_local_peaks() {
        let mut source = vec![0.0f32; 48_000 * 2];
        for sample in &mut source[24_000 * 2..36_000 * 2] {
            *sample = 0.75;
        }
        let track = Track::from_pcm("peaks", 48_000, 2, &source).unwrap();
        let overview = track.overview();
        assert_overview_invariants(overview);
        assert!(overview.iter().any(|peak| (*peak - 0.75).abs() < 1.0e-5));
        assert!(overview.iter().take(20).all(|peak| *peak == 0.0));
    }

    #[test]
    fn overview_places_impulse_in_correct_bucket() {
        let mut source = vec![0.0f32; 48_000 * 2];
        source[24_000 * 2] = 1.0;
        source[24_000 * 2 + 1] = -1.0;
        let track = Track::from_pcm("impulse", 48_000, 2, &source).unwrap();
        let overview = track.overview();
        assert_overview_invariants(overview);
        // 24_000 / 48_000 * 384 == 192 exactly.
        assert_eq!(overview[192], 1.0);
        assert!(
            overview
                .iter()
                .enumerate()
                .all(|(bucket, peak)| { bucket == 192 || *peak == 0.0 })
        );
    }

    #[test]
    fn overview_tracks_sine_without_non_finite_values() {
        let frames = 48_000usize;
        let mut source = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let sample = (TAU * 440.0 * frame as f32 / ENGINE_RATE as f32).sin() * 0.9;
            source.push(sample);
            source.push(sample);
        }
        let track = Track::from_pcm("sine", 48_000, 2, &source).unwrap();
        let overview = track.overview();
        assert_overview_invariants(overview);
        assert!(overview.iter().all(|peak| *peak >= 0.85));
        assert!(overview.iter().all(|peak| *peak <= 0.9 + 1.0e-5));
    }

    #[test]
    fn overview_sanitizes_non_finite_and_huge_samples() {
        let mut samples = vec![0.0f32; TRACK_OVERVIEW_BUCKETS * 2];
        samples[0] = f32::NAN;
        samples[1] = f32::NAN;
        samples[2] = 0.5;
        samples[3] = 0.25;
        samples[4] = f32::INFINITY;
        samples[6] = f32::NEG_INFINITY;
        samples[8] = 3.0e38;
        samples[9] = -3.0e38;

        let overview = peak_overview(&samples, TRACK_OVERVIEW_BUCKETS);
        assert_overview_invariants(&overview);
        assert_eq!(overview[0], 0.0, "an all-NaN bucket collapses to zero");
        assert_eq!(overview[1], 0.5);
        assert_eq!(overview[2], 1.0);
        assert_eq!(overview[3], 1.0);
        assert_eq!(overview[4], 1.0);
        assert!(overview.iter().skip(5).all(|peak| *peak == 0.0));
    }

    #[test]
    fn overview_clamps_inconsistent_frame_counts() {
        // A frame count beyond the buffer used to risk overflow in the bucket math.
        let overview = peak_overview(&[0.5, 0.5], usize::MAX);
        assert_overview_invariants(&overview);
        assert!(overview.iter().all(|peak| *peak == 0.5));

        // An odd trailing sample is not a complete stereo frame and must be ignored.
        let overview = peak_overview(&[0.5, 0.5, 1.0], 2);
        assert_overview_invariants(&overview);
        assert!(overview.iter().all(|peak| *peak == 0.5));
    }

    #[test]
    fn rejects_empty_audio() {
        assert!(Track::from_pcm("empty", 48_000, 2, &[]).is_err());
    }
}
