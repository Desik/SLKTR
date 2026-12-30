//! Decoded tracks, normalized to stereo at the engine's sample rate.
//!
//! Every [`Track`] keeps the rate it was made for. Frame positions, loops and cues count that
//! track's own frames, so a track loaded before the engine rate changed still plays correctly.
#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
/// The engine rate when the user has not chosen one. Running engines use their own rate.
pub const ENGINE_RATE: u32 = 48_000;
/// The rates the engine can run at.
pub const ENGINE_RATES: [u32; 2] = [44_100, 48_000];
/// Maximum interleaved stereo `f32` samples kept in one decoded [`Track`] (1 GiB of PCM).
pub const MAX_DECODED_SAMPLES: usize = 268_435_456;
const MAX_DECODED_FRAMES: usize = MAX_DECODED_SAMPLES / 2;

static PLAYBACK_DECODES: AtomicUsize = AtomicUsize::new(0);

/// True while any deck or sample-pad playback decode is running on a worker/control thread.
///
/// Analysis workers consult this to yield bulk decoding while playback is loading a track. This
/// only covers playback decodes, never analysis' own decode work, and never touches the audio
/// thread.
pub fn playback_decode_active() -> bool {
    PLAYBACK_DECODES.load(Ordering::Acquire) > 0
}

/// RAII guard for one playback decode; `Drop` clears the count even on errors or cancellation.
pub struct PlaybackDecodeGuard {
    _private: (),
}

impl PlaybackDecodeGuard {
    pub fn enter() -> Self {
        PLAYBACK_DECODES.fetch_add(1, Ordering::AcqRel);
        Self { _private: () }
    }
}

impl Drop for PlaybackDecodeGuard {
    fn drop(&mut self) {
        PLAYBACK_DECODES.fetch_sub(1, Ordering::AcqRel);
    }
}
/// Fixed resolution of the stereo peak envelope carried with every decoded [`Track`].
///
/// The overview is built on the decoding thread, so the audio callback and Rune UI only ever
/// read an `Arc<[f32]>` alongside the PCM. 384 buckets give the widest deck well a crisp
/// waveform without making a rebuild expensive.
pub const TRACK_OVERVIEW_BUCKETS: usize = 384;
/// Frames aggregated per high-resolution zoomed waveform peak bucket (~2.67 ms at 48 kHz).
pub const ZOOM_PEAK_STRIDE_FRAMES: usize = 128;

#[derive(Clone)]
pub struct Track {
    name: String,
    samples: Arc<[f32]>,
    overview: Arc<[f32]>,
    zoom_peaks: Arc<[f32]>,
    frames: u64,
    sample_rate: u32,
}

/// Source metadata paired with a decoded [`Track`] for worker-thread diagnostics.
pub struct DecodedTrack {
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
    pub fn from_file_with_info(path: impl AsRef<Path>) -> Result<DecodedTrack, String> {
        Self::from_file_with_info_cancellable(path, || false)
    }

    pub fn from_file_with_info_cancellable(
        path: impl AsRef<Path>,
        cancelled: impl Fn() -> bool,
    ) -> Result<DecodedTrack, String> {
        Self::decode_file_at(path, ENGINE_RATE, cancelled)
    }

    /// Decodes a file for an engine at `engine_rate`, checking `cancelled` before and during streaming decode/resampling so a
    /// superseded worker stops promptly. Only the normalized output is buffered; raw source PCM
    /// flows through packet-sized buffers directly into the resampler.
    pub fn decode_file_at(
        path: impl AsRef<Path>,
        engine_rate: u32,
        cancelled: impl Fn() -> bool,
    ) -> Result<DecodedTrack, String> {
        let path = path.as_ref();
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Untitled")
            .to_owned();
        let check = || cancelled();
        if check() {
            return Err("load superseded".into());
        }
        let mut sample_rate = 0;
        let mut channels = 0;
        let mut source_frames = 0u64;
        let mut resampler = None;
        let mut output = StreamOutput::new(None, &check)?;
        super::packets::read_packets(path, &check, |rate, count, samples, estimate| {
            if count == 0 || rate == 0 || rate > 768_000 {
                return Err("Unsupported audio stream format".into());
            }
            if resampler.is_none() {
                sample_rate = rate;
                channels = count;
                let frames = estimate.map(|n| {
                    (n as f64 * f64::from(engine_rate) / f64::from(rate)).round() as usize
                });
                output = StreamOutput::new(frames, &check)?;
                resampler = Some(StreamingResampler::new(rate, engine_rate)?);
            } else if rate != sample_rate || count != channels {
                return Err("Audio stream format changed mid-track".into());
            }
            let processor = resampler.as_mut().expect("initialized above");
            for frame in samples.chunks_exact(usize::from(count)) {
                let left = sanitize_pcm(frame[0]);
                let right = frame.get(1).copied().map_or(left, sanitize_pcm);
                processor.push_frame([left, right], &mut |l, r| output.push(l, r))?;
                source_frames += 1;
            }
            Ok(())
        })?;
        let Some(mut processor) = resampler else {
            return Err("the track contains no audio".into());
        };
        {
            let mut emit = |left, right| output.push(left, right);
            processor.finish(&mut emit)?;
        }
        if cancelled() {
            return Err("load superseded".into());
        }
        let (normalized, output_frames) = output.into_normalized()?;
        Ok(DecodedTrack {
            track: Self::from_normalized(&name, normalized, output_frames, engine_rate),
            source_frames,
            source_rate: sample_rate,
            source_channels: channels,
        })
    }

    pub fn from_pcm(
        name: &str,
        sample_rate: u32,
        channels: u16,
        samples: &[f32],
    ) -> Result<Self, String> {
        Self::from_pcm_at(name, ENGINE_RATE, sample_rate, channels, samples)
    }

    /// Builds a track for an engine at `engine_rate` from PCM at `sample_rate`.
    pub fn from_pcm_at(
        name: &str,
        engine_rate: u32,
        sample_rate: u32,
        channels: u16,
        samples: &[f32],
    ) -> Result<Self, String> {
        let (normalized, output_frames) =
            normalize_pcm(samples, sample_rate, channels, engine_rate, None)?;
        Ok(Self::from_normalized(
            name,
            normalized,
            output_frames,
            engine_rate,
        ))
    }

    fn from_normalized(
        name: &str,
        normalized: NormalizedPcm,
        frames: usize,
        sample_rate: u32,
    ) -> Self {
        Self {
            name: name.to_owned(),
            samples: normalized.samples.into(),
            overview: normalized.overview,
            zoom_peaks: normalized.zoom_peaks,
            frames: frames as u64,
            sample_rate,
        }
    }

    pub fn with_name(mut self, name: String) -> Self {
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
        self.seconds_at(self.frames)
    }

    /// The rate of this track's frames.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// The nearest frame to a time in seconds. Negative and invalid times give the first frame.
    pub fn frame_at(&self, seconds: f64) -> u64 {
        (seconds * f64::from(self.sample_rate)).round().max(0.0) as u64
    }

    /// The time of a frame in seconds.
    pub fn seconds_at(&self, frame: u64) -> f64 {
        frame as f64 / f64::from(self.sample_rate)
    }

    /// Track frames that pass during one frame of an engine at `engine_rate`, at normal speed.
    /// Exactly `1.0` when both rates are the same.
    #[inline]
    pub fn step_at(&self, engine_rate: u32) -> f64 {
        if self.sample_rate == engine_rate {
            1.0
        } else {
            f64::from(self.sample_rate) / f64::from(engine_rate)
        }
    }

    /// A fixed-size stereo peak envelope in `0.0..=1.0`, built off the audio thread.
    pub fn overview(&self) -> &[f32] {
        &self.overview
    }

    /// Cheap shared handle to the same overview for the UI.
    pub fn overview_arc(&self) -> Arc<[f32]> {
        self.overview.clone()
    }

    /// High-resolution peak envelope quantized in [`ZOOM_PEAK_STRIDE_FRAMES`] steps.
    #[cfg(test)]
    pub fn zoom_peaks(&self) -> &[f32] {
        &self.zoom_peaks
    }

    /// Cheap shared handle to [`Self::zoom_peaks`] for zero-allocation zoomed waveform rendering.
    pub fn zoom_peaks_arc(&self) -> Arc<[f32]> {
        self.zoom_peaks.clone()
    }

    /// Cheap shared handle to the interleaved stereo PCM at [`Self::sample_rate`].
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

/// Stereo PCM at the engine rate with its peak envelopes.
struct NormalizedPcm {
    samples: Vec<f32>,
    overview: Arc<[f32]>,
    zoom_peaks: Arc<[f32]>,
}

/// Frames between cancellation checks while normalizing long files.
const CANCEL_CHECK_STRIDE: usize = 16_384;

fn decoded_limit_error() -> String {
    format!("the track exceeds the decoded sample limit of {MAX_DECODED_SAMPLES} samples")
}

fn check_cancelled(cancelled: Option<&dyn Fn() -> bool>) -> Result<(), String> {
    if cancelled.is_some_and(|is_cancelled| is_cancelled()) {
        Err("load superseded".into())
    } else {
        Ok(())
    }
}

fn ensure_decoded_frame_limit(frames: usize) -> Result<(), String> {
    if frames > MAX_DECODED_FRAMES {
        Err(decoded_limit_error())
    } else {
        Ok(())
    }
}

fn target_output_frames(
    source_frames: usize,
    sample_rate: u32,
    engine_rate: u32,
) -> Result<usize, String> {
    let frames = ((source_frames as f64) * f64::from(engine_rate) / f64::from(sample_rate)).round();
    if !frames.is_finite() || frames > MAX_DECODED_FRAMES as f64 {
        return Err(decoded_limit_error());
    }
    Ok((frames as usize).max(1))
}

/// Fixed-size normalized output used by in-memory normalization; enforces the decoded cap and
/// fuses overview/zoom peak collection into the single normalization pass.
struct DecodeOutput<'a> {
    samples: Vec<f32>,
    overview: PeakOverview,
    zoom_peaks: ZoomPeaks,
    frames: usize,
    expected_frames: usize,
    cancelled: Option<&'a dyn Fn() -> bool>,
}

impl<'a> DecodeOutput<'a> {
    fn new(frames: usize, cancelled: Option<&'a dyn Fn() -> bool>) -> Result<Self, String> {
        let samples = output_buffer(frames)?;
        Ok(Self {
            samples,
            overview: PeakOverview::new(frames),
            zoom_peaks: ZoomPeaks::new(frames),
            frames: 0,
            expected_frames: frames,
            cancelled,
        })
    }

    #[inline]
    fn push(&mut self, left: f32, right: f32) -> Result<(), String> {
        if self.frames.is_multiple_of(CANCEL_CHECK_STRIDE) {
            check_cancelled(self.cancelled)?;
        }
        if self.frames >= self.expected_frames {
            return Err("the track is too long to decode".into());
        }
        self.samples.push(left);
        self.samples.push(right);
        self.overview.observe(self.frames, left, right);
        self.zoom_peaks.observe(self.frames, left, right);
        self.frames += 1;
        Ok(())
    }

    fn finish(self) -> Result<(NormalizedPcm, usize), String> {
        if self.frames != self.expected_frames {
            return Err("audio decode produced an unexpected frame count".into());
        }
        Ok((
            NormalizedPcm {
                samples: self.samples,
                overview: self.overview.finish(),
                zoom_peaks: self.zoom_peaks.finish(),
            },
            self.frames,
        ))
    }
}

/// Append-only normalized output for streaming decode where the final frame count is only known
/// at end-of-stream. Capacity grows in bounded steps up to the decoded cap and peaks are built in
/// one post-decode pass over the already-normalized stereo buffer.
struct StreamOutput<'a> {
    samples: Vec<f32>,
    frames: usize,
    cancelled: &'a dyn Fn() -> bool,
}

impl<'a> StreamOutput<'a> {
    fn new(
        estimated_frames: Option<usize>,
        cancelled: &'a dyn Fn() -> bool,
    ) -> Result<Self, String> {
        let mut samples = Vec::new();
        if let Some(frames) = estimated_frames {
            ensure_decoded_frame_limit(frames)?;
            let capacity = frames
                .checked_mul(2)
                .ok_or_else(|| "the track is too long to decode".to_owned())?;
            samples
                .try_reserve_exact(capacity)
                .map_err(|_| "not enough memory to decode the track".to_owned())?;
        }
        Ok(Self {
            samples,
            frames: 0,
            cancelled,
        })
    }

    #[inline]
    fn push(&mut self, left: f32, right: f32) -> Result<(), String> {
        if self.frames >= MAX_DECODED_FRAMES {
            return Err(decoded_limit_error());
        }
        if self.frames.is_multiple_of(CANCEL_CHECK_STRIDE) && (self.cancelled)() {
            return Err("load superseded".into());
        }
        if self.samples.len() + 2 > self.samples.capacity() {
            let len = self.samples.len();
            let headroom = MAX_DECODED_SAMPLES - len;
            let grow = self
                .samples
                .capacity()
                .max(64)
                .saturating_mul(2)
                .min(headroom)
                .max(2);
            self.samples
                .try_reserve_exact(grow)
                .map_err(|_| "not enough memory to decode the track".to_owned())?;
        }
        self.samples.push(left);
        self.samples.push(right);
        self.frames += 1;
        Ok(())
    }

    fn into_normalized(self) -> Result<(NormalizedPcm, usize), String> {
        if self.frames == 0 {
            return Err("the track contains no audio".into());
        }
        let (overview, zoom_peaks) = envelopes_from_stereo(&self.samples, self.frames);
        Ok((
            NormalizedPcm {
                samples: self.samples,
                overview,
                zoom_peaks,
            },
            self.frames,
        ))
    }
}

/// Builds both peak envelopes from an already-normalized stereo buffer.
fn envelopes_from_stereo(samples: &[f32], frames: usize) -> (Arc<[f32]>, Arc<[f32]>) {
    let frames = frames.min(samples.len() / 2);
    let mut overview = PeakOverview::new(frames);
    let mut zoom_peaks = ZoomPeaks::new(frames);
    for frame in 0..frames {
        let offset = frame * 2;
        let left = samples[offset];
        let right = samples[offset + 1];
        overview.observe(frame, left, right);
        zoom_peaks.observe(frame, left, right);
    }
    (overview.finish(), zoom_peaks.finish())
}

/// High-quality streaming resampler selection.
///
/// - Sources at the engine rate pass straight through.
/// - Higher-rate sources (48 kHz on a 44.1 kHz engine, 88.2/96/192 kHz and so on) use a windowed-sinc
///   polyphase FIR low-pass, computed while decoding so raw PCM never accumulates.
/// - Lower rates keep the existing linear interpolation behavior.
/// - Rare high-rate ratios with very large denominators fall back to streaming linear
///   interpolation instead of building an enormous phase table.
enum StreamingResampler {
    Direct,
    Linear(LinearResampler),
    Sinc(SincResampler),
}

impl StreamingResampler {
    fn new(sample_rate: u32, engine_rate: u32) -> Result<Self, String> {
        if sample_rate == engine_rate {
            return Ok(Self::Direct);
        }
        if sample_rate > engine_rate
            && sample_rate <= 192_000
            && let Some(sinc) = SincResampler::new(sample_rate, engine_rate)?
        {
            return Ok(Self::Sinc(sinc));
        }
        Ok(Self::Linear(LinearResampler::new(sample_rate, engine_rate)))
    }

    fn push_frame<E: FnMut(f32, f32) -> Result<(), String>>(
        &mut self,
        frame: [f32; 2],
        emit: &mut E,
    ) -> Result<(), String> {
        match self {
            Self::Direct => emit(frame[0], frame[1]),
            Self::Linear(linear) => linear.push_frame(frame, emit),
            Self::Sinc(sinc) => sinc.push_frame(frame, emit),
        }
    }

    fn finish<E: FnMut(f32, f32) -> Result<(), String>>(
        &mut self,
        emit: &mut E,
    ) -> Result<(), String> {
        match self {
            Self::Direct => Ok(()),
            Self::Linear(linear) => linear.finish(emit),
            Self::Sinc(sinc) => sinc.finish(emit),
        }
    }
}

/// Streaming linear interpolator with a small lookahead ring; mirrors the in-memory linear path.
struct LinearResampler {
    sample_rate: u32,
    engine_rate: u32,
    step: u64,
    position: u64,
    emitted: usize,
    ring: Vec<[f32; 2]>,
    mask: usize,
    loaded: usize,
}

impl LinearResampler {
    fn new(sample_rate: u32, engine_rate: u32) -> Self {
        let max_advance = (u64::from(sample_rate) / u64::from(engine_rate)).max(1) as usize;
        let capacity = (max_advance + 8).next_power_of_two();
        Self {
            sample_rate,
            engine_rate,
            step: (u64::from(sample_rate) << 32) / u64::from(engine_rate),
            position: 0,
            emitted: 0,
            ring: vec![[0.0; 2]; capacity],
            mask: capacity - 1,
            loaded: 0,
        }
    }

    fn push_frame<E: FnMut(f32, f32) -> Result<(), String>>(
        &mut self,
        frame: [f32; 2],
        emit: &mut E,
    ) -> Result<(), String> {
        self.ring[self.loaded & self.mask] = frame;
        self.loaded = self
            .loaded
            .checked_add(1)
            .ok_or_else(|| "the track is too long to decode".to_owned())?;
        loop {
            let index = (self.position >> 32) as usize;
            if index.saturating_add(1) >= self.loaded {
                break;
            }
            self.emit_next(emit)?;
        }
        Ok(())
    }

    fn finish<E: FnMut(f32, f32) -> Result<(), String>>(
        &mut self,
        emit: &mut E,
    ) -> Result<(), String> {
        if self.loaded == 0 {
            return Err("the track contains no audio".into());
        }
        let target = target_output_frames(self.loaded, self.sample_rate, self.engine_rate)?;
        if self.emitted > target {
            return Err("audio decode produced an unexpected frame count".into());
        }
        while self.emitted < target {
            self.emit_next(emit)?;
        }
        Ok(())
    }

    fn emit_next<E: FnMut(f32, f32) -> Result<(), String>>(
        &mut self,
        emit: &mut E,
    ) -> Result<(), String> {
        let index = (self.position >> 32) as usize;
        let last = self.loaded.saturating_sub(1);
        let current = self.ring[index.min(last) & self.mask];
        let next = self.ring[index.saturating_add(1).min(last) & self.mask];
        let frac = (self.position as u32) as f32 * FRAC_SCALE;
        emit(
            lerp(current[0], next[0], frac),
            lerp(current[1], next[1], frac),
        )?;
        self.position = self.position.saturating_add(self.step);
        self.emitted += 1;
        Ok(())
    }
}

const MAX_POLYPHASE_PHASES: usize = 1024;
const RESAMPLER_ZERO_CROSSINGS: f64 = 32.0;
const RESAMPLER_KAISER_BETA: f64 = 9.0;
const RESAMPLER_CUTOFF_GUARD: f64 = 0.91;

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    a.max(1)
}

fn bessel_i0(x: f64) -> f64 {
    let y = x * x * 0.25;
    let mut sum = 1.0;
    let mut term = 1.0;
    for k in 1..=64 {
        let kf = k as f64;
        term *= y / (kf * kf);
        sum += term;
        if term <= sum * 1.0e-16 {
            break;
        }
    }
    sum
}

/// Polyphase windowed-sinc FIR coefficients for a rational downsampling ratio.
struct SincKernel {
    half: usize,
    taps: usize,
    coeffs: Vec<f32>,
}

impl SincKernel {
    fn new(up: u64, down: u64) -> Result<Self, String> {
        let ratio = up as f64 / down as f64;
        let cutoff = 0.5 / ratio * RESAMPLER_CUTOFF_GUARD;
        let half_width = RESAMPLER_ZERO_CROSSINGS * ratio / RESAMPLER_CUTOFF_GUARD;
        let half = (half_width.ceil() as usize).max(1);
        let taps = half
            .checked_mul(2)
            .and_then(|value| value.checked_add(1))
            .ok_or_else(|| "the track is too long to decode".to_owned())?;
        let rows = usize::try_from(down)
            .map_err(|_| "the track has an unsupported sample rate".to_owned())?;
        let total = rows
            .checked_mul(taps)
            .ok_or_else(|| "the track has an unsupported sample rate".to_owned())?;
        let mut coeffs = Vec::new();
        coeffs
            .try_reserve_exact(total)
            .map_err(|_| "not enough memory to decode the track".to_owned())?;
        let i0_beta = bessel_i0(RESAMPLER_KAISER_BETA);
        for row in 0..rows {
            let frac = row as f64 / down as f64;
            let start = coeffs.len();
            let mut sum = 0.0f64;
            for offset in -(half as isize)..=(half as isize) {
                let x = frac - offset as f64;
                let ax = x.abs();
                let coeff = if ax >= half_width {
                    0.0
                } else {
                    let y = 2.0 * cutoff * x;
                    let sinc = if ax < 1.0e-12 {
                        1.0
                    } else {
                        let pi_y = std::f64::consts::PI * y;
                        pi_y.sin() / pi_y
                    };
                    let norm = ax / half_width;
                    let arg = RESAMPLER_KAISER_BETA * (1.0 - norm * norm).max(0.0).sqrt();
                    let window = bessel_i0(arg) / i0_beta;
                    2.0 * cutoff * sinc * window
                };
                coeffs.push(coeff as f32);
                sum += coeff;
            }
            if sum.abs() < 1.0e-12 {
                return Err("could not design the audio resampler".into());
            }
            let scale = 1.0 / sum;
            for coeff in &mut coeffs[start..] {
                *coeff = (f64::from(*coeff) * scale) as f32;
            }
        }
        Ok(Self { half, taps, coeffs })
    }
}

/// Streaming zero-phase polyphase FIR downsampler with a bounded ring of recent source frames.
struct SincResampler {
    kernel: SincKernel,
    up: u64,
    down: u64,
    sample_rate: u32,
    engine_rate: u32,
    position: u64,
    emitted: usize,
    ring: Vec<[f32; 2]>,
    mask: usize,
    loaded: usize,
}

impl SincResampler {
    fn new(sample_rate: u32, engine_rate: u32) -> Result<Option<Self>, String> {
        let rate = u64::from(sample_rate);
        let divisor = gcd_u64(rate, u64::from(engine_rate));
        let up = rate / divisor;
        let down = u64::from(engine_rate) / divisor;
        if down > MAX_POLYPHASE_PHASES as u64 {
            return Ok(None);
        }
        let kernel = SincKernel::new(up, down)?;
        let max_advance = up.div_ceil(down) as usize;
        let needed = kernel
            .half
            .checked_mul(2)
            .and_then(|value| value.checked_add(max_advance))
            .and_then(|value| value.checked_add(8))
            .ok_or_else(|| "the track has an unsupported sample rate".to_owned())?;
        let capacity = needed
            .checked_next_power_of_two()
            .ok_or_else(|| "the track has an unsupported sample rate".to_owned())?;
        let mut ring = Vec::new();
        ring.try_reserve_exact(capacity)
            .map_err(|_| "not enough memory to decode the track".to_owned())?;
        ring.resize(capacity, [0.0; 2]);
        Ok(Some(Self {
            kernel,
            up,
            down,
            sample_rate,
            engine_rate,
            position: 0,
            emitted: 0,
            ring,
            mask: capacity - 1,
            loaded: 0,
        }))
    }

    fn push_frame<E: FnMut(f32, f32) -> Result<(), String>>(
        &mut self,
        frame: [f32; 2],
        emit: &mut E,
    ) -> Result<(), String> {
        self.ring[self.loaded & self.mask] = frame;
        self.loaded = self
            .loaded
            .checked_add(1)
            .ok_or_else(|| "the track is too long to decode".to_owned())?;
        self.drain_ready(emit, None)
    }

    fn finish<E: FnMut(f32, f32) -> Result<(), String>>(
        &mut self,
        emit: &mut E,
    ) -> Result<(), String> {
        if self.loaded == 0 {
            return Err("the track contains no audio".into());
        }
        let target = target_output_frames(self.loaded, self.sample_rate, self.engine_rate)?;
        if self.emitted > target {
            return Err("audio decode produced an unexpected frame count".into());
        }
        if self.loaded == 1 {
            // A single source frame is a constant signal; copy it exactly for every output frame.
            let frame = self.ring[0];
            while self.emitted < target {
                emit(frame[0], frame[1])?;
                self.emitted += 1;
            }
            return Ok(());
        }
        self.drain_ready(emit, Some(target))
    }

    fn drain_ready<E: FnMut(f32, f32) -> Result<(), String>>(
        &mut self,
        emit: &mut E,
        limit: Option<usize>,
    ) -> Result<(), String> {
        loop {
            if limit.is_some_and(|limit| self.emitted >= limit) {
                break;
            }
            let base_u64 = self.position / self.down;
            let base = usize::try_from(base_u64)
                .map_err(|_| "the track is too long to decode".to_owned())?;
            let rem = (self.position % self.down) as usize;
            if limit.is_none() {
                let need = base.saturating_add(self.kernel.half);
                if need >= self.loaded {
                    break;
                }
            }
            self.emit_at(base, rem, emit)?;
        }
        Ok(())
    }

    fn emit_at<E: FnMut(f32, f32) -> Result<(), String>>(
        &mut self,
        base: usize,
        rem: usize,
        emit: &mut E,
    ) -> Result<(), String> {
        let kernel = &self.kernel;
        let row_start = rem * kernel.taps;
        let row = &kernel.coeffs[row_start..row_start + kernel.taps];
        let half = kernel.half;
        let last = self.loaded.saturating_sub(1);
        let mut left = 0.0f32;
        let mut right = 0.0f32;
        for (tap, &coeff) in row.iter().enumerate() {
            if coeff == 0.0 {
                continue;
            }
            let offset = tap as isize - half as isize;
            let signed_index = base as isize + offset;
            let source_index = if signed_index < 0 {
                0
            } else {
                (signed_index as usize).min(last)
            };
            let sample = self.ring[source_index & self.mask];
            left += coeff * sample[0];
            right += coeff * sample[1];
        }
        emit(left, right)?;
        self.position = self
            .position
            .checked_add(self.up)
            .ok_or_else(|| "the track is too long to decode".to_owned())?;
        self.emitted += 1;
        Ok(())
    }
}

fn normalize_pcm(
    samples: &[f32],
    sample_rate: u32,
    channels: u16,
    engine_rate: u32,
    cancelled: Option<&dyn Fn() -> bool>,
) -> Result<(NormalizedPcm, usize), String> {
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
    let output_frames = (((source_frames as f64) * f64::from(engine_rate) / f64::from(sample_rate))
        .round() as usize)
        .max(1);
    ensure_decoded_frame_limit(output_frames)?;
    check_cancelled(cancelled)?;
    let normalized = if sample_rate == engine_rate {
        copy_at_engine_rate(samples, channel_count, output_frames, cancelled)?
    } else if sample_rate > engine_rate
        && sample_rate <= 192_000
        && let Some(mut resampler) = SincResampler::new(sample_rate, engine_rate)?
    {
        resample_sinc_slice(
            samples,
            channel_count,
            source_frames,
            output_frames,
            &mut resampler,
            cancelled,
        )?
    } else {
        resample_to_engine_rate(
            samples,
            [sample_rate, engine_rate],
            channel_count,
            source_frames,
            output_frames,
            cancelled,
        )?
    };
    Ok((normalized, output_frames))
}

fn resample_sinc_slice(
    source: &[f32],
    channel_count: usize,
    source_frames: usize,
    output_frames: usize,
    resampler: &mut SincResampler,
    cancelled: Option<&dyn Fn() -> bool>,
) -> Result<NormalizedPcm, String> {
    let mut output = DecodeOutput::new(output_frames, cancelled)?;
    {
        let mut emit = |left, right| output.push(left, right);
        for (frame, samples) in source[..source_frames * channel_count]
            .chunks_exact(channel_count)
            .enumerate()
        {
            if frame.is_multiple_of(CANCEL_CHECK_STRIDE) {
                check_cancelled(cancelled)?;
            }
            let left = sanitize_pcm(samples[0]);
            let right = samples.get(1).copied().map_or(left, sanitize_pcm);
            resampler.push_frame([left, right], &mut emit)?;
        }
        resampler.finish(&mut emit)?;
    }
    Ok(output.finish()?.0)
}

fn copy_at_engine_rate(
    source: &[f32],
    channel_count: usize,
    frames: usize,
    cancelled: Option<&dyn Fn() -> bool>,
) -> Result<NormalizedPcm, String> {
    let mut output = output_buffer(frames)?;
    let mut overview = PeakOverview::new(frames);
    let mut zoom_peaks = ZoomPeaks::new(frames);
    for (frame, samples) in source[..frames * channel_count]
        .chunks_exact(channel_count)
        .enumerate()
    {
        if frame.is_multiple_of(CANCEL_CHECK_STRIDE) {
            check_cancelled(cancelled)?;
        }
        let left = sanitize_pcm(samples[0]);
        // Mono duplicates, wider sources keep the first stereo pair.
        let right = samples.get(1).copied().map_or(left, sanitize_pcm);
        output.push(left);
        output.push(right);
        overview.observe(frame, left, right);
        zoom_peaks.observe(frame, left, right);
    }
    Ok(NormalizedPcm {
        samples: output,
        overview: overview.finish(),
        zoom_peaks: zoom_peaks.finish(),
    })
}

/// Linear resampling to engine-rate stereo using a u32.32 fixed-point source position.
///
/// `step` is the source-frame advance per output frame in 32.32 fixed point. The accumulator
/// replaces `frame as f64 * ratio`, keeping the hot loop to integer adds/shifts and one `f32`
/// interpolation per channel. The index clamps to the last source frame, so one-frame sources,
/// extreme rates and rounding drift remain in bounds.
fn resample_to_engine_rate(
    source: &[f32],
    [sample_rate, engine_rate]: [u32; 2],
    channel_count: usize,
    source_frames: usize,
    output_frames: usize,
    cancelled: Option<&dyn Fn() -> bool>,
) -> Result<NormalizedPcm, String> {
    let mut output = output_buffer(output_frames)?;
    let mut overview = PeakOverview::new(output_frames);
    let mut zoom_peaks = ZoomPeaks::new(output_frames);
    let last_frame = source_frames - 1;
    let step = (u64::from(sample_rate) << 32) / u64::from(engine_rate);
    let mut position = 0u64;

    for frame in 0..output_frames {
        if frame.is_multiple_of(CANCEL_CHECK_STRIDE) {
            check_cancelled(cancelled)?;
        }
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
        zoom_peaks.observe(frame, left, right);
        position = position.saturating_add(step);
    }
    Ok(NormalizedPcm {
        samples: output,
        overview: overview.finish(),
        zoom_peaks: zoom_peaks.finish(),
    })
}

/// `2^-32`, the fractional part of one fixed-point source frame.
const FRAC_SCALE: f32 = 1.0 / 4_294_967_296.0;

/// Largest decoded sample magnitude kept. Real files stay far below it, and the filters far above.
const MAX_PCM_SAMPLE: f32 = 65_536.0;

#[inline]
fn sanitize_pcm(sample: f32) -> f32 {
    if sample.is_nan() {
        0.0
    } else if sample.is_infinite() {
        sample.signum()
    } else {
        sample.clamp(-MAX_PCM_SAMPLE, MAX_PCM_SAMPLE)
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
    ensure_decoded_frame_limit(frames)?;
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

/// Fixed-stride peak envelope paired with [`PeakOverview`] during single-pass decode.
struct ZoomPeaks {
    peaks: Vec<f32>,
}

impl ZoomPeaks {
    fn new(frames: usize) -> Self {
        Self {
            peaks: vec![0.0; frames.div_ceil(ZOOM_PEAK_STRIDE_FRAMES)],
        }
    }

    #[inline]
    fn observe(&mut self, frame: usize, left: f32, right: f32) {
        let magnitude = left.abs().max(right.abs());
        if magnitude.is_nan() {
            return;
        }
        if let Some(bucket) = self.peaks.get_mut(frame / ZOOM_PEAK_STRIDE_FRAMES) {
            *bucket = bucket.max(magnitude.min(1.0));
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
    fn pcm_and_files_load_normalized_and_resampled() {
        {
            // From pcm normalizes 48k channel layouts.
            assert!(Track::from_pcm("empty", 48_000, 2, &[]).is_err());

            let source = vec![0.5f32; 441];
            let track = Track::from_pcm("test", 44_100, 1, &source).unwrap();
            assert_eq!(
                track.frames(),
                480,
                "44.1 kHz mono should resample to 48 kHz"
            );
            assert_eq!(
                track.frame(0),
                [0.5, 0.5],
                "mono should duplicate to stereo"
            );
            assert!(
                (track.duration() - 0.01).abs() < 0.0001,
                "duration should be 10 ms, got {}",
                track.duration()
            );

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
                    [source[frame * 2], source[frame * 2 + 1]],
                    "48 kHz stereo frame {frame} should pass through unchanged"
                );
            }
            assert_overview_invariants(track.overview());

            let source: Vec<f32> = (0..777).map(|frame| frame as f32 * 0.001).collect();
            let track = Track::from_pcm("mono", 48_000, 1, &source).unwrap();
            assert_eq!(track.frames(), source.len() as u64);
            for (frame, sample) in source.iter().enumerate() {
                assert_eq!(
                    track.frame(frame as u64),
                    [*sample, *sample],
                    "48 kHz mono frame {frame} should duplicate"
                );
            }

            let source = [0.1f32, 0.2, 0.9, 0.3, 0.4, 0.8, 0.5, 0.6, 0.7];
            let track = Track::from_pcm("wide", 48_000, 3, &source).unwrap();
            assert_eq!(track.frames(), 3);
            assert_eq!(track.frame(0), [0.1, 0.2]);
            assert_eq!(track.frame(1), [0.3, 0.4]);
            assert_eq!(track.frame(2), [0.5, 0.6]);

            // Resampled wide sources keep the same first-two-channel mapping.
            let wide = [
                0.1f32, 0.2, 0.9, 0.1, 0.2, 0.9, 0.1, 0.2, 0.9, 0.1, 0.2, 0.9,
            ];
            let track = Track::from_pcm("wide resampled", 96_000, 3, &wide).unwrap();
            assert_eq!(track.frames(), 2);
            for frame in 0..2 {
                let sample = track.frame(frame);
                assert!(
                    (sample[0] - 0.1).abs() < 1.0e-5,
                    "wide frame {frame}: {sample:?}"
                );
                assert!(
                    (sample[1] - 0.2).abs() < 1.0e-5,
                    "wide frame {frame}: {sample:?}"
                );
            }
        }
        {
            // From file reports source format and normalizes.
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
        {
            // From pcm resamples rates duration and frame alignment.
            let source_frames = 44_100usize;
            let mut source = Vec::with_capacity(source_frames * 2);
            for _ in 0..source_frames {
                source.push(0.25);
                source.push(-0.75);
            }
            let track = Track::from_pcm("cd", 44_100, 2, &source).unwrap();
            assert_eq!(
                track.frames(),
                48_000,
                "1 s at 44.1 kHz should be 48k frames"
            );
            assert!(
                (track.duration() - 1.0).abs() < 1.0e-9,
                "duration should stay 1 s, got {}",
                track.duration()
            );
            for frame in [0u64, 1, 12_345, 47_999] {
                let sample = track.frame(frame);
                assert!(
                    (sample[0] - 0.25).abs() < 1.0e-6,
                    "44.1 kHz -> 48 kHz frame {frame}: {sample:?}"
                );
                assert!(
                    (sample[1] + 0.75).abs() < 1.0e-6,
                    "44.1 kHz -> 48 kHz frame {frame}: {sample:?}"
                );
            }
            assert_overview_invariants(track.overview());

            let source_frames = 9_600usize;
            let mut source = Vec::with_capacity(source_frames * 2);
            for frame in 0..source_frames {
                let left = frame as f32 / source_frames as f32;
                source.push(left);
                source.push(-left);
            }
            let track = Track::from_pcm("96k", 96_000, 2, &source).unwrap();
            assert_eq!(track.frames(), 4_800, "96 kHz should downsample by two");
            assert!(
                (track.duration() - 0.1).abs() < 1.0e-9,
                "96 kHz duration should stay 0.1 s, got {}",
                track.duration()
            );
            for output_frame in 0..track.frames() {
                let sample = track.frame(output_frame);
                assert!(sample[0].is_finite() && sample[1].is_finite());
                assert!((sample[1] + sample[0]).abs() < 1.0e-5);
            }
            for output_frame in [100usize, 1_000, 2_400, 4_700] {
                let source_frame = output_frame * 2;
                let expected = source[source_frame * 2];
                let sample = track.frame(output_frame as u64);
                assert!(
                    (sample[0] - expected).abs() < 1.0e-3,
                    "frame {output_frame}: {sample:?} != {expected}"
                );
            }
            assert_overview_invariants(track.overview());

            let source_frames = 2_400usize;
            let mut source = Vec::with_capacity(source_frames * 2);
            for frame in 0..source_frames {
                source.push(frame as f32);
                source.push(-0.5 * frame as f32);
            }
            let track = Track::from_pcm("24k", 24_000, 2, &source).unwrap();
            assert_eq!(track.frames(), 4_800, "24 kHz should upsample by two");
            assert!(
                (track.duration() - 0.1).abs() < 1.0e-9,
                "24 kHz duration should stay 0.1 s, got {}",
                track.duration()
            );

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
        {
            // Hi res downsampling is band limited for 88200 96k and 192k.
            for sample_rate in [88_200u32, 96_000, 192_000] {
                let source_frames = sample_rate as usize / 4;
                let output_frames = 12_000usize;
                let make_sine = |hz: f32| {
                    // Keep the test oscillator noise floor below the stopband threshold.
                    let step = std::f64::consts::TAU * f64::from(hz) / f64::from(sample_rate);
                    let mut source = Vec::with_capacity(source_frames * 2);
                    for frame in 0..source_frames {
                        let value = (step * frame as f64).sin() as f32 * 0.8;
                        source.push(value);
                        source.push(value);
                    }
                    source
                };
                let pass = Track::from_pcm("pass", sample_rate, 2, &make_sine(1_000.0)).unwrap();
                assert_eq!(
                    pass.frames(),
                    output_frames as u64,
                    "{sample_rate} Hz output frame count"
                );
                let mut pass_peak = 0.0f32;
                for frame in 1_000..11_000 {
                    pass_peak = pass_peak.max(pass.frame(frame)[0].abs());
                }
                assert!(
                    (pass_peak - 0.8).abs() < 0.02,
                    "{sample_rate} Hz passband peak {pass_peak}"
                );
                let stop = Track::from_pcm("stop", sample_rate, 2, &make_sine(30_000.0)).unwrap();
                let mut stop_peak = 0.0f32;
                for frame in 1_000..11_000 {
                    stop_peak = stop_peak.max(stop.frame(frame)[0].abs());
                }
                assert!(
                    stop_peak < 0.001,
                    "{sample_rate} Hz aliased 30 kHz peak {stop_peak}"
                );
                assert_overview_invariants(stop.overview());
            }
        }
    }

    #[test]
    fn damaged_and_huge_samples_are_contained() {
        {
            // Overview handles empty truncated short and miscounted tracks.
            for (samples, frames) in [
                (&[][..], 0),
                (&[0.5f32][..], 1),
                (&[0.5f32, -0.5][..], 0),
                (&[][..], 10),
            ] {
                let overview = peak_overview(samples, frames);
                assert_overview_invariants(&overview);
                assert!(
                    overview.iter().all(|peak| *peak == 0.0),
                    "empty or truncated buffer must give a zero overview"
                );
            }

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

            // A frame count beyond the buffer used to risk overflow in the bucket math, and an odd
            // trailing sample is not a complete stereo frame.
            for (samples, frames) in [(&[0.5f32, 0.5][..], usize::MAX), (&[0.5, 0.5, 1.0][..], 2)] {
                let overview = peak_overview(samples, frames);
                assert_overview_invariants(&overview);
                assert!(overview.iter().all(|peak| *peak == 0.5), "{frames} frames");
            }
        }
        {
            // Overview sanitizes non finite and huge samples.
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
        {
            // A corrupt float file can hold samples near `f32::MAX`. Interpolation and the deck filters
            // would overflow on them, and the filters would then stay NaN.
            use crate::audio::biquad::LinkwitzRiley;

            for rate in [44_100, ENGINE_RATE] {
                let mut pcm = [f32::MAX, f32::MIN, f32::MIN, f32::MAX].repeat(64);
                pcm.extend([0.5; 9_600]);
                let track = Track::from_pcm("corrupt", rate, 2, &pcm).unwrap();
                let mut filter = LinkwitzRiley::lowpass(ENGINE_RATE as f32, 90.0);
                let mut last = 0.0;
                for frame in 0..track.frames() {
                    last = filter.process(track.interpolated_frame(frame as f64 + 0.5)[0]);
                    assert!(last.is_finite(), "{rate} Hz, frame {frame}");
                }
                assert!((last - 0.5).abs() < 0.1, "{rate} Hz: {last}");
            }
        }
    }

    #[test]
    fn overview_and_zoom_peaks_match_the_audio() {
        {
            // Overview peaks track silence local peaks impulses and sine.
            let source = vec![0.0f32; 64];
            let track = Track::from_pcm("short", 48_000, 2, &source).unwrap();
            assert_overview_invariants(track.overview());
            assert!(
                track.overview().iter().all(|peak| *peak == 0.0),
                "silent track overview must be all zero"
            );

            let mut source = vec![0.0f32; 48_000 * 2];
            for sample in &mut source[24_000 * 2..36_000 * 2] {
                *sample = 0.75;
            }
            let track = Track::from_pcm("peaks", 48_000, 2, &source).unwrap();
            let overview = track.overview();
            assert_overview_invariants(overview);
            assert!(
                overview.iter().any(|peak| (*peak - 0.75).abs() < 1.0e-5),
                "local peak region should appear in the overview"
            );
            assert!(
                overview.iter().take(20).all(|peak| *peak == 0.0),
                "leading silence should stay zero"
            );

            let mut source = vec![0.0f32; 48_000 * 2];
            source[24_000 * 2] = 1.0;
            source[24_000 * 2 + 1] = -1.0;
            let track = Track::from_pcm("impulse", 48_000, 2, &source).unwrap();
            let overview = track.overview();
            assert_overview_invariants(overview);
            // 24_000 / 48_000 * 384 == 192 exactly.
            assert_eq!(overview[192], 1.0, "impulse should land in bucket 192");
            assert!(
                overview
                    .iter()
                    .enumerate()
                    .all(|(bucket, peak)| { bucket == 192 || *peak == 0.0 }),
                "impulse overview should only light bucket 192"
            );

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
            assert!(
                overview.iter().all(|peak| *peak >= 0.85),
                "sine peaks should stay near 0.9"
            );
            assert!(
                overview.iter().all(|peak| *peak <= 0.9 + 1.0e-5),
                "sine peaks should not exceed 0.9 + epsilon"
            );
        }
        {
            // Fused overview matches reference buckets.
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
        {
            // Zoom peaks capture localized impulses within bounds.
            let frames = ZOOM_PEAK_STRIDE_FRAMES * 4 + 17;
            let mut source = vec![0.0f32; frames * 2];
            // Peak above 1.0 on R inside bucket 2 should clamp to 1.0 without spilling over.
            source[(ZOOM_PEAK_STRIDE_FRAMES * 2 + 5) * 2 + 1] = -1.75;
            // NaN should be sanitized instead of poisoning bucket 1.
            source[ZOOM_PEAK_STRIDE_FRAMES * 2] = f32::NAN;
            let track = Track::from_pcm("zoom", ENGINE_RATE, 2, &source).unwrap();
            let peaks = track.zoom_peaks();
            assert_eq!(peaks.len(), frames.div_ceil(ZOOM_PEAK_STRIDE_FRAMES));
            assert!(
                peaks
                    .iter()
                    .all(|peak| peak.is_finite() && (0.0..=1.0).contains(peak))
            );
            assert_eq!(peaks[0], 0.0);
            assert_eq!(peaks[1], 0.0);
            assert_eq!(peaks[2], 1.0);
            assert_eq!(peaks[3], 0.0);
            assert_eq!(track.zoom_peaks_arc().as_ref(), peaks);
        }
    }

    #[test]
    fn streaming_decode_accepts_tracks_over_the_old_clip_limit() {
        use std::io::{BufWriter, Write};

        const OLD_CAP: usize = 64 * 1024 * 1024;
        assert_eq!(MAX_DECODED_SAMPLES, 268_435_456);
        assert!(ensure_decoded_frame_limit(MAX_DECODED_FRAMES).is_ok());
        assert!(ensure_decoded_frame_limit(MAX_DECODED_FRAMES + 1).is_err());

        // Eight-channel 8-bit 48 kHz WAV: one frame is 8 source samples, so just over 64 MiB
        // of decoded source samples needs only 8.4M frames (~64 MiB file, ~64 MiB output).
        let channels = 8u16;
        let frames = OLD_CAP / usize::from(channels) + 1;
        let data_len = frames * usize::from(channels);
        let path = std::env::temp_dir().join(format!(
            "slktr-track-over-old-cap-{}.wav",
            std::process::id()
        ));
        let mut writer = BufWriter::new(std::fs::File::create(&path).unwrap());
        let mut header = Vec::with_capacity(44);
        header.extend_from_slice(b"RIFF");
        header.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
        header.extend_from_slice(b"WAVEfmt ");
        header.extend_from_slice(&16u32.to_le_bytes());
        header.extend_from_slice(&1u16.to_le_bytes());
        header.extend_from_slice(&channels.to_le_bytes());
        header.extend_from_slice(&ENGINE_RATE.to_le_bytes());
        let byte_rate = ENGINE_RATE * u32::from(channels);
        header.extend_from_slice(&byte_rate.to_le_bytes());
        header.extend_from_slice(&channels.to_le_bytes());
        header.extend_from_slice(&8u16.to_le_bytes());
        header.extend_from_slice(b"data");
        header.extend_from_slice(&(data_len as u32).to_le_bytes());
        writer.write_all(&header).unwrap();
        let frame = [192u8, 64, 128, 128, 128, 128, 128, 128];
        let mut chunk = vec![0u8; frame.len() * 8_192];
        for block in chunk.chunks_exact_mut(frame.len()) {
            block.copy_from_slice(&frame);
        }
        let full_chunks = frames / 8_192;
        for _ in 0..full_chunks {
            writer.write_all(&chunk).unwrap();
        }
        let remainder = frames % 8_192;
        if remainder > 0 {
            writer.write_all(&chunk[..remainder * frame.len()]).unwrap();
        }
        writer.flush().unwrap();
        drop(writer);

        let decoded = Track::from_file_with_info(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(decoded.source_frames, frames as u64);
        assert_eq!(decoded.source_rate, ENGINE_RATE);
        assert_eq!(decoded.source_channels, channels);
        assert!(decoded.source_frames * u64::from(channels) > OLD_CAP as u64);
        assert_eq!(decoded.track.frames(), frames as u64);
        let first = decoded.track.frame(0);
        assert!(
            (first[0] - 0.5).abs() < 1.0e-4 && (first[1] + 0.5).abs() < 1.0e-4,
            "first frame {first:?}"
        );
        let last = decoded.track.frame(frames as u64 - 1);
        assert!(
            (last[0] - 0.5).abs() < 1.0e-4 && (last[1] + 0.5).abs() < 1.0e-4,
            "last frame {last:?}"
        );
        assert_overview_invariants(decoded.track.overview());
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
}
