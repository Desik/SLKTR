//! `library analyze`.

use super::catalog::Catalog;
use super::{Context, load, reload_if};
use crate::cli::AnalyzeArgs;
use crate::error::{CliError, CliResult};
use crate::report::{AnalyzeFailure, AnalyzeReport};
use slktr_core::analysis::{AnalysisRequest, AnalysisWorker};
use slktr_core::db::{LibraryDb, LibrarySnapshot};
use slktr_core::track_meta::{
    AnalysisSource, CachedTrackAnalysis, FileFingerprint, TrackAnalysis, path_cache_key,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(10);
/// An idle worker pool that owes results for this long has lost its threads.
const STALL: Duration = Duration::from_secs(10);

/// One selected track.
struct Job {
    key: String,
    /// `None` when the file is missing.
    fingerprint: Option<FileFingerprint>,
}

pub(super) fn run(ctx: &Context, args: &AnalyzeArgs) -> CliResult {
    let report = build(ctx, args)?;
    let failed = report.failed.len();
    let total = failed + report.analyzed.len();
    ctx.out.emit(&report)?;
    if failed > 0 {
        return Err(CliError::Failed(format!(
            "{failed} of {total} tracks could not be analyzed"
        )));
    }
    Ok(())
}

/// Whether a track needs (re)analysis.
///
/// A current result that audio analysis already produced is final even if incomplete: silence or
/// beatless material has no BPM however often it is decoded. `Unknown` is what the worker stores
/// when it found nothing at all. Failures store nothing, so they are tried again.
fn is_due(cached: Option<&CachedTrackAnalysis>, current: FileFingerprint) -> bool {
    let Some(cached) = cached else {
        return true;
    };
    cached.fingerprint != current
        || cached.analysis.needs_analysis()
            && !matches!(
                cached.analysis.source,
                AnalysisSource::Audio | AnalysisSource::Unknown
            )
}

/// The work list in report order, without applying `--limit`.
fn select(
    ctx: &Context,
    args: &AnalyzeArgs,
    snapshot: &LibrarySnapshot,
    catalog: &Catalog<'_>,
) -> CliResult<Vec<Job>> {
    let explicit = !args.tracks.is_empty();
    let keys = if explicit {
        let mut seen = HashSet::new();
        let mut keys = Vec::new();
        for track in &args.tracks {
            let key = catalog.resolve(track)?;
            if seen.insert(key.clone()) {
                keys.push(key);
            }
        }
        keys
    } else {
        catalog.members().to_vec()
    };

    let only_due = args.missing_only || !explicit && !args.all;
    let (mut jobs, mut missing) = (Vec::new(), 0);
    for key in keys {
        let path = catalog.path(&key);
        let cached = snapshot.analysis.get_entry(&path);
        let fingerprint = std::fs::metadata(&path)
            .ok()
            .filter(std::fs::Metadata::is_file)
            .map(|metadata| FileFingerprint::from_metadata(&metadata));
        // A complete analysis that came with an imported crate counts too.
        let imported = |current| {
            catalog
                .seed(&key)
                .is_some_and(|seed| seed.fingerprint == current && !seed.needs_analysis())
        };
        match fingerprint {
            Some(current) if only_due && (!is_due(cached, current) || imported(current)) => {}
            Some(_) => jobs.push(Job { key, fingerprint }),
            None if explicit => jobs.push(Job { key, fingerprint }),
            None => {
                if args.all || cached.is_none_or(|c| c.analysis.needs_analysis()) {
                    missing += 1;
                }
            }
        }
    }
    if missing > 0 {
        ctx.out.note(&format!("skipped {missing} missing file(s)"));
    }
    Ok(jobs)
}

fn build(ctx: &Context, args: &AnalyzeArgs) -> CliResult<AnalyzeReport> {
    let (mut db, snapshot) = load(ctx)?;
    let catalog = Catalog::new(&snapshot);
    let jobs = select(ctx, args, &snapshot, &catalog)?;
    let limit = args.limit.map_or(usize::MAX, |limit| limit as usize);
    let results = analyze(ctx, &mut db, &snapshot, &catalog, &jobs, limit);

    let stored = results.iter().any(|result| matches!(result, Some(Ok(()))));
    let reload = reload_if(ctx, stored);
    let after = db.load()?;
    let after = Catalog::new(&after);
    let mut analyzed = Vec::new();
    let mut failed = Vec::new();
    let mut remaining = 0;
    for (job, result) in jobs.iter().zip(results) {
        let error = match result {
            Some(Ok(())) => {
                analyzed.push(after.info(&job.key));
                continue;
            }
            Some(Err(error)) => error,
            None => {
                remaining += 1;
                continue;
            }
        };
        failed.push(AnalyzeFailure {
            path: catalog.path(&job.key).to_string_lossy().into_owned(),
            error,
        });
    }
    Ok(AnalyzeReport {
        analyzed,
        failed,
        remaining,
        reload,
    })
}

/// Runs the jobs on the worker pool and stores each result as it arrives, so an interrupted run
/// keeps what is done. Stops after `limit` stored results: failures do not count, so files that
/// always fail cannot keep repeated runs from progressing. One outcome per job; `None` when it was
/// left out.
fn analyze(
    ctx: &Context,
    db: &mut LibraryDb,
    snapshot: &LibrarySnapshot,
    catalog: &Catalog<'_>,
    jobs: &[Job],
    limit: usize,
) -> Vec<Option<Result<(), String>>> {
    let mut results: Vec<Option<Result<(), String>>> = jobs.iter().map(|_| None).collect();
    let mut queue = VecDeque::new();
    let mut waiting = HashSet::new();
    let (mut stored, mut failed) = (0, 0);
    let progress = |done: usize, failed: usize, key: &str, summary: &str| {
        let total = jobs.len().min(limit.saturating_add(failed));
        let title = catalog.info(key).title;
        ctx.out
            .note(&format!("[{done}/{total}] {title}  {summary}"));
    };
    for (job, result) in jobs.iter().zip(&mut results) {
        let path = catalog.path(&job.key);
        if let Some(fingerprint) = job.fingerprint {
            queue.push_back(AnalysisRequest {
                path,
                fingerprint,
                pcm: None,
            });
        } else {
            failed += 1;
            progress(failed, failed, &job.key, "failed: file not found");
            *result = Some(Err("file not found".to_owned()));
        }
    }
    if queue.is_empty() {
        return results;
    }

    let positions: HashMap<String, usize> = jobs
        .iter()
        .enumerate()
        .map(|(index, job)| (path_cache_key(&catalog.path(&job.key)), index))
        .collect();
    // Follows what is stored, for the progress line.
    let mut cache = snapshot.analysis.clone();
    let mut worker = AnalysisWorker::new();
    let mut progressed = Instant::now();
    loop {
        // Every track in flight may succeed, so never have more than the limit still allows.
        while stored + waiting.len() < limit
            && let Some(request) = queue.pop_front()
        {
            let key = path_cache_key(&request.path);
            if let Err(request) = worker.submit(request) {
                queue.push_front(request);
                break;
            }
            waiting.insert(key);
        }
        if waiting.is_empty() && (queue.is_empty() || stored >= limit) {
            break;
        }
        let Some(outcome) = worker.try_recv() else {
            if worker.busy() {
                progressed = Instant::now();
            } else if progressed.elapsed() > STALL {
                for result in results.iter_mut().filter(|result| result.is_none()) {
                    *result = Some(Err("the analysis worker stopped".to_owned()));
                }
                break;
            }
            std::thread::sleep(POLL);
            continue;
        };
        progressed = Instant::now();
        let key = path_cache_key(&outcome.path);
        waiting.remove(&key);
        let Some(&index) = positions.get(&key) else {
            continue;
        };
        let job = &jobs[index];
        let path = outcome.path;
        let result = outcome.result.and_then(|analysis| {
            if let Some(seed) = catalog.seed(&job.key) {
                db.merge_analysis(&path, seed.fingerprint, seed)?;
                cache.merge_analysis(path.clone(), seed.fingerprint, seed.clone());
            }
            db.merge_analysis(&path, outcome.fingerprint, &analysis)?;
            cache.merge_analysis(path.clone(), outcome.fingerprint, analysis);
            Ok(())
        });
        let line = match &result {
            Ok(()) => {
                stored += 1;
                summary(cache.get(&path))
            }
            Err(error) => {
                failed += 1;
                format!("failed: {error}")
            }
        };
        progress(stored + failed, failed, &job.key, &line);
        for warning in &outcome.warnings {
            ctx.out.note(&format!("  warning: {warning}"));
        }
        results[index] = Some(result);
    }
    results
}

fn summary(analysis: Option<&TrackAnalysis>) -> String {
    let bpm = analysis
        .and_then(TrackAnalysis::effective_bpm)
        .map_or_else(|| "no BPM".to_owned(), |bpm| format!("{bpm:.1} BPM"));
    let key = analysis
        .and_then(|analysis| analysis.key)
        .map_or_else(|| "no key".to_owned(), |key| key.standard());
    format!("{bpm}  {key}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_audio_results_are_not_redone_until_the_file_changes() {
        let now = FileFingerprint {
            size: 10,
            modified_unix_ms: Some(1),
        };
        let cached = |source| CachedTrackAnalysis {
            path: "silence.wav".into(),
            fingerprint: now,
            analysis: TrackAnalysis {
                source,
                ..TrackAnalysis::default()
            },
        };
        assert!(is_due(None, now));
        assert!(!is_due(Some(&cached(AnalysisSource::Unknown)), now));
        assert!(!is_due(Some(&cached(AnalysisSource::Audio)), now));
        assert!(is_due(Some(&cached(AnalysisSource::Import)), now));
        assert!(is_due(
            Some(&cached(AnalysisSource::Audio)),
            FileFingerprint { size: 11, ..now }
        ));
    }
}
