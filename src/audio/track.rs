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

/// Source metadata paired with a decoded [`Track`] for worker-thread diagnostics.
pub(crate) struct DecodedTrack {
    pub track: Track,
    pub source_frames: u64,
    pub source_rate: u32,
    pub source_channels: u16,
}

impl Track {
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, String> {
        Ok(Self::from_file_with_info(path)?.track)
    }

    /// Decodes a file and keeps the source format alongside the normalized track.
    pub(crate) fn from_file_with_info(path: impl AsRef<Path>) -> Result<DecodedTrack, String> {
        let path = path.as_ref();
        let clip = AudioClip::from_file(path).map_err(|error| format!("{error}"))?;
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Untitled")
            .to_owned();
        let source_rate = clip.sample_rate();
        let source_channels = clip.channels();
        let source_frames = clip.total_frames();
        let track = Self::from_pcm(&name, source_rate, source_channels, clip.samples())?;
        Ok(DecodedTrack {
            track,
            source_frames,
            source_rate,
            source_channels,
        })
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
        let channel_count = usize::from(channels);
        let source_frames = samples.len() / channel_count;
        if source_frames == 0 {
            return Err("the track contains no frames".into());
        }
        // A source shorter than one engine frame still has audio worth loading, so keep at
        // least one output frame instead of rounding it away.
        let output_frames = (((source_frames as f64) * f64::from(ENGINE_RATE)
            / f64::from(sample_rate))
        .round() as usize)
            .max(1);

        let (output, overview) = if sample_rate == ENGINE_RATE {
            copy_at_engine_rate(samples, channel_count, output_frames)?
        } else {
            resample_to_engine_rate(
                samples,
                sample_rate,
                channel_count,
                source_frames,
                output_frames,
            )?
        };

        Ok(Self {
            name: name.to_owned(),
            samples: output.into(),
            overview,
            frames: output_frames as u64,
        })
    }

    pub(crate) fn with_name(mut self, name: String) -> Self {
        self.name = name;
        self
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

    /// Cheap shared handle to the interleaved 48 kHz stereo PCM.
    ///
    /// The analysis worker downmixes this on its own thread instead of decoding the file a
    /// second time when a deck already holds the track.
    pub fn samples_shared(&self) -> Arc<[f32]> {
        self.samples.clone()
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

    /// Reads a fractional frame with 4-point cubic Hermite interpolation for varispeed playback.
    #[inline]
    pub fn interpolated_frame(&self, position: f64) -> [f32; 2] {
        if !position.is_finite() || position < 0.0 {
            return [0.0, 0.0];
        }
        let index = position.floor() as u64;
        if index >= self.frames {
            return [0.0, 0.0];
        }
        let last = self.frames - 1;
        let frac = (position - index as f64) as f32;
        let p0 = self.frame(index.saturating_sub(1));
        let p1 = self.frame(index);
        let p2 = self.frame((index + 1).min(last));
        let p3 = self.frame((index + 2).min(last));
        [
            hermite(p0[0], p1[0], p2[0], p3[0], frac),
            hermite(p0[1], p1[1], p2[1], p3[1], frac),
        ]
    }
}

/// Direct 48 kHz normalization: interleaved copies with no interpolation.
fn copy_at_engine_rate(
    source: &[f32],
    channel_count: usize,
    frames: usize,
) -> Result<(Vec<f32>, Arc<[f32]>), String> {
    let mut output = output_buffer(frames)?;
    let mut overview = PeakOverview::new(frames);
    for frame in 0..frames {
        let offset = frame * channel_count;
        let left = sanitize_pcm(source[offset]);
        // Mono duplicates; wider sources keep the first stereo pair.
        let right = if channel_count > 1 {
            sanitize_pcm(source[offset + 1])
        } else {
            left
        };
        output.push(left);
        output.push(right);
        overview.observe(frame, left, right);
    }
    Ok((output, overview.finish()))
}

/// Linear resampling to 48 kHz stereo using a u32.32 fixed-point source position.
///
/// `step` is the source-frame advance per output frame in 32.32 fixed point. The accumulator
/// replaces `frame as f64 * ratio`, keeping the hot loop to integer adds/shifts and one `f32`
/// interpolation per channel. The index clamps to the last source frame, so one-frame sources,
/// extreme rates and rounding drift remain in bounds.
fn resample_to_engine_rate(
    source: &[f32],
    sample_rate: u32,
    channel_count: usize,
    source_frames: usize,
    output_frames: usize,
) -> Result<(Vec<f32>, Arc<[f32]>), String> {
    let mut output = output_buffer(output_frames)?;
    let mut overview = PeakOverview::new(output_frames);
    let last_frame = source_frames - 1;
    let step = (u64::from(sample_rate) << 32) / u64::from(ENGINE_RATE);
    let mut position = 0u64;

    for frame in 0..output_frames {
        let index = (position >> 32).min(last_frame as u64) as usize;
        let frac = (position as u32) as f32 * FRAC_SCALE;
        let current = index * channel_count;
        let next = (index + 1).min(last_frame) * channel_count;

        let left = lerp(
            sanitize_pcm(source[current]),
            sanitize_pcm(source[next]),
            frac,
        );
        let right = if channel_count > 1 {
            lerp(
                sanitize_pcm(source[current + 1]),
                sanitize_pcm(source[next + 1]),
                frac,
            )
        } else {
            left
        };
        output.push(left);
        output.push(right);
        overview.observe(frame, left, right);
        position = position.saturating_add(step);
    }
    Ok((output, overview.finish()))
}

/// `2^-32`, the fractional part of one fixed-point source frame.
const FRAC_SCALE: f32 = 1.0 / 4_294_967_296.0;

#[inline]
fn sanitize_pcm(sample: f32) -> f32 {
    if sample.is_nan() {
        0.0
    } else if sample.is_infinite() {
        sample.signum()
    } else {
        sample
    }
}

#[inline]
fn lerp(a: f32, b: f32, frac: f32) -> f32 {
    a + (b - a) * frac
}

#[inline]
fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c0 = y1;
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + c0
}

/// Allocates the single normalized output buffer once with its exact final length.
fn output_buffer(frames: usize) -> Result<Vec<f32>, String> {
    let capacity = frames
        .checked_mul(2)
        .ok_or_else(|| "the track is too long to decode".to_owned())?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(capacity)
        .map_err(|_| "not enough memory to decode the track".to_owned())?;
    Ok(output)
}

/// Incremental 384-bucket peak envelope built in the same pass as the normalized PCM.
///
/// Buckets cover `[floor(b * frames / 384), floor((b + 1) * frames / 384))`; when a track is
/// shorter than the bucket count every bucket still owns one frame, repeating the frame at its
/// start so the waveform stretches across the whole overview. `NaN` magnitudes are skipped and
/// infinite or oversized magnitudes clamp to full scale. The result is always exactly
/// [`TRACK_OVERVIEW_BUCKETS`] finite values in `0.0..=1.0`.
struct PeakOverview {
    peaks: Vec<f32>,
    starts: [usize; TRACK_OVERVIEW_BUCKETS],
    frames: usize,
    bucket: usize,
}

impl PeakOverview {
    fn new(frames: usize) -> Self {
        Self {
            peaks: vec![0.0; TRACK_OVERVIEW_BUCKETS],
            starts: std::array::from_fn(|bucket| {
                ((bucket as u128 * frames as u128) / TRACK_OVERVIEW_BUCKETS as u128) as usize
            }),
            frames,
            bucket: 0,
        }
    }

    #[inline]
    fn observe(&mut self, frame: usize, left: f32, right: f32) {
        let magnitude = left.abs().max(right.abs());
        if magnitude.is_nan() {
            return;
        }
        let magnitude = magnitude.min(1.0);
        if self.frames < TRACK_OVERVIEW_BUCKETS {
            // Short tracks stretch: every bucket consumes the frame at its start position.
            while self.bucket < TRACK_OVERVIEW_BUCKETS && self.starts[self.bucket] == frame {
                let peak = &mut self.peaks[self.bucket];
                *peak = peak.max(magnitude);
                self.bucket += 1;
            }
        } else {
            while self.bucket + 1 < TRACK_OVERVIEW_BUCKETS && frame >= self.starts[self.bucket + 1]
            {
                self.bucket += 1;
            }
            let peak = &mut self.peaks[self.bucket];
            *peak = peak.max(magnitude);
        }
    }

    fn finish(self) -> Arc<[f32]> {
        self.peaks.into()
    }
}

/// Test-only reference builder over an already-normalized stereo buffer.
#[cfg(test)]
fn peak_overview(samples: &[f32], frames: usize) -> Arc<[f32]> {
    // An inconsistent `frames` count is clamped to the frames actually present, so malformed
    // buffers can never read past an odd trailing sample.
    let frames = frames.min(samples.len() / 2);
    let mut overview = PeakOverview::new(frames);
    for frame in 0..frames {
        let offset = frame * 2;
        overview.observe(frame, samples[offset], samples[offset + 1]);
    }
    overview.finish()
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

        // The fused production pass must sanitize exactly like the reference helper.
        let track = Track::from_pcm("sanitize", ENGINE_RATE, 2, &samples).unwrap();
        assert_eq!(track.overview(), &overview[..]);
        assert_overview_invariants(track.overview());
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

    #[test]
    fn from_file_reports_source_format_and_normalizes() {
        let path =
            std::env::temp_dir().join(format!("slktr-track-decode-{}.wav", std::process::id()));
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..441 {
            writer.write_sample(0.25f32).unwrap();
            writer.write_sample(-0.25f32).unwrap();
        }
        writer.finalize().unwrap();

        let decoded = Track::from_file_with_info(&path).unwrap();
        assert_eq!(decoded.source_frames, 441);
        assert_eq!(decoded.source_rate, 44_100);
        assert_eq!(decoded.source_channels, 2);
        assert_eq!(decoded.track.frames(), 480);
        assert!((decoded.track.duration() - 0.01).abs() < 1.0e-9);
        assert_overview_invariants(decoded.track.overview());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn exact_48k_stereo_passes_samples_through() {
        let frames = 1_000usize;
        let mut source = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let left = (frame as f32 * 0.017).sin() * 0.9;
            let right = (frame as f32 * 0.011).cos() * 0.7;
            source.push(left);
            source.push(right);
        }

        let track = Track::from_pcm("stereo", 48_000, 2, &source).unwrap();
        assert_eq!(track.frames(), frames as u64);
        for frame in 0..frames {
            assert_eq!(
                track.frame(frame as u64),
                [source[frame * 2], source[frame * 2 + 1]]
            );
        }
        assert_overview_invariants(track.overview());
    }

    #[test]
    fn exact_48k_mono_duplicates_to_stereo() {
        let source: Vec<f32> = (0..777).map(|frame| frame as f32 * 0.001).collect();
        let track = Track::from_pcm("mono", 48_000, 1, &source).unwrap();
        assert_eq!(track.frames(), source.len() as u64);
        for (frame, sample) in source.iter().enumerate() {
            assert_eq!(track.frame(frame as u64), [*sample, *sample]);
        }
    }

    #[test]
    fn exact_48k_multichannel_keeps_first_two_channels() {
        let source = [0.1f32, 0.2, 0.9, 0.3, 0.4, 0.8, 0.5, 0.6, 0.7];
        let track = Track::from_pcm("wide", 48_000, 3, &source).unwrap();
        assert_eq!(track.frames(), 3);
        assert_eq!(track.frame(0), [0.1, 0.2]);
        assert_eq!(track.frame(1), [0.3, 0.4]);
        assert_eq!(track.frame(2), [0.5, 0.6]);

        // Resampled wide sources keep the same first-two-channel mapping.
        let wide = [
            0.1f32, 0.2, 0.9, 0.3, 0.4, 0.8, 0.5, 0.6, 0.7, 0.7, 0.6, 0.5,
        ];
        let track = Track::from_pcm("wide resampled", 96_000, 3, &wide).unwrap();
        assert_eq!(track.frames(), 2);
        assert_eq!(track.frame(0), [0.1, 0.2]);
        assert_eq!(track.frame(1), [0.5, 0.6]);
    }

    #[test]
    fn resamples_44_1k_to_48k_frame_count_and_duration() {
        let source_frames = 44_100usize;
        let mut source = Vec::with_capacity(source_frames * 2);
        for _ in 0..source_frames {
            source.push(0.25);
            source.push(-0.75);
        }
        let track = Track::from_pcm("cd", 44_100, 2, &source).unwrap();
        assert_eq!(track.frames(), 48_000);
        assert!((track.duration() - 1.0).abs() < 1.0e-9);
        for frame in [0u64, 1, 12_345, 47_999] {
            let sample = track.frame(frame);
            assert!((sample[0] - 0.25).abs() < 1.0e-6, "{frame}: {sample:?}");
            assert!((sample[1] + 0.75).abs() < 1.0e-6, "{frame}: {sample:?}");
        }
        assert_overview_invariants(track.overview());
    }

    #[test]
    fn downsamples_96k_by_two() {
        let source_frames = 9_600usize;
        let mut source = Vec::with_capacity(source_frames * 2);
        for frame in 0..source_frames {
            let left = frame as f32 / source_frames as f32;
            source.push(left);
            source.push(-left);
        }
        let track = Track::from_pcm("96k", 96_000, 2, &source).unwrap();
        assert_eq!(track.frames(), 4_800);
        assert!((track.duration() - 0.1).abs() < 1.0e-9);
        for output_frame in [0usize, 1, 100, 4_799] {
            let source_frame = output_frame * 2;
            let sample = track.frame(output_frame as u64);
            assert!(
                (sample[0] - source[source_frame * 2]).abs() < 1.0e-6,
                "frame {output_frame}: {sample:?}"
            );
            assert!(
                (sample[1] - source[source_frame * 2 + 1]).abs() < 1.0e-6,
                "frame {output_frame}: {sample:?}"
            );
        }
        assert_overview_invariants(track.overview());
    }

    #[test]
    fn upsamples_24k_with_linear_interpolation() {
        let source_frames = 2_400usize;
        let mut source = Vec::with_capacity(source_frames * 2);
        for frame in 0..source_frames {
            source.push(frame as f32);
            source.push(-0.5 * frame as f32);
        }
        let track = Track::from_pcm("24k", 24_000, 2, &source).unwrap();
        assert_eq!(track.frames(), 4_800);
        assert!((track.duration() - 0.1).abs() < 1.0e-9);

        // 24 kHz -> 48 kHz has a half-frame step, so odd outputs sit midway between frames.
        for (output_frame, first, second, frac) in [
            (0u64, 0usize, 1usize, 0.0f32),
            (1, 0, 1, 0.5),
            (2, 1, 2, 0.0),
            (3, 1, 2, 0.5),
            (4_799, 2_399, 2_399, 0.5),
        ] {
            let sample = track.frame(output_frame);
            let expected_left = first as f32 + (second as f32 - first as f32) * frac;
            let expected_right = -0.5 * expected_left;
            assert!(
                (sample[0] - expected_left).abs() < 1.0e-5,
                "frame {output_frame}: {sample:?} != {expected_left}"
            );
            assert!(
                (sample[1] - expected_right).abs() < 1.0e-5,
                "frame {output_frame}: {sample:?} != {expected_right}"
            );
        }
        assert_overview_invariants(track.overview());
    }

    #[test]
    fn one_frame_sources_and_extreme_rates_stay_in_bounds() {
        for sample_rate in [44_100u32, 48_000, 96_000, 192_000] {
            let track = Track::from_pcm("one", sample_rate, 2, &[0.25, -0.5]).unwrap();
            assert!(
                track.frames() >= 1,
                "{sample_rate} Hz dropped a one-frame source"
            );
            assert_eq!(track.frame(0), [0.25, -0.5], "{sample_rate} Hz");
            assert_overview_invariants(track.overview());
        }

        // A 1 Hz mono frame stretches to a full second of duplicated output; the fixed-point
        // index must clamp instead of reading past the single source frame.
        let track = Track::from_pcm("slow", 1, 1, &[0.75]).unwrap();
        assert_eq!(track.frames(), 48_000);
        assert!((track.duration() - 1.0).abs() < 1.0e-9);
        for frame in [0u64, 1, 23_999, 47_999] {
            assert_eq!(track.frame(frame), [0.75, 0.75], "frame {frame}");
        }
        assert_overview_invariants(track.overview());
        assert!(track.overview().iter().all(|peak| *peak == 0.75));
    }

    #[test]
    fn fused_overview_matches_reference_buckets() {
        // 48 kHz fast path: the fused envelope must equal the reference bucket scan.
        let frames = 48_000usize;
        let mut source = vec![0.0f32; frames * 2];
        source[12_345 * 2] = 0.8;
        source[36_000 * 2 + 1] = -0.6;
        let track = Track::from_pcm("peaks", 48_000, 2, &source).unwrap();
        let expected = peak_overview(&source, frames);
        assert_eq!(track.overview(), &expected[..]);
        assert_overview_invariants(track.overview());

        // Resampled path: rebuild the normalized frames, then compare the fused overview.
        let source = benchmark_source(0.25, 44_100);
        let track = Track::from_pcm("resampled peaks", 44_100, 2, &source).unwrap();
        let mut normalized = Vec::with_capacity(track.frames() as usize * 2);
        for frame in 0..track.frames() {
            let sample = track.frame(frame);
            normalized.push(sample[0]);
            normalized.push(sample[1]);
        }
        let expected = peak_overview(&normalized, track.frames() as usize);
        assert_eq!(track.overview(), &expected[..]);
        assert_overview_invariants(track.overview());
    }

    /// Builds a deterministic, music-like stereo source without random state.
    fn benchmark_source(seconds: f64, sample_rate: u32) -> Vec<f32> {
        let frames = (seconds * f64::from(sample_rate)) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        let step = std::f32::consts::TAU * 220.0 / sample_rate as f32;
        for frame in 0..frames {
            let fundamental = (step * frame as f32).sin() * 0.5;
            let overtone = (step * 3.0 * frame as f32).sin() * 0.15;
            samples.push(fundamental + overtone);
            samples.push(fundamental * 0.8 - overtone);
        }
        samples
    }

    #[test]
    fn benchmark_decode_throughput() {
        use std::time::Instant;

        // The task asks for real numbers from both a short dub/sample and a multi-minute track.
        // Correctness only is asserted so the test never fails on a slow or shared machine.
        for (label, seconds, sample_rate) in [
            ("short 6 s 48 kHz stereo", 6.0, 48_000u32),
            ("short 6 s 44.1 kHz stereo", 6.0, 44_100u32),
            ("long 180 s 44.1 kHz stereo", 180.0, 44_100u32),
        ] {
            let source = benchmark_source(seconds, sample_rate);
            let source_frames = source.len() / 2;
            let expected_frames = ((source_frames as f64) * f64::from(ENGINE_RATE)
                / f64::from(sample_rate))
            .round() as u64;

            let started = Instant::now();
            let track = Track::from_pcm(label, sample_rate, 2, &source).unwrap();
            let elapsed = started.elapsed();

            let output_frames = track.frames();
            let output_samples = output_frames * 2;
            let elapsed_seconds = elapsed.as_secs_f64();
            let throughput = output_samples as f64 / elapsed_seconds / 1.0e6;
            let realtime = if elapsed_seconds > 0.0 {
                seconds / elapsed_seconds
            } else {
                f64::INFINITY
            };
            eprintln!(
                "decode benchmark [{label}]: {output_frames} frames in {:.2} ms \
                 ({throughput:.1} M output samples/s, {realtime:.0}x realtime)",
                elapsed_seconds * 1.0e3
            );

            assert_eq!(output_frames, expected_frames);
            assert!((track.duration() - seconds).abs() < 1.0e-3);
            assert_eq!(track.overview().len(), TRACK_OVERVIEW_BUCKETS);
            assert!(
                track
                    .overview()
                    .iter()
                    .all(|peak| peak.is_finite() && (0.0..=1.0).contains(peak))
            );
            let first = track.frame(0);
            assert!(first[0].is_finite() && first[1].is_finite());
        }
    }

    #[test]
    #[ignore = "release-mode full-file load benchmark; run with --ignored --nocapture"]
    fn benchmark_full_track_load_4min_release() {
        use std::path::PathBuf;

        const SECONDS: u32 = 240;
        const RATE: u32 = 44_100;
        let dir = PathBuf::from("target/tmp-bench");
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("slktr-4min-44.1k-stereo.wav");
        write_bench_wav(&wav, SECONDS, RATE);

        let wav_size = std::fs::metadata(&wav).map_or(0, |meta| meta.len());
        eprintln!(
            "\nfull track load benchmark [{SECONDS} s, {RATE} Hz stereo, 16-bit WAV, \
             {:.1} MB, {} profile]",
            wav_size as f64 / 1.0e6,
            if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            }
        );
        let _ = bench_one_file("WAV", &wav, SECONDS);

        // Optional container coverage. ffmpeg is only used by this ignored benchmark; if it
        // is not installed the format is skipped and the WAV results stay authoritative.
        for (label, extension, args) in [
            ("FLAC", "flac", &["-c:a", "flac"][..]),
            (
                "MP3 320k",
                "mp3",
                &["-c:a", "libmp3lame", "-b:a", "320k"][..],
            ),
        ] {
            let encoded = dir.join(format!("slktr-4min-44.1k-stereo.{extension}"));
            if !encoded.exists() && !ffmpeg_encode(&wav, &encoded, args) {
                eprintln!("{label}: skipped (ffmpeg encoder unavailable)");
                continue;
            }
            let _ = bench_one_file(label, &encoded, SECONDS);
        }
    }

    fn write_bench_wav(path: &Path, seconds: u32, sample_rate: u32) {
        let expected_samples = u64::from(seconds) * u64::from(sample_rate) * 2;
        if std::fs::metadata(path).is_ok_and(|meta| meta.len() > expected_samples * 2) {
            return; // Reuse the fixture across runs.
        }
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        let frames = seconds * sample_rate;
        let step = std::f32::consts::TAU * 220.0 / sample_rate as f32;
        let started = std::time::Instant::now();
        for frame in 0..frames {
            let fundamental = (step * frame as f32).sin();
            let overtone = (step * 3.0 * frame as f32).sin() * 0.2;
            let left = ((fundamental * 0.4 + overtone * 0.1) * 32_767.0) as i16;
            let right = ((fundamental * 0.32 - overtone * 0.12) * 32_767.0) as i16;
            writer.write_sample(left).unwrap();
            writer.write_sample(right).unwrap();
        }
        writer.finalize().unwrap();
        eprintln!(
            "generated benchmark WAV in {:.0} ms",
            started.elapsed().as_secs_f64() * 1.0e3
        );
    }

    fn ffmpeg_encode(input: &Path, output: &Path, codec_args: &[&str]) -> bool {
        let status = std::process::Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-i"])
            .arg(input)
            .args(codec_args)
            .arg(output)
            .status();
        status.is_ok_and(|status| status.success()) && output.exists()
    }

    fn bench_one_file(label: &str, path: &Path, seconds: u32) -> Track {
        use rune::AudioTrim;
        use std::time::Instant;

        let started = Instant::now();
        let bytes = std::fs::read(path).unwrap();
        let read = started.elapsed();

        let started = Instant::now();
        let clip = AudioClip::decode_with_hint(
            bytes,
            path.extension().and_then(|extension| extension.to_str()),
            AudioTrim::Auto,
        )
        .unwrap();
        let decode = started.elapsed();
        let source_frames = clip.total_frames();
        let source_rate = clip.sample_rate();
        let source_channels = clip.channels();

        let started = Instant::now();
        let track = Track::from_pcm(label, source_rate, source_channels, clip.samples()).unwrap();
        let convert = started.elapsed();

        let started = Instant::now();
        let full = Track::from_file(path).unwrap();
        let total = started.elapsed();

        assert_eq!(full.frames(), track.frames());
        assert_eq!(track.overview().len(), TRACK_OVERVIEW_BUCKETS);
        assert!(
            track
                .overview()
                .iter()
                .all(|peak| peak.is_finite() && (0.0..=1.0).contains(peak))
        );

        let total_seconds = total.as_secs_f64().max(1.0e-9);
        let output_samples = track.frames() * 2;
        let throughput = output_samples as f64 / total_seconds / 1.0e6;
        let realtime = f64::from(seconds) / total_seconds;
        eprintln!(
            "{label}: {source_frames} source frames @ {source_rate} Hz x{source_channels} \
             -> {} output frames\n  file read: {:.1} ms\n  \
             Symphonia decode + f32 PCM: {:.1} ms\n  \
             resample + 384-bucket overview: {:.1} ms\n  staged total: {:.1} ms\n  \
             Track::from_file total (full path): {:.1} ms\n  throughput: {:.1} M output \
             samples/s, {realtime:.0}x realtime",
            track.frames(),
            read.as_secs_f64() * 1.0e3,
            decode.as_secs_f64() * 1.0e3,
            convert.as_secs_f64() * 1.0e3,
            (read + decode + convert).as_secs_f64() * 1.0e3,
            total_seconds * 1.0e3,
            throughput,
        );
        track
    }
}
