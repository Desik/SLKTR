//! Non-blocking background audio analysis.
//!
//! A worker pool consumes a small bounded queue of [`AnalysisRequest`]s. Embedded tags are
//! read first, on that thread: a complete tag analysis (BPM, key and a beat grid) skips
//! decoding and DSP entirely. Otherwise the PCM is decoded or downmixed to mono at the engine
//! rate, analyzed with `stratum-dsp`, and merged with the tag values. The UI never blocks on
//! analysis: `submit` only tries to enqueue, `try_recv` only tries to dequeue.

use super::tags;
use crate::audio::track::ENGINE_RATE;
use crate::track_meta::{
    AnalysisSource, BeatGrid, FileFingerprint, MusicalKey, TrackAnalysis, is_valid_bpm,
};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use stratum_dsp::{AnalysisConfig, AnalysisResult};

/// Each priority has a bounded queue. A busy or full queue returns the request for retry.
const QUEUE_CAPACITY: usize = 8;

/// How long the worker waits between checks while bulk analysis is deferred because a deck is
/// decoding a track for playback.
const BULK_DEFER_POLL_MS: u64 = 5;

/// Analysis is capped at ten minutes of mono audio at 48 kHz (28.8 million samples, about 115 MB;
/// about 10.9 minutes at 44.1 kHz) so a long DJ set cannot balloon memory on the worker thread.
/// Tempo and key are stable enough from the first ten minutes.
const MAX_MONO_SAMPLES: usize = ENGINE_RATE as usize * 600;

/// About -80 dBFS: a track that never gets louder is treated as silent.
const SILENCE: f32 = 1.0e-4;

/// A beat is treated as constant-grid-compatible when it lands within this fraction of a beat
/// (or 15 ms, whichever is larger) of the BPM/anchor prediction.
const CONSTANT_GRID_TOLERANCE: f64 = 0.05;
const CONSTANT_GRID_MIN_TOLERANCE_SECONDS: f64 = 0.015;

/// One analysis job. `pcm` is the deck's interleaved stereo buffer at `pcm_sample_rate` when the
/// track is already loaded; otherwise the worker decodes the file itself.
#[derive(Clone, Debug)]
pub struct AnalysisRequest {
    pub path: PathBuf,
    pub fingerprint: FileFingerprint,
    pub pcm: Option<Arc<[f32]>>,
    /// The track's own sample rate for `pcm`. Zero means the default engine rate.
    pub pcm_sample_rate: u32,
}

impl AnalysisRequest {
    /// Builds a request. Pass the deck track's sample rate with its shared PCM, or zero when
    /// there is no PCM or the rate is unknown.
    pub fn new(
        path: PathBuf,
        fingerprint: FileFingerprint,
        pcm: Option<Arc<[f32]>>,
        pcm_sample_rate: u32,
    ) -> Self {
        Self {
            path,
            fingerprint,
            pcm,
            pcm_sample_rate,
        }
    }

    /// Sample rate of the shared deck PCM.
    fn effective_pcm_rate(&self) -> u32 {
        if self.pcm_sample_rate == 0 {
            ENGINE_RATE
        } else {
            self.pcm_sample_rate
        }
    }
}

/// One finished job. Failures carry the path and fingerprint so the caller can clear pending
/// state and retry without guessing which track failed.
#[derive(Clone, Debug)]
pub struct AnalysisOutcome {
    pub bulk: bool,
    pub path: PathBuf,
    pub fingerprint: FileFingerprint,
    pub result: Result<TrackAnalysis, String>,
    /// Track length in seconds when known, even for a failed analysis. From the file's audio
    /// properties, otherwise from a complete decode.
    pub duration: Option<f64>,
    /// Problems that did not prevent a result, such as damaged tags.
    pub warnings: Vec<String>,
}

pub struct AnalysisWorker {
    shared: Arc<WorkerShared>,
    worker_alive: bool,
    outcomes: Receiver<WorkerOutcome>,
    handles: Vec<JoinHandle<()>>,
}

struct WorkerShared {
    queues: Mutex<QueueState>,
    ready: Condvar,
    pending: AtomicUsize,
    busy: AtomicUsize,
    bulk_generation: AtomicU64,
}

struct QueueState {
    regular: VecDeque<AnalysisRequest>,
    bulk: VecDeque<BulkRequest>,
    generation: u64,
    in_flight_bulk: usize,
    closed: bool,
}

#[derive(Clone, Debug)]
struct BulkRequest {
    generation: u64,
    request: AnalysisRequest,
}

enum WorkerOutcome {
    Regular(AnalysisOutcome),
    Bulk {
        generation: u64,
        outcome: AnalysisOutcome,
    },
}

enum WorkerJob {
    Regular(AnalysisRequest),
    Bulk(BulkRequest),
}

enum QueueDecision {
    Job(WorkerJob),
    Wait { poll_bulk: bool },
    Closed,
}

impl QueueState {
    // The UI can cancel while the worker owns the queue. The next lock holder
    // retires old requests before taking or submitting another bulk job.
    fn sync_generation(&mut self, shared: &WorkerShared) {
        let current = shared.bulk_generation.load(Ordering::SeqCst);
        if self.generation != current {
            self.generation = current;
            let removed = self.bulk.len() + std::mem::take(&mut self.in_flight_bulk);
            self.bulk.clear();
            shared.pending.fetch_sub(removed, Ordering::SeqCst);
        }
    }
}

impl WorkerShared {
    fn new() -> Self {
        Self {
            queues: Mutex::new(QueueState {
                regular: VecDeque::with_capacity(QUEUE_CAPACITY),
                bulk: VecDeque::with_capacity(QUEUE_CAPACITY + 1),
                generation: 0,
                in_flight_bulk: 0,
                closed: false,
            }),
            ready: Condvar::new(),
            pending: AtomicUsize::new(0),
            busy: AtomicUsize::new(0),
            bulk_generation: AtomicU64::new(0),
        }
    }
}

fn lock_queues(shared: &WorkerShared) -> MutexGuard<'_, QueueState> {
    shared
        .queues
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl AnalysisWorker {
    pub fn new() -> Self {
        let (outcome_sender, outcome_receiver) = mpsc::channel::<WorkerOutcome>();
        let shared = Arc::new(WorkerShared::new());
        let count = (thread::available_parallelism().map_or(2, usize::from) / 2).clamp(2, 6);
        let handles: Vec<_> = (0..count)
            .filter_map(|i| {
                let shared = shared.clone();
                let tx = outcome_sender.clone();
                thread::Builder::new()
                    .name(format!("slktr-analysis-{i}"))
                    .spawn(move || worker_loop(shared, tx))
                    .ok()
            })
            .collect();
        Self {
            worker_alive: !handles.is_empty(),
            shared,
            outcomes: outcome_receiver,
            handles,
        }
    }

    /// Returns a blocking producer closure that feeds bulk jobs directly into the worker pool's
    /// bounded queue, yielding when full and returning `false` on cancellation or shutdown.
    pub fn bulk_sender(&self) -> impl Fn(AnalysisRequest) -> bool + Send + use<> {
        let shared = self.shared.clone();
        let generation = shared.bulk_generation.load(Ordering::SeqCst);
        let alive = self.worker_alive;
        move |request| {
            if !alive {
                return false;
            }
            let mut q = lock_queues(&shared);
            loop {
                q.sync_generation(&shared);
                if q.closed || generation != q.generation {
                    return false;
                }
                if q.bulk.len() < QUEUE_CAPACITY {
                    break;
                }
                q = shared
                    .ready
                    .wait(q)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            shared.pending.fetch_add(1, Ordering::SeqCst);
            q.bulk.push_back(BulkRequest {
                generation,
                request,
            });
            shared.ready.notify_all();
            true
        }
    }
    /// Return the original request for retry if the regular queue is full or disconnected.
    pub fn submit(&mut self, request: AnalysisRequest) -> Result<(), AnalysisRequest> {
        if !self.worker_alive {
            return Err(request);
        }
        let Ok(mut state) = self.shared.queues.try_lock() else {
            return Err(request);
        };
        if state.closed || state.regular.len() >= QUEUE_CAPACITY {
            return Err(request);
        }
        // Count before publishing so a fast worker cannot decrement below zero.
        self.shared.pending.fetch_add(1, Ordering::SeqCst);
        state.regular.push_back(request);
        drop(state);
        self.shared.ready.notify_all();
        Ok(())
    }

    /// Submit a cancellable bulk request. Bulk work runs only when no regular request is waiting
    /// and no deck is decoding a track for playback. Returns the request if the bulk queue is
    /// full or the worker is unavailable.
    #[cfg(test)]
    pub fn submit_bulk(&mut self, request: AnalysisRequest) -> Result<(), AnalysisRequest> {
        if !self.worker_alive {
            return Err(request);
        }
        let Ok(mut state) = self.shared.queues.try_lock() else {
            return Err(request);
        };
        if state.closed || state.bulk.len() >= QUEUE_CAPACITY {
            return Err(request);
        }
        state.sync_generation(&self.shared);
        let generation = state.generation;
        self.shared.pending.fetch_add(1, Ordering::SeqCst);
        state.bulk.push_back(BulkRequest {
            generation,
            request,
        });
        drop(state);
        self.shared.ready.notify_all();
        Ok(())
    }

    /// Instantly invalidate every queued and in-flight bulk request. Regular requests are kept,
    /// and outcomes from the canceled bulk generation are discarded.
    pub fn cancel_bulk(&mut self) {
        self.shared.bulk_generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut state) = self.shared.queues.try_lock() {
            state.sync_generation(&self.shared);
        }
        self.shared.ready.notify_all();
    }

    /// Take one finished job, if any. Never blocks. Outcomes from canceled bulk work are dropped.
    pub fn try_recv(&mut self) -> Option<AnalysisOutcome> {
        loop {
            match self.outcomes.try_recv() {
                Ok(WorkerOutcome::Regular(outcome)) => return Some(outcome),
                Ok(WorkerOutcome::Bulk {
                    generation,
                    outcome,
                }) => {
                    if generation == self.shared.bulk_generation.load(Ordering::SeqCst) {
                        return Some(outcome);
                    }
                }
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => return None,
            }
        }
    }

    /// Bounded request channel capacity. Callers that queue many paths can use this to pace
    /// their own backlog without filling the worker channel.
    pub fn queue_capacity() -> usize {
        QUEUE_CAPACITY
    }

    /// Queued plus in-flight jobs.
    pub fn pending(&self) -> usize {
        self.shared.pending.load(Ordering::SeqCst)
    }

    /// True while the worker thread is analyzing a job.
    pub fn busy(&self) -> bool {
        self.shared.busy.load(Ordering::SeqCst) > 0
    }
}

impl Default for AnalysisWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AnalysisWorker {
    fn drop(&mut self) {
        // Invalidate remaining work so the worker finishes any current job and exits promptly.
        // Do not join: analysis of a long track must not delay app shutdown.
        {
            let mut state = lock_queues(&self.shared);
            state.closed = true;
            state.generation = state.generation.wrapping_add(1);
            self.shared
                .bulk_generation
                .store(state.generation, Ordering::SeqCst);
            let mut removed = state.regular.len() + state.bulk.len();
            state.regular.clear();
            state.bulk.clear();
            removed += std::mem::take(&mut state.in_flight_bulk);
            if removed > 0 {
                self.shared.pending.fetch_sub(removed, Ordering::SeqCst);
            }
        }
        self.shared.ready.notify_all();
        self.handles.clear();
    }
}

fn take_next_job(
    state: &mut QueueState,
    playback_decode_active: bool,
    pending: &AtomicUsize,
) -> QueueDecision {
    if let Some(request) = state.regular.pop_front() {
        return QueueDecision::Job(WorkerJob::Regular(request));
    }
    if state.closed {
        return QueueDecision::Closed;
    }
    loop {
        let Some(front_generation) = state.bulk.front().map(|request| request.generation) else {
            return QueueDecision::Wait { poll_bulk: false };
        };
        if front_generation != state.generation {
            state.bulk.pop_front();
            pending.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        if playback_decode_active {
            return QueueDecision::Wait { poll_bulk: true };
        }
        let bulk = state.bulk.pop_front().expect("front exists");
        state.in_flight_bulk += 1;
        return QueueDecision::Job(WorkerJob::Bulk(bulk));
    }
}

fn next_job(shared: &Arc<WorkerShared>) -> Option<WorkerJob> {
    let mut state = lock_queues(shared);
    loop {
        state.sync_generation(shared);
        match take_next_job(
            &mut state,
            crate::audio::track::playback_decode_active(),
            &shared.pending,
        ) {
            QueueDecision::Job(job) => return Some(job),
            QueueDecision::Closed => return None,
            QueueDecision::Wait { poll_bulk } => {
                state = if poll_bulk {
                    let (guard, _) = shared
                        .ready
                        .wait_timeout(state, Duration::from_millis(BULK_DEFER_POLL_MS))
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard
                } else {
                    shared
                        .ready
                        .wait(state)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                };
            }
        }
    }
}

fn worker_loop(shared: Arc<WorkerShared>, outcomes: Sender<WorkerOutcome>) {
    while let Some(job) = next_job(&shared) {
        match job {
            WorkerJob::Regular(request) => {
                shared.ready.notify_all();
                shared.busy.fetch_add(1, Ordering::SeqCst);
                // A DSP panic must not poison the queue: report it as a normal failure so pending
                // and busy still settle.
                let mut warnings = Vec::new();
                let mut duration = None;
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    analyze_request(&request, &mut duration, &mut warnings)
                }))
                .unwrap_or_else(|_| Err("audio analysis panicked".to_owned()));
                shared.busy.fetch_sub(1, Ordering::SeqCst);
                // Decrement before publishing so a caller that receives the outcome sees a
                // settled pending count immediately.
                shared.pending.fetch_sub(1, Ordering::SeqCst);
                let outcome = AnalysisOutcome {
                    bulk: false,
                    path: request.path,
                    fingerprint: request.fingerprint,
                    result,
                    duration,
                    warnings,
                };
                if outcomes.send(WorkerOutcome::Regular(outcome)).is_err() {
                    break; // The receiver was dropped; nothing left to do.
                }
            }
            WorkerJob::Bulk(bulk) => {
                shared.ready.notify_all();
                shared.busy.fetch_add(1, Ordering::SeqCst);
                let generation = bulk.generation;
                let request = bulk.request;
                let mut warnings = Vec::new();
                let mut duration = None;
                let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let control = BulkControl {
                        shared: shared.as_ref(),
                        generation,
                    };
                    analyze_request_with_control(
                        &request,
                        Some(&control),
                        &mut duration,
                        &mut warnings,
                    )
                }))
                .unwrap_or_else(|_| {
                    AnalysisRun::completed(Err("audio analysis panicked".to_owned()))
                });
                shared.busy.fetch_sub(1, Ordering::SeqCst);
                match run {
                    AnalysisRun::Completed(result) => {
                        let publish = {
                            let mut state = lock_queues(&shared);
                            state.sync_generation(&shared);
                            if state.generation == generation {
                                state.in_flight_bulk -= 1;
                                shared.pending.fetch_sub(1, Ordering::SeqCst);
                                true
                            } else {
                                false
                            }
                        };
                        if publish {
                            let outcome = AnalysisOutcome {
                                bulk: true,
                                path: request.path,
                                fingerprint: request.fingerprint,
                                result: *result,
                                duration,
                                warnings,
                            };
                            if outcomes
                                .send(WorkerOutcome::Bulk {
                                    generation,
                                    outcome,
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                    AnalysisRun::Deferred => {
                        let mut state = lock_queues(&shared);
                        state.sync_generation(&shared);
                        if state.generation == generation {
                            state.in_flight_bulk -= 1;
                            if !state.closed {
                                state.bulk.push_front(BulkRequest {
                                    generation,
                                    request,
                                });
                            } else {
                                shared.pending.fetch_sub(1, Ordering::SeqCst);
                            }
                        }
                    }
                    AnalysisRun::Cancelled => {
                        let mut state = lock_queues(&shared);
                        state.sync_generation(&shared);
                        if state.generation == generation {
                            // Cancellation normally settles this in cancel_bulk/drop.
                            state.in_flight_bulk -= 1;
                            shared.pending.fetch_sub(1, Ordering::SeqCst);
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BulkStop {
    Deferred,
    Cancelled,
}

struct BulkControl<'a> {
    shared: &'a WorkerShared,
    generation: u64,
}

impl BulkControl<'_> {
    fn stop_reason(&self) -> Option<BulkStop> {
        if self.shared.bulk_generation.load(Ordering::SeqCst) != self.generation {
            Some(BulkStop::Cancelled)
        } else if crate::audio::track::playback_decode_active() {
            Some(BulkStop::Deferred)
        } else {
            None
        }
    }
}

enum AnalysisRun {
    Completed(Box<Result<TrackAnalysis, String>>),
    Deferred,
    Cancelled,
}

impl AnalysisRun {
    fn completed(result: Result<TrackAnalysis, String>) -> Self {
        Self::Completed(Box::new(result))
    }

    fn stopped(stop: BulkStop) -> Self {
        match stop {
            BulkStop::Deferred => Self::Deferred,
            BulkStop::Cancelled => Self::Cancelled,
        }
    }
}

enum AudioAnalysisError {
    Failed(String),
    Stopped(BulkStop),
}

fn check_control(control: Option<&BulkControl<'_>>) -> Option<BulkStop> {
    control.and_then(|control| control.stop_reason())
}

fn analyze_request(
    request: &AnalysisRequest,
    duration: &mut Option<f64>,
    warnings: &mut Vec<String>,
) -> Result<TrackAnalysis, String> {
    match analyze_request_with_control(request, None, duration, warnings) {
        AnalysisRun::Completed(result) => *result,
        AnalysisRun::Deferred => Err("audio analysis deferred".to_owned()),
        AnalysisRun::Cancelled => Err("audio analysis cancelled".to_owned()),
    }
}

fn analyze_request_with_control(
    request: &AnalysisRequest,
    control: Option<&BulkControl<'_>>,
    duration: &mut Option<f64>,
    warnings: &mut Vec<String>,
) -> AnalysisRun {
    if let Some(stop) = check_control(control) {
        return AnalysisRun::stopped(stop);
    }
    // Tags come first: a fully tagged Rekordbox/Serato file skips decoding and DSP entirely.
    let mut tag_analysis = match tags::read_tags(&request.path) {
        Ok(metadata) => {
            *duration = metadata.duration;
            warnings.extend(metadata.warnings);
            metadata.analysis
        }
        Err(error) => {
            warnings.push(format!("could not read tags: {error}"));
            TrackAnalysis::new(request.fingerprint)
        }
    };
    if let Some(stop) = check_control(control) {
        return AnalysisRun::stopped(stop);
    }
    // Deck PCM is always the whole track, at the deck track's own sample rate.
    if duration.is_none()
        && let Some(pcm) = &request.pcm
    {
        *duration = decoded_seconds((pcm.len() / 2) as u64, request.effective_pcm_rate(), false);
    }
    // The caller's fingerprint is authoritative for cache validity.
    tag_analysis.fingerprint = request.fingerprint;

    if tag_analysis_is_complete(&tag_analysis) {
        tag_analysis.source = AnalysisSource::Tags;
        return AnalysisRun::completed(Ok(tag_analysis));
    }

    match analyze_audio(request, control, duration) {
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
            AnalysisRun::completed(Ok(merged))
        }
        Err(AudioAnalysisError::Stopped(stop)) => AnalysisRun::stopped(stop),
        Err(AudioAnalysisError::Failed(error)) => {
            // A failed decode/DSP must not throw away usable tag metadata.
            if analysis_has_music_data(&tag_analysis) {
                warnings.push(format!("{error}; keeping tag metadata"));
                tag_analysis.source = AnalysisSource::Tags;
                AnalysisRun::completed(Ok(tag_analysis))
            } else {
                AnalysisRun::completed(Err(error))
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

fn analyze_audio(
    request: &AnalysisRequest,
    control: Option<&BulkControl<'_>>,
    duration: &mut Option<f64>,
) -> Result<TrackAnalysis, AudioAnalysisError> {
    if let Some(stop) = check_control(control) {
        return Err(AudioAnalysisError::Stopped(stop));
    }
    let mut sample_rate = request.effective_pcm_rate();
    let mono = match &request.pcm {
        Some(pcm) => {
            let mono = downmix_stereo(pcm);
            if let Some(stop) = check_control(control) {
                return Err(AudioAnalysisError::Stopped(stop));
            }
            mono
        }
        None => {
            let mut samples = Vec::new();
            let mut rate = 0u32;
            let mut sum = 0.0f32;
            let mut count = 0u32;
            let mut step = 1u32;
            let mut reached_limit = false;
            let mut frames = 0u64;
            let decoded = crate::audio::packets::read_packets(
                &request.path,
                &|| check_control(control).is_some(),
                |hz, channels, data, _| {
                    if hz == 0 || channels == 0 || (rate != 0 && rate != hz) {
                        return Err("Invalid analysis stream".into());
                    }
                    if rate == 0 {
                        rate = hz;
                        step = (f64::from(hz) / 22_050.0).round().max(1.0) as u32;
                    }
                    let max_samples = (hz / step) as usize * 600;
                    frames += (data.len() / usize::from(channels)) as u64;
                    let inv_channels = 1.0 / f32::from(channels);
                    let inv_step = 1.0 / step as f32;
                    for frame in data.chunks_exact(usize::from(channels)) {
                        let mono_frame =
                            frame.iter().copied().map(sanitize_sample).sum::<f32>() * inv_channels;
                        sum += mono_frame;
                        count += 1;
                        if count == step {
                            samples.push(sum * inv_step);
                            sum = 0.0;
                            count = 0;
                            if samples.len() >= max_samples {
                                reached_limit = true;
                                return Err("analysis limit".into());
                            }
                        }
                    }
                    Ok(())
                },
            );
            if let Some(stop) = check_control(control) {
                return Err(AudioAnalysisError::Stopped(stop));
            }
            if !reached_limit {
                decoded.map_err(AudioAnalysisError::Failed)?;
            }
            if rate == 0 {
                return Err(AudioAnalysisError::Failed(
                    "the track contains no audio".to_owned(),
                ));
            }
            sample_rate = rate / step;
            if duration.is_none() {
                *duration = decoded_seconds(frames, rate, reached_limit);
            }
            samples
        }
    };
    if mono.is_empty() {
        return Err(AudioAnalysisError::Failed(
            "the track contains no audio".to_owned(),
        ));
    }
    if let Some(stop) = check_control(control) {
        return Err(AudioAnalysisError::Stopped(stop));
    }

    // Silence has no tempo or key. That is a finished result, not a failure to retry.
    if mono.iter().all(|sample| sample.abs() < SILENCE) {
        return Ok(TrackAnalysis::new(request.fingerprint));
    }

    let result = stratum_dsp::analyze_audio(&mono, sample_rate, &AnalysisConfig::default())
        .map_err(|error| AudioAnalysisError::Failed(format!("audio analysis failed: {error}")))?;
    if let Some(stop) = check_control(control) {
        return Err(AudioAnalysisError::Stopped(stop));
    }
    Ok(analysis_from_result(&result, request.fingerprint))
}

/// Length of a decode, unknown when it stopped at the analysis limit.
fn decoded_seconds(frames: u64, rate: u32, reached_limit: bool) -> Option<f64> {
    (!reached_limit && frames > 0 && rate > 0).then(|| frames as f64 / f64::from(rate))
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
        click_track_at(seconds, bpm, ENGINE_RATE)
    }

    fn click_track_at(seconds: f64, bpm: f64, sample_rate: u32) -> Vec<f32> {
        let rate = sample_rate as usize;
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

    fn enqueue(worker: &mut AnalysisWorker, mut request: AnalysisRequest, bulk: bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            let result = if bulk {
                worker.submit_bulk(request)
            } else {
                worker.submit(request)
            };
            match result {
                Ok(()) => return,
                Err(retry) => request = retry,
            }
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
    }

    fn recv_outcome(worker: &AnalysisWorker, timeout: Duration) -> AnalysisOutcome {
        loop {
            match worker
                .outcomes
                .recv_timeout(timeout)
                .expect("worker should publish an outcome")
            {
                WorkerOutcome::Regular(outcome) => return outcome,
                WorkerOutcome::Bulk {
                    generation,
                    outcome,
                } => {
                    if generation == worker.shared.bulk_generation.load(Ordering::SeqCst) {
                        return outcome;
                    }
                }
            }
        }
    }

    #[test]
    fn audio_analysis_finds_the_same_grid_at_both_rates() {
        {
            // Worker analyzes a synthetic 120 bpm track.
            let mut worker = AnalysisWorker::new();
            let path = temp_wav("synthetic-120-bpm");
            let pcm: Arc<[f32]> = Arc::from(click_track(4.0, 120.0).into_boxed_slice());
            enqueue(
                &mut worker,
                AnalysisRequest {
                    path: path.clone(),
                    fingerprint: fingerprint(),
                    pcm: Some(pcm),
                    pcm_sample_rate: ENGINE_RATE,
                },
                false,
            );

            let outcome = recv_outcome(&worker, Duration::from_secs(120));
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
            let plausible = (bpm - 120.0).abs() <= 2.0
                || (bpm - 240.0).abs() <= 2.0
                || (bpm - 60.0).abs() <= 1.0;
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
        {
            // Deck pcm at 44 1 and 48 khz gives the same tempo and grid.
            let mut worker = AnalysisWorker::new();
            let mut results = Vec::new();
            for rate in [44_100u32, 48_000] {
                // No file on disk, so the length can only come from the deck PCM and its rate.
                let path = PathBuf::from(format!("deck-rate-{rate}.wav"));
                let pcm: Arc<[f32]> =
                    Arc::from(click_track_at(4.0, 120.0, rate).into_boxed_slice());
                enqueue(
                    &mut worker,
                    AnalysisRequest::new(path, fingerprint(), Some(pcm), rate),
                    false,
                );
                let outcome = recv_outcome(&worker, Duration::from_secs(120));
                assert!(
                    outcome
                        .duration
                        .is_some_and(|seconds| (seconds - 4.0).abs() < 0.01),
                    "{rate} Hz: duration {:?}",
                    outcome.duration
                );
                let analysis = outcome
                    .result
                    .expect("the synthetic click track should analyze");
                let bpm = analysis
                    .bpm
                    .expect("a 120 BPM click track should yield a tempo");
                let grid = analysis.beat_grid.expect("a tempo should come with a grid");
                assert!(
                    (0.0..0.25).contains(&grid.first_beat_seconds),
                    "{rate} Hz: first beat at {} s",
                    grid.first_beat_seconds
                );
                results.push((bpm, grid.first_beat_seconds));
            }
            let (bpm_44, beat_44) = results[0];
            let (bpm_48, beat_48) = results[1];
            assert!(
                (bpm_44 - bpm_48).abs() <= 2.0,
                "BPM differs between sample rates: {bpm_44} vs {bpm_48}"
            );
            assert!(
                (beat_44 - beat_48).abs() <= 0.02,
                "grid offset differs between sample rates: {beat_44} vs {beat_48}"
            );
        }
    }

    #[test]
    fn tag_and_audio_results_merge_with_fast_path_and_fallback() {
        {
            // Merge keeps tag bpm key and cues and audio fills the grid.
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
        {
            // Complete tag analysis takes worker fast path.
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
            enqueue(
                &mut worker,
                AnalysisRequest {
                    path: path.clone(),
                    fingerprint: fingerprint(),
                    pcm: Some(pcm),
                    pcm_sample_rate: ENGINE_RATE,
                },
                false,
            );
            let outcome = recv_outcome(&worker, Duration::from_secs(30));
            assert!(
                outcome.duration.is_some_and(|seconds| seconds < 1.0),
                "the file's own length, without decoding or the 4 s of PCM: {:?}",
                outcome.duration
            );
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
        {
            // Worker falls back to tags when audio analysis fails.
            let path = temp_wav("partial-tags");
            // BPM and key, but no grid, so the audio pass runs. Empty PCM makes it fail.
            write_tagged_wav(&path, false);

            let mut worker = AnalysisWorker::new();
            let pcm: Arc<[f32]> = Arc::from(Vec::<f32>::new().into_boxed_slice());
            enqueue(
                &mut worker,
                AnalysisRequest {
                    path: path.clone(),
                    fingerprint: fingerprint(),
                    pcm: Some(pcm),
                    pcm_sample_rate: ENGINE_RATE,
                },
                false,
            );
            let outcome = recv_outcome(&worker, Duration::from_secs(30));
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
    }

    #[test]
    fn analysis_conversion_sanitizes_inputs() {
        {
            // Downmix averages pairs sanitizes and caps length.
            let pcm = [0.5f32, -0.5, 1.0, 0.0, f32::NAN, 1.0, 0.25, 0.25];
            assert_eq!(downmix_stereo(&pcm), vec![0.0, 0.5, 0.5, 0.25]);

            let long = vec![1.0f32; (MAX_MONO_SAMPLES + 100) * 2];
            assert_eq!(downmix_stereo(&long).len(), MAX_MONO_SAMPLES);
            assert!(downmix_stereo(&[]).is_empty());
            assert_eq!(downmix_stereo(&[1.0]), Vec::<f32>::new());

            // A length is only known from a decode that reached the end.
            assert_eq!(decoded_seconds(96_000, 48_000, false), Some(2.0));
            assert_eq!(decoded_seconds(28_800_000, 48_000, true), None);
        }
        {
            // Conversion maps bpm key grid and drops invalid values.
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
        {
            // Median bpm discards bad intervals.
            assert_eq!(median_bpm(&[]), None);
            assert_eq!(median_bpm(&[1.0]), None);
            let beats = [0.0, 0.5, 1.0, 1.5, 2.0];
            let bpm = median_bpm(&beats).unwrap();
            assert!((bpm - 120.0).abs() < 1.0e-6);
            // A non-finite or backwards interval is ignored.
            let messy = [0.0, 0.5, 0.5, 0.7, 1.2];
            assert!((median_bpm(&messy).unwrap() - 120.0).abs() < 1.0e-6);
        }
    }

    #[test]
    fn queue_priority_cancellation_and_contention() {
        {
            // Queue serves regular before bulk and defers bulk during playback decode.
            let pending = AtomicUsize::new(2);
            let regular_path = PathBuf::from("regular.wav");
            let bulk_path = PathBuf::from("bulk.wav");
            let mut state = QueueState {
                regular: VecDeque::from([AnalysisRequest {
                    path: regular_path.clone(),
                    fingerprint: fingerprint(),
                    pcm: None,
                    pcm_sample_rate: ENGINE_RATE,
                }]),
                bulk: VecDeque::from([BulkRequest {
                    generation: 0,
                    request: AnalysisRequest {
                        path: bulk_path.clone(),
                        fingerprint: fingerprint(),
                        pcm: None,
                        pcm_sample_rate: ENGINE_RATE,
                    },
                }]),
                generation: 0,
                in_flight_bulk: 0,
                closed: false,
            };

            match take_next_job(&mut state, true, &pending) {
                QueueDecision::Job(WorkerJob::Regular(request)) => {
                    assert_eq!(request.path, regular_path);
                }
                _ => panic!("regular work should be served while playback decode is active"),
            }
            match take_next_job(&mut state, true, &pending) {
                QueueDecision::Wait { poll_bulk: true } => {}
                _ => panic!("bulk work should wait while playback decode is active"),
            }
            assert_eq!(state.bulk.len(), 1);
            assert_eq!(pending.load(Ordering::SeqCst), 2);

            match take_next_job(&mut state, false, &pending) {
                QueueDecision::Job(WorkerJob::Bulk(bulk)) => {
                    assert_eq!(bulk.request.path, bulk_path);
                    assert_eq!(state.in_flight_bulk, 1);
                }
                _ => panic!("bulk work should resume once playback decode is idle"),
            }
            assert_eq!(pending.load(Ordering::SeqCst), 2);
        }
        {
            // Cancel bulk discards stale bulk results and preserves regular requests.
            let mut worker = AnalysisWorker::new();
            let bulk_path = temp_wav("bulk-cancel");
            let regular_path = temp_wav("regular-kept");
            let pcm: Arc<[f32]> = Arc::from(vec![0.0f32; 2_048].into_boxed_slice());

            enqueue(
                &mut worker,
                AnalysisRequest {
                    path: bulk_path.clone(),
                    fingerprint: fingerprint(),
                    pcm: Some(Arc::clone(&pcm)),
                    pcm_sample_rate: ENGINE_RATE,
                },
                true,
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while worker.pending() > 0 {
                assert!(std::time::Instant::now() < deadline);
                thread::yield_now();
            }
            worker.cancel_bulk();
            assert!(
                worker.try_recv().is_none(),
                "a completed result from the canceled bulk generation must be dropped"
            );
            assert_eq!(worker.pending(), 0);

            enqueue(
                &mut worker,
                AnalysisRequest {
                    path: bulk_path.clone(),
                    fingerprint: fingerprint(),
                    pcm: Some(Arc::clone(&pcm)),
                    pcm_sample_rate: ENGINE_RATE,
                },
                true,
            );
            enqueue(
                &mut worker,
                AnalysisRequest {
                    path: regular_path.clone(),
                    fingerprint: fingerprint(),
                    pcm: Some(pcm),
                    pcm_sample_rate: ENGINE_RATE,
                },
                false,
            );
            worker.cancel_bulk();

            let outcome = recv_outcome(&worker, Duration::from_secs(30));
            assert_eq!(
                outcome.path, regular_path,
                "canceling bulk analysis must not drop regular requests"
            );
            assert!(worker.try_recv().is_none());
            assert_eq!(worker.pending(), 0);
            let _ = std::fs::remove_file(bulk_path);
            let _ = std::fs::remove_file(regular_path);
        }
        {
            // Contended queue returns bulk request and accepts cancellation.
            let mut worker = AnalysisWorker::new();
            let shared = worker.shared.clone();
            let _guard = lock_queues(&shared);
            let request = AnalysisRequest {
                path: "busy.wav".into(),
                fingerprint: fingerprint(),
                pcm: None,
                pcm_sample_rate: ENGINE_RATE,
            };
            assert!(worker.submit_bulk(request).is_err());
            worker.cancel_bulk();
            assert_eq!(shared.bulk_generation.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn worker_pool_completes_bulk_jobs_and_respects_cancellation() {
        let mut worker = AnalysisWorker::new();
        assert!(worker.handles.len() >= 2);
        let sender = worker.bulk_sender();
        let total_frames = ENGINE_RATE as usize * 8;
        let beat_frames = ENGINE_RATE as usize / 2; // 120 BPM
        let mut stereo = vec![0.0f32; total_frames * 2];
        for frame in 0..total_frames {
            let phase = frame % beat_frames;
            let amp = if phase < 1200 {
                (1.0 - phase as f32 / 1200.0)
                    * (TAU * 110.0 * frame as f32 / ENGINE_RATE as f32).sin()
            } else {
                0.0
            };
            stereo[frame * 2] = amp;
            stereo[frame * 2 + 1] = amp;
        }
        let pcm = Arc::<[f32]>::from(stereo);
        for idx in 0..4 {
            let ok = sender(AnalysisRequest {
                path: PathBuf::from(format!("pool-track-{idx}.wav")),
                fingerprint: FileFingerprint {
                    size: 1000 + idx as u64,
                    modified_unix_ms: Some(1),
                },
                pcm: Some(Arc::clone(&pcm)),
                pcm_sample_rate: ENGINE_RATE,
            });
            assert!(ok);
        }

        let mut received = 0;
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while received < 4 && std::time::Instant::now() < deadline {
            if let Some(outcome) = worker.try_recv() {
                assert!(outcome.bulk);
                let analysis = outcome.result.expect("synthetic track should analyze");
                assert!(analysis.bpm.is_some());
                received += 1;
            } else {
                thread::sleep(Duration::from_millis(10));
            }
        }
        assert_eq!(received, 4);
        assert_eq!(worker.pending(), 0);

        // Cancellation invalidates the sender immediately.
        worker.cancel_bulk();
        assert!(!sender(AnalysisRequest {
            path: PathBuf::from("pool-cancelled.wav"),
            fingerprint: fingerprint(),
            pcm: Some(pcm),
            pcm_sample_rate: ENGINE_RATE,
        }));
    }
}
