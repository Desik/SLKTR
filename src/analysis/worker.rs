//! Non-blocking background audio analysis.
//!
//! One worker thread consumes a small bounded queue of [`AnalysisRequest`]s. Embedded tags are
//! read first, on that thread: a complete tag analysis (BPM, key and a beat grid) skips
//! decoding and DSP entirely. Otherwise the PCM is decoded or downmixed to mono at the engine
//! rate, analyzed with `stratum-dsp`, and merged with the tag values. The UI never blocks on
//! analysis: `submit` only tries to enqueue, `try_recv` only tries to dequeue.

use super::tags;
use crate::audio::track::{ENGINE_RATE, Track};
use crate::track_meta::{
    AnalysisSource, BeatGrid, FileFingerprint, MusicalKey, TrackAnalysis, is_valid_bpm,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use stratum_dsp::{AnalysisConfig, AnalysisResult};

/// Bounded job queue. One in-flight job plus this many queued jobs is the most the worker can
/// track; `submit` returns the request once the queue is full instead of blocking the UI.
const QUEUE_CAPACITY: usize = 8;

/// Analysis is capped at ten minutes of mono audio (28.8 million samples, about 115 MB) so a
/// long DJ set cannot balloon memory on the worker thread. Tempo and key are stable enough
/// from the first ten minutes.
const MAX_MONO_SAMPLES: usize = ENGINE_RATE as usize * 600;

/// A beat is treated as constant-grid-compatible when it lands within this fraction of a beat
/// (or 15 ms, whichever is larger) of the BPM/anchor prediction.
const CONSTANT_GRID_TOLERANCE: f64 = 0.05;
const CONSTANT_GRID_MIN_TOLERANCE_SECONDS: f64 = 0.015;

/// One analysis job. `pcm` is the deck's interleaved 48 kHz stereo buffer when the track is
/// already loaded; otherwise the worker decodes the file itself.
#[derive(Clone, Debug)]
pub struct AnalysisRequest {
    pub path: PathBuf,
    pub fingerprint: FileFingerprint,
    pub pcm: Option<Arc<[f32]>>,
}

/// One finished job. Failures carry the path and fingerprint so the caller can clear pending
/// state and retry without guessing which track failed.
#[derive(Clone, Debug)]
pub struct AnalysisOutcome {
    pub path: PathBuf,
    pub fingerprint: FileFingerprint,
    pub result: Result<TrackAnalysis, String>,
}

pub struct AnalysisWorker {
    requests: Option<SyncSender<AnalysisRequest>>,
    outcomes: Receiver<AnalysisOutcome>,
    pending: Arc<AtomicUsize>,
    busy: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AnalysisWorker {
    pub fn new() -> Self {
        let (request_sender, request_receiver) = sync_channel::<AnalysisRequest>(QUEUE_CAPACITY);
        let (outcome_sender, outcome_receiver) = mpsc::channel::<AnalysisOutcome>();
        let pending = Arc::new(AtomicUsize::new(0));
        let busy = Arc::new(AtomicBool::new(false));
        let worker_pending = Arc::clone(&pending);
        let worker_busy = Arc::clone(&busy);

        let handle = thread::Builder::new()
            .name("slktr-analysis".to_owned())
            .spawn(move || {
                worker_loop(
                    request_receiver,
                    outcome_sender,
                    worker_pending,
                    worker_busy,
                )
            });

        match handle {
            Ok(handle) => Self {
                requests: Some(request_sender),
                outcomes: outcome_receiver,
                pending,
                busy,
                handle: Some(handle),
            },
            Err(_) => {
                // No thread means no analysis; keep the API usable and let `submit` fail.
                drop(request_sender);
                Self {
                    requests: None,
                    outcomes: outcome_receiver,
                    pending,
                    busy,
                    handle: None,
                }
            }
        }
    }

    /// Return the original request for retry if the queue is full or disconnected.
    pub fn submit(&mut self, request: AnalysisRequest) -> Result<(), AnalysisRequest> {
        let Some(sender) = self.requests.as_ref() else {
            return Err(request);
        };
        // Count before sending so a fast worker cannot decrement below zero.
        self.pending.fetch_add(1, Ordering::SeqCst);
        match sender.try_send(request) {
            Ok(()) => Ok(()),
            Err(mpsc::TrySendError::Full(request) | mpsc::TrySendError::Disconnected(request)) => {
                self.pending.fetch_sub(1, Ordering::SeqCst);
                Err(request)
            }
        }
    }

    /// Take one finished job, if any. Never blocks.
    pub fn try_recv(&mut self) -> Option<AnalysisOutcome> {
        self.outcomes.try_recv().ok()
    }

    /// Bounded request channel capacity. Callers that queue many paths can use this to pace
    /// their own backlog without filling the worker channel.
    pub fn queue_capacity() -> usize {
        QUEUE_CAPACITY
    }

    /// Queued plus in-flight jobs.
    pub fn pending(&self) -> usize {
        self.pending.load(Ordering::SeqCst)
    }

    /// True while the worker thread is analyzing a job.
    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }
}

impl Default for AnalysisWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AnalysisWorker {
    fn drop(&mut self) {
        // Closing the request channel makes the worker finish the current job, drain the
        // queue and exit. Do not join: analysis of a long track must not delay app shutdown.
        self.requests.take();
        self.handle.take();
    }
}

fn worker_loop(
    requests: Receiver<AnalysisRequest>,
    outcomes: Sender<AnalysisOutcome>,
    pending: Arc<AtomicUsize>,
    busy: Arc<AtomicBool>,
) {
    while let Ok(request) = requests.recv() {
        busy.store(true, Ordering::SeqCst);
        // A DSP panic must not poison the queue: report it as a normal failure so pending and
        // busy still settle.
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| analyze_request(&request)))
                .unwrap_or_else(|_| Err("audio analysis panicked".to_owned()));
        busy.store(false, Ordering::SeqCst);
        // Decrement before publishing so a caller that receives the outcome sees a settled
        // pending count immediately.
        pending.fetch_sub(1, Ordering::SeqCst);
        let outcome = AnalysisOutcome {
            path: request.path,
            fingerprint: request.fingerprint,
            result,
        };
        if outcomes.send(outcome).is_err() {
            break; // The receiver was dropped; nothing left to do.
        }
    }
    busy.store(false, Ordering::SeqCst);
}

fn analyze_request(request: &AnalysisRequest) -> Result<TrackAnalysis, String> {
    // Tags come first: a fully tagged Rekordbox/Serato file skips decoding and DSP entirely.
    let mut tag_analysis = match tags::read_tags(&request.path) {
        Ok(metadata) => {
            for warning in &metadata.warnings {
                eprintln!("slktr analysis: {}: {warning}", request.path.display());
            }
            metadata.analysis
        }
        Err(error) => {
            eprintln!(
                "slktr analysis: could not read tags for {}: {error}",
                request.path.display()
            );
            TrackAnalysis::new(request.fingerprint)
        }
    };
    // The caller's fingerprint is authoritative for cache validity.
    tag_analysis.fingerprint = request.fingerprint;

    if tag_analysis_is_complete(&tag_analysis) {
        tag_analysis.source = AnalysisSource::Tags;
        return Ok(tag_analysis);
    }

    match analyze_audio(request) {
        Ok(audio) => {
            let audio_contributed = analysis_has_audio_fields(&audio);
            let mut merged = merge_tag_and_audio(&tag_analysis, audio);
            merged.fingerprint = request.fingerprint;
            merged.source = if audio_contributed {
                AnalysisSource::Audio
            } else if analysis_has_music_data(&tag_analysis) {
                AnalysisSource::Tags
            } else {
                AnalysisSource::Unknown
            };
            Ok(merged)
        }
        Err(error) => {
            // A failed decode/DSP must not throw away usable tag metadata.
            if analysis_has_music_data(&tag_analysis) {
                eprintln!(
                    "slktr analysis: audio analysis failed for {}: {error}; keeping tag metadata",
                    request.path.display()
                );
                tag_analysis.source = AnalysisSource::Tags;
                Ok(tag_analysis)
            } else {
                Err(error)
            }
        }
    }
}

/// True when tags already carry BPM, key and a non-empty grid, so audio analysis can be
/// skipped. This is the contract's own completeness check.
fn tag_analysis_is_complete(analysis: &TrackAnalysis) -> bool {
    !analysis.needs_analysis()
}

fn analysis_has_music_data(analysis: &TrackAnalysis) -> bool {
    analysis.bpm.is_some()
        || analysis.key.is_some()
        || analysis
            .beat_grid
            .as_ref()
            .is_some_and(|grid| !grid.is_empty())
        || !analysis.hot_cues.is_empty()
}

fn analysis_has_audio_fields(analysis: &TrackAnalysis) -> bool {
    analysis.bpm.is_some()
        || analysis.key.is_some()
        || analysis
            .beat_grid
            .as_ref()
            .is_some_and(|grid| !grid.is_empty())
}

/// Audio is the primary result; tags fill anything the audio pass could not produce (hot cues,
/// a tagged BPM when tempo detection failed, and so on). This is the contract's
/// `fill_missing_from` direction: existing audio values win and tag values fill the gaps.
fn merge_tag_and_audio(tags: &TrackAnalysis, mut audio: TrackAnalysis) -> TrackAnalysis {
    audio.fill_missing_from(tags);
    audio
}

fn analyze_audio(request: &AnalysisRequest) -> Result<TrackAnalysis, String> {
    let mono = match &request.pcm {
        Some(pcm) => downmix_stereo(pcm),
        None => {
            // Reuse the crate's decoder, which already normalizes to 48 kHz stereo. Tags were
            // read above from the same path; this is the only decode of the file.
            let track = Track::from_file(&request.path)?;
            let samples = track.samples_shared();
            downmix_stereo(&samples)
        }
    };
    if mono.is_empty() {
        return Err("the track contains no audio".to_owned());
    }

    let result = stratum_dsp::analyze_audio(&mono, ENGINE_RATE, &AnalysisConfig::default())
        .map_err(|error| format!("audio analysis failed: {error}"))?;
    Ok(analysis_from_result(&result, request.fingerprint))
}

/// Downmix interleaved stereo to mono, averaging each pair and clamping non-finite or
/// oversized samples so the DSP never sees values outside `-1.0..=1.0`. An odd trailing
/// sample is incomplete and is ignored. The ten-minute cap is applied here so decoding a long
/// track never allocates more than [`MAX_MONO_SAMPLES`] mono values.
fn downmix_stereo(interleaved: &[f32]) -> Vec<f32> {
    let stereo = interleaved.as_chunks::<2>().0;
    stereo[..stereo.len().min(MAX_MONO_SAMPLES)]
        .iter()
        .map(|&[left, right]| (sanitize_sample(left) + sanitize_sample(right)) * 0.5)
        .collect()
}

fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

fn analysis_from_result(result: &AnalysisResult, fingerprint: FileFingerprint) -> TrackAnalysis {
    analysis_from_parts(
        result.bpm,
        result.bpm_confidence,
        result.key,
        result.key_confidence,
        &result.beat_grid.beats,
        &result.beat_grid.downbeats,
        &result.beat_grid.bars,
        fingerprint,
    )
}

/// Convert stratum's result fields into the shared contract. Kept separate from
/// [`analysis_from_result`] so the conversion is unit-testable without constructing an
/// `AnalysisResult`.
#[allow(clippy::too_many_arguments)]
fn analysis_from_parts(
    bpm: f32,
    bpm_confidence: f32,
    key: Option<stratum_dsp::Key>,
    key_confidence: f32,
    beats: &[f32],
    downbeats: &[f32],
    bars: &[f32],
    fingerprint: FileFingerprint,
) -> TrackAnalysis {
    let mut analysis = TrackAnalysis::new(fingerprint);
    analysis.source = AnalysisSource::Audio;

    // The measured BPM is stored as-is. The 0.5x/2x correction stays `Normal` here and is
    // applied only through the shared contract's `effective_bpm`/UI.
    let measured_bpm = f64::from(bpm);
    let valid_bpm = is_valid_bpm(measured_bpm).then_some(measured_bpm);
    if let Some(bpm) = valid_bpm {
        analysis.set_bpm(bpm, bpm_confidence);
    }

    let (key, key_confidence) = key_from_stratum(key, key_confidence);
    if let Some(key) = key {
        analysis.set_key(key, key_confidence);
    }

    if let Some((grid, downbeat_offset)) = beat_grid_from_stratum(valid_bpm, beats, downbeats, bars)
    {
        analysis.beat_grid = Some(grid);
        analysis.downbeat_offset = downbeat_offset;
    }

    analysis
}

fn key_from_stratum(key: Option<stratum_dsp::Key>, confidence: f32) -> (Option<MusicalKey>, f32) {
    match key {
        Some(stratum_dsp::Key::Major(tonic)) => (
            Some(MusicalKey::major(tonic as u8)),
            confidence.clamp(0.0, 1.0),
        ),
        Some(stratum_dsp::Key::Minor(tonic)) => (
            Some(MusicalKey::minor(tonic as u8)),
            confidence.clamp(0.0, 1.0),
        ),
        None => (None, 0.0),
    }
}

/// Build a contract beat grid from stratum's beat times.
///
/// A constant grid is chosen only when every beat fits `bpm` and the first beat within a
/// small tolerance; otherwise the explicit times are kept as a variable grid. Returns the grid
/// and the first-downbeat offset.
fn beat_grid_from_stratum(
    bpm: Option<f64>,
    beats: &[f32],
    downbeats: &[f32],
    bars: &[f32],
) -> Option<(BeatGrid, f64)> {
    let beats: Vec<f64> = beats
        .iter()
        .copied()
        .filter(|time| time.is_finite() && *time >= 0.0)
        .map(f64::from)
        .collect();
    if beats.is_empty() {
        return None;
    }

    let first_beat = beats[0];
    let grid_bpm = bpm
        .filter(|bpm| is_valid_bpm(*bpm))
        .or_else(|| median_bpm(&beats))?;
    let interval = 60.0 / grid_bpm;
    let tolerance = (interval * CONSTANT_GRID_TOLERANCE).max(CONSTANT_GRID_MIN_TOLERANCE_SECONDS);
    let constant = beats.iter().enumerate().all(|(index, beat)| {
        let predicted = first_beat + index as f64 * interval;
        (beat - predicted).abs() <= tolerance
    });

    let downbeat_offset = downbeats
        .iter()
        .copied()
        .filter(|time| time.is_finite() && *time >= 0.0)
        .map(f64::from)
        .next()
        .unwrap_or(first_beat);

    if constant {
        let grid = BeatGrid::constant(grid_bpm, first_beat)?;
        return Some((grid, downbeat_offset));
    }

    let downbeats: Vec<f64> = downbeats
        .iter()
        .copied()
        .filter(|time| time.is_finite() && *time >= 0.0)
        .map(f64::from)
        .collect();
    let bars: Vec<f64> = bars
        .iter()
        .copied()
        .filter(|time| time.is_finite() && *time >= 0.0)
        .map(f64::from)
        .collect();
    Some((
        BeatGrid::variable(grid_bpm, first_beat, beats, downbeats, bars),
        downbeat_offset,
    ))
}

fn median_bpm(beats: &[f64]) -> Option<f64> {
    let mut intervals: Vec<f64> = beats
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|interval| interval.is_finite() && *interval > 0.0)
        .collect();
    if intervals.is_empty() {
        return None;
    }
    intervals.sort_by(f64::total_cmp);
    let middle = intervals.len() / 2;
    let median = if intervals.len().is_multiple_of(2) {
        (intervals[middle - 1] + intervals[middle]) * 0.5
    } else {
        intervals[middle]
    };
    let bpm = 60.0 / median;
    is_valid_bpm(bpm).then_some(bpm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track_meta::{BeatGridKind, BpmMultiplier, HotCue};
    use lofty::TextEncoding;
    use lofty::config::WriteOptions;
    use lofty::id3::v2::{
        BinaryFrame, Frame, FrameId, GeneralEncapsulatedObject, Id3v2Tag, TextInformationFrame,
    };
    use lofty::prelude::TagExt;
    use std::borrow::Cow;
    use std::f32::consts::TAU;
    use std::time::Duration;

    fn temp_wav(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "slktr-worker-{name}-{}-{stamp}.wav",
            std::process::id()
        ));
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: ENGINE_RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..480 {
            writer.write_sample(0i16).unwrap();
            writer.write_sample(0i16).unwrap();
        }
        writer.finalize().unwrap();
        path
    }

    /// Write a 48 kHz WAV with ID3v2 BPM/key tags, optionally with a complete Serato grid.
    fn write_tagged_wav(path: &std::path::Path, include_grid: bool) {
        let mut tag = Id3v2Tag::new();
        let text_frame = |id: &'static str, value: &str| {
            Frame::Text(TextInformationFrame::new(
                FrameId::Valid(Cow::Borrowed(id)),
                TextEncoding::UTF8,
                value.to_owned(),
            ))
        };
        tag.insert(text_frame("TIT2", "Tagged track"));
        tag.insert(text_frame("TPE1", "Tagged artist"));
        tag.insert(text_frame("TBPM", "128"));
        tag.insert(text_frame("TKEY", "Am"));

        if include_grid {
            let mut grid = vec![0x01, 0x00];
            grid.extend_from_slice(&1u32.to_be_bytes());
            grid.extend_from_slice(&0.25f32.to_be_bytes());
            grid.extend_from_slice(&128.0f32.to_be_bytes());
            grid.push(0);
            let object = GeneralEncapsulatedObject::new(
                TextEncoding::Latin1,
                Some("application/octet-stream".to_owned()),
                None,
                Some("Serato BeatGrid".to_owned()),
                grid,
            );
            let bytes = object.as_bytes(WriteOptions::default()).unwrap();
            tag.insert(Frame::Binary(BinaryFrame::new(
                FrameId::Valid(Cow::Borrowed("GEOB")),
                bytes,
            )));
        }

        tag.save_to_path(path, WriteOptions::default()).unwrap();
    }

    fn click_track(seconds: f64, bpm: f64) -> Vec<f32> {
        let rate = ENGINE_RATE as usize;
        let frames = (seconds * rate as f64) as usize;
        let beat_frames = ((60.0 / bpm) * rate as f64).round() as usize;
        let mut samples = vec![0.0f32; frames * 2];

        // A quiet A minor triad gives the key detector tonal material.
        for frame in 0..frames {
            let time = frame as f32 / rate as f32;
            let pad = (TAU * 110.0 * time).sin() * 0.04
                + (TAU * 261.63 * time).sin() * 0.03
                + (TAU * 329.63 * time).sin() * 0.03;
            samples[frame * 2] = pad;
            samples[frame * 2 + 1] = pad;
        }

        let click_frames = (rate / 100).max(1); // 10 ms
        let mut frame = 0usize;
        while frame < frames {
            for offset in 0..click_frames {
                let index = frame + offset;
                if index >= frames {
                    break;
                }
                let time = offset as f32 / rate as f32;
                let envelope = (-time * 180.0).exp();
                let thump = (TAU * 100.0 * time).sin() * 0.8;
                let tick = (TAU * 2_000.0 * time).sin() * 0.3;
                let value = (thump + tick) * envelope * 0.8;
                samples[index * 2] += value;
                samples[index * 2 + 1] += value;
            }
            frame += beat_frames.max(1);
        }
        samples
    }

    fn fingerprint() -> FileFingerprint {
        FileFingerprint {
            size: 1,
            modified_unix_ms: None,
        }
    }

    #[test]
    fn worker_analyzes_a_synthetic_120_bpm_track() {
        let mut worker = AnalysisWorker::new();
        let path = temp_wav("synthetic-120-bpm");
        let pcm: Arc<[f32]> = Arc::from(click_track(4.0, 120.0).into_boxed_slice());
        assert!(
            worker
                .submit(AnalysisRequest {
                    path: path.clone(),
                    fingerprint: fingerprint(),
                    pcm: Some(pcm),
                })
                .is_ok()
        );
        assert_eq!(worker.pending(), 1);

        let outcome = worker
            .outcomes
            .recv_timeout(Duration::from_secs(120))
            .expect("worker should publish an outcome");
        assert_eq!(outcome.path, path);
        assert_eq!(outcome.fingerprint, fingerprint());
        let analysis = outcome
            .result
            .expect("the synthetic click track should analyze");
        assert_eq!(analysis.source, AnalysisSource::Audio);
        assert_eq!(analysis.bpm_multiplier, BpmMultiplier::Normal);

        let bpm = analysis
            .bpm
            .expect("a 120 BPM click track should yield a tempo");
        let plausible =
            (bpm - 120.0).abs() <= 2.0 || (bpm - 240.0).abs() <= 2.0 || (bpm - 60.0).abs() <= 1.0;
        assert!(
            plausible,
            "expected a 120 BPM octave, got {bpm:.2} BPM ({analysis:?})"
        );

        // The synthetic pad is an A minor triad; C major (its relative major) is also a
        // plausible reading, but no key at all would mean the tonal path never ran.
        let key = analysis.key.expect("the A minor pad should yield a key");
        assert!(
            key == MusicalKey::minor(9) || key == MusicalKey::major(0),
            "expected Am or C, got {key} ({analysis:?})"
        );
        assert!(analysis.key_confidence > 0.0);

        let grid = analysis.beat_grid.expect("a tempo should come with a grid");
        assert!(!grid.is_empty());
        assert!(is_valid_bpm(grid.bpm));
        assert_eq!(grid.bpm, bpm);
        assert!(grid.first_beat_seconds.is_finite());
        assert!(
            (0.0..0.25).contains(&grid.first_beat_seconds),
            "the click track starts at 0 s, got a first beat at {} s",
            grid.first_beat_seconds
        );
        assert!(analysis.downbeat_offset.is_finite());
        assert_eq!(worker.pending(), 0);
        assert!(!worker.busy());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn queue_pending_reaches_zero_after_outcome() {
        let mut worker = AnalysisWorker::new();
        let path = temp_wav("silent-buffer");
        let pcm: Arc<[f32]> = Arc::from(vec![0.0f32; 2_048].into_boxed_slice());
        assert!(
            worker
                .submit(AnalysisRequest {
                    path: path.clone(),
                    fingerprint: fingerprint(),
                    pcm: Some(pcm),
                })
                .is_ok()
        );
        assert_eq!(worker.pending(), 1);

        let outcome = worker
            .outcomes
            .recv_timeout(Duration::from_secs(30))
            .expect("silence should still produce an outcome");
        assert_eq!(outcome.path, path);
        assert_eq!(worker.pending(), 0);
        assert!(!worker.busy());
        assert!(worker.try_recv().is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn merge_keeps_tag_bpm_key_and_cues_and_audio_fills_the_grid() {
        let fingerprint = FileFingerprint {
            size: 9,
            modified_unix_ms: Some(42),
        };
        let mut tags = TrackAnalysis::new(fingerprint);
        tags.set_bpm(128.0, 0.0);
        tags.set_key(MusicalKey::minor(9), 0.0);
        tags.hot_cues.push(HotCue {
            index: 2,
            position_seconds: 32.0,
            label: Some("Drop".to_owned()),
            color: Some(0x00cc44),
        });
        tags.source = AnalysisSource::Tags;

        // The audio side has a grid and a downbeat but no BPM, key or cues of its own.
        let beats: Vec<f32> = (0..16).map(|index| 0.25 + index as f32 * 0.46875).collect();
        let downbeats = [0.25f32, 2.125, 4.0];
        let bars = [0.25f32];
        let audio =
            analysis_from_parts(0.0, 0.0, None, 0.0, &beats, &downbeats, &bars, fingerprint);
        assert_eq!(audio.bpm, None);
        assert!(audio.beat_grid.is_some());

        let merged = merge_tag_and_audio(&tags, audio);
        assert_eq!(merged.bpm, Some(128.0));
        assert_eq!(merged.key, Some(MusicalKey::minor(9)));
        assert_eq!(merged.hot_cues.len(), 1);
        assert_eq!(merged.hot_cues[0].label.as_deref(), Some("Drop"));
        assert!(
            merged
                .beat_grid
                .as_ref()
                .is_some_and(|grid| !grid.is_empty())
        );
        assert!((merged.downbeat_offset - 0.25).abs() < 1.0e-6);
        assert_eq!(merged.fingerprint, fingerprint);
        assert_eq!(merged.source, AnalysisSource::Audio);
    }

    #[test]
    fn complete_tag_analysis_takes_worker_fast_path() {
        let mut tags = TrackAnalysis::default();
        assert!(
            !tag_analysis_is_complete(&tags),
            "empty tags should not be complete"
        );
        assert!(
            !analysis_has_music_data(&tags),
            "empty tags should have no music data"
        );

        tags.set_bpm(128.0, 0.0);
        assert!(
            !tag_analysis_is_complete(&tags),
            "BPM alone should not be complete without key and grid"
        );
        tags.set_key(MusicalKey::minor(9), 0.0);
        assert!(
            !tag_analysis_is_complete(&tags),
            "BPM and key should still require a grid"
        );
        tags.beat_grid = BeatGrid::constant(128.0, 0.0);
        assert!(
            tag_analysis_is_complete(&tags),
            "BPM, key and grid should be complete"
        );
        assert!(
            analysis_has_music_data(&tags),
            "complete tags should report music data"
        );
        assert!(
            !analysis_has_audio_fields(&TrackAnalysis::default()),
            "default analysis should have no audio fields"
        );

        let path = temp_wav("complete-tags");
        write_tagged_wav(&path, true);

        let mut worker = AnalysisWorker::new();
        // Valid 120 BPM PCM. If the worker incorrectly ran audio analysis, the measured BPM
        // (and its confidence/source) would replace the tagged 128 BPM.
        let pcm: Arc<[f32]> = Arc::from(click_track(4.0, 120.0).into_boxed_slice());
        assert!(
            worker
                .submit(AnalysisRequest {
                    path: path.clone(),
                    fingerprint: fingerprint(),
                    pcm: Some(pcm),
                })
                .is_ok()
        );
        let outcome = worker
            .outcomes
            .recv_timeout(Duration::from_secs(30))
            .expect("complete tags should produce an outcome");
        let analysis = outcome
            .result
            .expect("complete tags should skip audio analysis");
        assert_eq!(
            analysis.source,
            AnalysisSource::Tags,
            "complete tags should use the tag fast path"
        );
        assert_eq!(analysis.bpm, Some(128.0), "tagged BPM should be kept");
        assert_eq!(
            analysis.bpm_confidence, 0.0,
            "audio BPM confidence should not be applied"
        );
        assert_eq!(
            analysis.key,
            Some(MusicalKey::minor(9)),
            "tagged key should be kept"
        );
        assert!(
            analysis
                .beat_grid
                .as_ref()
                .is_some_and(|grid| !grid.is_empty()),
            "tagged grid should be preserved"
        );
        assert_eq!(analysis.fingerprint, fingerprint());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn worker_falls_back_to_tags_when_audio_analysis_fails() {
        let path = temp_wav("partial-tags");
        // BPM and key, but no grid, so the audio pass runs. Empty PCM makes it fail.
        write_tagged_wav(&path, false);

        let mut worker = AnalysisWorker::new();
        let pcm: Arc<[f32]> = Arc::from(Vec::<f32>::new().into_boxed_slice());
        assert!(
            worker
                .submit(AnalysisRequest {
                    path: path.clone(),
                    fingerprint: fingerprint(),
                    pcm: Some(pcm),
                })
                .is_ok()
        );
        let outcome = worker
            .outcomes
            .recv_timeout(Duration::from_secs(30))
            .expect("partial tags should produce an outcome");
        let analysis = outcome
            .result
            .expect("tag metadata should survive an audio failure");
        assert_eq!(analysis.source, AnalysisSource::Tags);
        assert_eq!(analysis.bpm, Some(128.0));
        assert_eq!(analysis.key, Some(MusicalKey::minor(9)));
        assert_eq!(analysis.beat_grid, None);
        assert_eq!(analysis.fingerprint, fingerprint());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn downmix_averages_pairs_sanitizes_and_caps_length() {
        let pcm = [0.5f32, -0.5, 1.0, 0.0, f32::NAN, 1.0, 0.25, 0.25];
        assert_eq!(downmix_stereo(&pcm), vec![0.0, 0.5, 0.5, 0.25]);

        let long = vec![1.0f32; (MAX_MONO_SAMPLES + 100) * 2];
        assert_eq!(downmix_stereo(&long).len(), MAX_MONO_SAMPLES);
        assert!(downmix_stereo(&[]).is_empty());
        assert_eq!(downmix_stereo(&[1.0]), Vec::<f32>::new());
    }

    #[test]
    fn conversion_maps_bpm_key_grid_and_drops_invalid_values() {
        let beats: Vec<f32> = (0..16).map(|index| 0.1 + index as f32 * 0.5).collect();
        let downbeats = vec![0.1, 2.1, 4.1, 6.1];
        let bars = downbeats.clone();
        let analysis = analysis_from_parts(
            120.0,
            0.9,
            Some(stratum_dsp::Key::Minor(9)),
            0.8,
            &beats,
            &downbeats,
            &bars,
            fingerprint(),
        );
        assert_eq!(analysis.bpm, Some(120.0), "measured BPM should map");
        assert!((analysis.bpm_confidence - 0.9).abs() < 1.0e-6);
        assert_eq!(
            analysis.key,
            Some(MusicalKey::minor(9)),
            "stratum key should map"
        );
        assert!((analysis.key_confidence - 0.8).abs() < 1.0e-6);
        assert_eq!(analysis.source, AnalysisSource::Audio);
        assert_eq!(analysis.bpm_multiplier, BpmMultiplier::Normal);
        assert!((analysis.downbeat_offset - 0.1).abs() < 1.0e-6);

        let grid = analysis.beat_grid.expect("constant grid");
        assert_eq!(grid.kind, BeatGridKind::Constant);
        assert_eq!(grid.bpm, 120.0);
        assert!((grid.first_beat_seconds - 0.1).abs() < 1.0e-6);

        let beats = [0.0f32, 0.5, 1.0, 1.7, 2.2, 2.8];
        let downbeats = [0.0f32, 1.7];
        let bars = [0.0f32];
        let analysis = analysis_from_parts(
            118.0,
            0.5,
            None,
            0.0,
            &beats,
            &downbeats,
            &bars,
            fingerprint(),
        );
        let grid = analysis.beat_grid.expect("variable grid");
        assert_eq!(
            grid.kind,
            BeatGridKind::Variable,
            "drifting beats should produce a variable grid"
        );
        assert_eq!(grid.beats.len(), beats.len());
        assert_eq!(grid.downbeats.len(), 2);
        assert_eq!(grid.bars.len(), 1);
        assert_eq!(analysis.key, None);
        assert_eq!(analysis.key_confidence, 0.0);

        let analysis = analysis_from_parts(5.0, 0.9, None, 0.4, &[], &[], &[], fingerprint());
        assert_eq!(analysis.bpm, None, "invalid measured BPM should be dropped");
        assert_eq!(
            analysis.bpm_confidence, 0.0,
            "invalid BPM confidence should be cleared"
        );
        assert_eq!(analysis.beat_grid, None, "invalid BPM should yield no grid");

        let (key, confidence) = key_from_stratum(Some(stratum_dsp::Key::Major(0)), 0.6);
        assert_eq!(key, Some(MusicalKey::major(0)));
        assert!((confidence - 0.6).abs() < 1.0e-6);
        assert_eq!(
            key_from_stratum(Some(stratum_dsp::Key::Minor(9)), 0.7).0,
            Some(MusicalKey::minor(9))
        );
        assert_eq!(key_from_stratum(None, 0.7), (None, 0.0));
    }

    #[test]
    fn median_bpm_discards_bad_intervals() {
        assert_eq!(median_bpm(&[]), None);
        assert_eq!(median_bpm(&[1.0]), None);
        let beats = [0.0, 0.5, 1.0, 1.5, 2.0];
        let bpm = median_bpm(&beats).unwrap();
        assert!((bpm - 120.0).abs() < 1.0e-6);
        // A non-finite or backwards interval is ignored.
        let messy = [0.0, 0.5, 0.5, 0.7, 1.2];
        assert!(median_bpm(&messy).is_some());
    }
}
