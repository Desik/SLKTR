use super::list::{AuditResults, Finding, ScanResults, cutoff_reason};
use super::*;
use slktr_core::crate_list::MediaKind;
use slktr_core::health::{self, DeepAuditOutcome};
use slktr_core::relink::detect_duplicates;
use std::collections::VecDeque;

/// One audio audit. Each track is its own library job, so edits are saved and STOP works between
/// tracks.
struct Audit {
    waiting: VecDeque<PathBuf>,
    total: usize,
    checked: usize,
    flagged: Vec<Finding>,
    failed: usize,
    cancel: Arc<AtomicBool>,
}

impl State {
    pub(crate) fn care_scan(&mut self) {
        let art_root = slktr_core::art_cache::ArtCache::new(rune::is_headless())
            .root()
            .to_path_buf();
        let cancel = self.care_cancel_flag();
        let result = self.start_library_read(
            "Scanning library health",
            move |db| {
                let cancelled = || cancel.load(Ordering::Relaxed);
                let report = health::scan_library(db, &art_root, &cancelled)?;
                let groups = detect_duplicates(db, &cancelled)?.groups;
                let results = ScanResults::new(report.issues, groups);
                Ok((results, report.tracks_checked, report.scanned_at))
            },
            |state, result| match result {
                Ok((mut results, checked, scanned_at)) => {
                    for findings in &mut results.findings {
                        state.mark_in_library(findings);
                    }
                    state.care.scan = Some(results);
                    state.care.last_scan = scanned_at;
                    state.care_status(format!("Library scan complete. Checked {checked} tracks."));
                }
                Err(error) => state.care_fault("Library scan failed", &error),
            },
        );
        self.care_job_status(result, "Scanning library health…", "Library scan failed");
    }

    /// Starts the audio audit, or stops the one that is running.
    pub(crate) fn care_audit(&mut self) {
        if self.care.auditing {
            self.cancel_library_care();
            self.care_status("Stopping the audio audit…");
            return;
        }
        if self.library_job_busy() {
            self.care_status("Wait for the current library job to finish.");
            return;
        }
        let waiting: VecDeque<_> = self
            .library
            .entries
            .iter()
            .filter(|entry| entry.media_kind == MediaKind::Audio)
            .map(|entry| entry.path.clone())
            .collect();
        if waiting.is_empty() {
            self.care_status("The library has no audio tracks to audit.");
            return;
        }
        let cancel = self.care_cancel_flag();
        self.audit_next(Audit {
            total: waiting.len(),
            waiting,
            checked: 0,
            flagged: Vec::new(),
            failed: 0,
            cancel,
        });
    }

    fn audit_next(&mut self, mut audit: Audit) {
        let stopped = audit.cancel.load(Ordering::Relaxed);
        let next = if stopped {
            None
        } else {
            audit.waiting.pop_front()
        };
        let Some(path) = next else {
            self.care.auditing = false;
            let mut message = format!(
                "Audio audit {}. Checked {} of {} tracks. Possible bandwidth limits in {}.",
                if stopped { "stopped" } else { "complete" },
                audit.checked,
                audit.total,
                audit.flagged.len(),
            );
            if audit.failed != 0 {
                message.push_str(&format!(" Could not audit {} tracks.", audit.failed));
            }
            self.mark_in_library(&mut audit.flagged);
            self.care.audit = Some(AuditResults {
                flagged: audit.flagged,
                checked: audit.checked,
                total: audit.total,
                finished_at: slktr_core::backup::local_now().unwrap_or_default(),
            });
            self.care_status(message);
            return;
        };
        self.care.auditing = true;
        let position = audit.total - audit.waiting.len();
        let working = format!("Auditing audio… {position} of {}.", audit.total);
        let cancel = audit.cancel.clone();
        let audited = path.clone();
        let result = self.start_library_read(
            "Auditing library audio",
            // A track that cannot be read is counted. It does not stop the audit.
            move |db| {
                Ok(health::audit_track(db, &path, &|| {
                    cancel.load(Ordering::Relaxed)
                }))
            },
            move |state, result| match result {
                Ok(outcome) => {
                    match outcome {
                        Ok(result) => {
                            audit.checked += 1;
                            if let DeepAuditOutcome::PossibleBandwidthLimit { cutoff_hz } =
                                result.outcome
                            {
                                audit
                                    .flagged
                                    .push(Finding::new(audited, cutoff_reason(cutoff_hz)));
                            }
                        }
                        Err(_) if audit.cancel.load(Ordering::Relaxed) => {}
                        Err(_) => audit.failed += 1,
                    }
                    state.audit_next(audit);
                }
                Err(error) => {
                    state.care.auditing = false;
                    state.care_fault("Audio audit failed", &error);
                }
            },
        );
        if result.is_err() {
            self.care.auditing = false;
        }
        self.care_job_status(result, &working, "Audio audit failed");
    }

    pub(super) fn care_job_status(
        &mut self,
        result: Result<(), String>,
        working: &str,
        failure: &str,
    ) {
        match result {
            Ok(()) => self.care_status(working),
            Err(error) => self.care_fault(failure, &error),
        }
    }
}
