//! Diagnostics: the in-app log, the system summary, the text report and the latest
//! `slktr-cli test` results.
//!
//! **Never call [`DiagnosticLogRing`] from an audio callback.** It takes a mutex and allocates.
//! The audio thread stays lock-free and allocation-free: it counts into atomics, and the control
//! thread may log what it reads from them.

#![forbid(unsafe_code)]

use slktr_core::i18n::reason;
use slktr_core::i18n::{TextKey, say};
use slktr_core::tooltips::Locale;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{FileDialogOptions, Tx};
use serde::Deserialize;
use slktr_core::asio_detect::AudioBackend;
use slktr_core::audio::dvs::DvsMode;
use slktr_core::preset::config_dir;

use crate::State;
use crate::ipc_host::AudioEngineState;

/// Entries the default ring keeps.
pub(crate) const DEFAULT_LOG_CAPACITY: usize = 200;
/// The folder `slktr-cli test` writes to, inside the settings folder.
const TESTS_DIR: &str = "equipment-tests";
const RESULTS_FILE: &str = "results.json";
/// A larger results file is not read, so a broken one cannot stall the window.
const MAX_RESULTS_BYTES: u64 = 8 * 1024 * 1024;

// ── Log ──────────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LogLevel {
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "each category is logged by the part of the app it names"
)]
pub(crate) enum LogCategory {
    Engine,
    Audio,
    Midi,
    Dvs,
    Skin,
    Config,
    Library,
}

impl LogCategory {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Engine => "Engine",
            Self::Audio => "Audio",
            Self::Midi => "MIDI",
            Self::Dvs => "DVS",
            Self::Skin => "Skin",
            Self::Config => "Config",
            Self::Library => "Library",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiagnosticLogEntry {
    /// Seconds since the Unix epoch.
    pub(crate) timestamp_secs: u64,
    pub(crate) level: LogLevel,
    pub(crate) category: LogCategory,
    pub(crate) message: String,
}

impl DiagnosticLogEntry {
    /// `HH:MM:SS`, UTC.
    pub(crate) fn clock(&self) -> String {
        let day = self.timestamp_secs % 86_400;
        format!("{:02}:{:02}:{:02}", day / 3600, day / 60 % 60, day % 60)
    }
}

/// A bounded log shared by clones. When full, the oldest entry is dropped. Control threads only:
/// see the module comment.
#[derive(Clone, Debug)]
pub(crate) struct DiagnosticLogRing {
    entries: Arc<Mutex<VecDeque<DiagnosticLogEntry>>>,
    capacity: usize,
}

impl Default for DiagnosticLogRing {
    fn default() -> Self {
        Self::new(DEFAULT_LOG_CAPACITY)
    }
}

#[allow(dead_code, reason = "the app need not use every level or query")]
impl DiagnosticLogRing {
    /// A ring of at least one entry.
    pub(crate) fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            entries: Arc::new(Mutex::new(VecDeque::with_capacity(capacity))),
            capacity,
        }
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<DiagnosticLogEntry>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn push(&self, level: LogLevel, category: LogCategory, message: impl Into<String>) {
        let entry = DiagnosticLogEntry {
            timestamp_secs: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs()),
            level,
            category,
            message: message.into(),
        };
        let mut entries = self.lock();
        while entries.len() >= self.capacity {
            entries.pop_front();
        }
        entries.push_back(entry);
    }

    pub(crate) fn info(&self, category: LogCategory, message: impl Into<String>) {
        self.push(LogLevel::Info, category, message);
    }

    pub(crate) fn warn(&self, category: LogCategory, message: impl Into<String>) {
        self.push(LogLevel::Warn, category, message);
    }

    pub(crate) fn error(&self, category: LogCategory, message: impl Into<String>) {
        self.push(LogLevel::Error, category, message);
    }

    /// Oldest first.
    pub(crate) fn entries(&self) -> Vec<DiagnosticLogEntry> {
        self.lock().iter().cloned().collect()
    }

    pub(crate) fn clear(&self) {
        self.lock().clear();
    }

    pub(crate) fn len(&self) -> usize {
        self.lock().len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }
}

// ── Summary and report ───────────────────────────────────────────────────────────────────────

/// One MIDI direction: the port the DJ chose and the port that is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MidiPortState {
    pub(crate) wanted: Option<String>,
    pub(crate) active: Option<String>,
}

impl MidiPortState {
    /// Whether a chosen port is not open.
    pub(crate) fn is_waiting(&self) -> bool {
        self.wanted.is_some() && self.active.is_none()
    }

    pub(crate) fn text(&self, locale: Locale) -> String {
        match (&self.active, &self.wanted) {
            (Some(active), _) => active.clone(),
            (None, Some(wanted)) => say::DiagnosticsWaitingFor { device: wanted }.with(locale),
            (None, None) => TextKey::DiagnosticsNotSelected.text(locale).to_owned(),
        }
    }
}

/// What the app is doing now, as plain values.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DiagnosticSummary {
    pub(crate) app_version: String,
    pub(crate) engine_state: AudioEngineState,
    pub(crate) backend: &'static str,
    pub(crate) output_device: Option<String>,
    pub(crate) output_note: String,
    pub(crate) sample_rate: u32,
    /// `None` when the driver does not report it.
    pub(crate) buffer_frames: Option<u32>,
    pub(crate) latency_ms: Option<f32>,
    /// Output xruns and detected dropouts, one count since the app started.
    pub(crate) output_dropouts: u64,
    pub(crate) input_underruns: u64,
    pub(crate) input_overruns: u64,
    pub(crate) midi_input: MidiPortState,
    pub(crate) midi_output: MidiPortState,
    pub(crate) dvs_enabled: bool,
    pub(crate) dvs_modes: [&'static str; 2],
    pub(crate) skin_id: String,
}

impl DiagnosticSummary {
    pub(crate) fn sample_rate_text(&self) -> String {
        format!("{} Hz", self.sample_rate)
    }

    pub(crate) fn buffer_text(&self, locale: Locale) -> String {
        self.buffer_frames.map_or_else(
            || TextKey::DiagnosticsNotReported.text(locale).to_owned(),
            |frames| format!("{frames} frames"),
        )
    }

    pub(crate) fn latency_text(&self, locale: Locale) -> String {
        self.latency_ms.map_or_else(
            || TextKey::DiagnosticsLatencyUnknown.text(locale).to_owned(),
            |ms| format!("{ms:.1} ms"),
        )
    }

    pub(crate) fn dropout_text(&self, locale: Locale) -> String {
        say::DiagnosticsDropoutCounts {
            outputs: self.output_dropouts,
            inputs: &self
                .input_underruns
                .saturating_add(self.input_overruns)
                .to_string(),
        }
        .with(locale)
    }

    pub(crate) fn dvs_text(&self, locale: Locale) -> String {
        if self.dvs_enabled {
            format!("A {}, B {}", self.dvs_modes[0], self.dvs_modes[1])
        } else {
            TextKey::DiagnosticsOff.text(locale).to_owned()
        }
    }
}

const fn dvs_mode_name(mode: DvsMode) -> &'static str {
    match mode {
        DvsMode::Int => "INT",
        DvsMode::Abs => "ABS",
        DvsMode::Rel => "REL",
        DvsMode::Thru => "THRU",
    }
}

/// Reads cached and atomic values only. It never scans or opens a device.
pub(crate) fn collect_summary(state: &State) -> DiagnosticSummary {
    let active = state.engine.audio_active_outputs();
    let sample_rate = state.engine.sample_rate();
    let backend = active
        .main
        .as_ref()
        .and_then(|device| device.id.as_deref())
        .map_or(AudioBackend::Wasapi, AudioBackend::from_device_id);
    DiagnosticSummary {
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        engine_state: state.audio_engine_state(),
        backend: backend.caption(),
        output_device: active.main.map(|device| device.name),
        output_note: state.engine.output_status(),
        sample_rate,
        buffer_frames: active.buffer_frames,
        latency_ms: active
            .buffer_frames
            .filter(|_| sample_rate > 0)
            .map(|frames| frames as f32 * 1000.0 / sample_rate as f32),
        output_dropouts: state.engine.audio_xrun_count(),
        input_underruns: state.deck_input_underruns.iter().sum(),
        input_overruns: state.deck_input_overruns.iter().sum(),
        midi_input: MidiPortState {
            wanted: state.midi.wanted_port().map(str::to_owned),
            active: state.midi.port().map(str::to_owned),
        },
        midi_output: MidiPortState {
            wanted: state.midi_host.out.wanted_port().map(str::to_owned),
            active: state.midi_host.out.port().map(str::to_owned),
        },
        dvs_enabled: state.settings.dvs_enabled,
        dvs_modes: [0, 1].map(|deck| dvs_mode_name(state.dvs_effective_mode(deck))),
        skin_id: state.settings.effective_skin_id(),
    }
}

/// The user's home folders, which hold the user name.
fn home_dirs() -> Vec<String> {
    ["USERPROFILE", "HOME"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|value| value.to_string_lossy().into_owned())
        .collect()
}

/// Replaces each home folder in `text` with `~`, whatever its letter case or separators.
fn redact_homes(text: &str, homes: &[String]) -> String {
    let mut out = text.to_owned();
    for home in homes {
        let home = home.trim_end_matches(['/', '\\']);
        // A bare root would replace ordinary separators.
        if home.len() < 4 {
            continue;
        }
        let forward = home.replace('\\', "/");
        let escaped = home.replace('\\', "\\\\");
        for variant in [home, forward.as_str(), escaped.as_str()] {
            out = replace_path_prefix(&out, variant);
        }
    }
    out
}

fn replace_path_prefix(text: &str, prefix: &str) -> String {
    // ASCII lower-casing keeps every byte offset.
    let hay = text.to_ascii_lowercase();
    let needle = prefix.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (at, _) in hay.match_indices(&needle) {
        let end = at + needle.len();
        // `C:\Users\Al` must not match inside `C:\Users\Alan`.
        let longer_name = text[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
        if longer_name {
            continue;
        }
        out.push_str(&text[done..at]);
        out.push('~');
        done = end;
    }
    out.push_str(&text[done..]);
    out
}

/// Plain text for the clipboard and the log file, with home folders replaced by `~`.
pub(crate) fn format_diagnostic_report(
    summary: &DiagnosticSummary,
    entries: &[DiagnosticLogEntry],
) -> String {
    report_text(summary, entries, &home_dirs())
}

fn report_text(
    summary: &DiagnosticSummary,
    entries: &[DiagnosticLogEntry],
    homes: &[String],
) -> String {
    let mut lines = vec![
        format!("SLKTR {} diagnostics", summary.app_version),
        String::new(),
        format!("Audio engine: {:?}", summary.engine_state),
        format!("Audio backend: {}", summary.backend),
        format!(
            "Output device: {}",
            summary.output_device.as_deref().unwrap_or("None")
        ),
        format!("Output status: {}", summary.output_note),
        format!("Sample rate: {}", summary.sample_rate_text()),
        format!("Buffer size: {}", summary.buffer_text(Locale::En)),
        format!("Estimated latency: {}", summary.latency_text(Locale::En)),
        format!("Output xruns and dropouts: {}", summary.output_dropouts),
        format!(
            "Input underruns: {}, overruns: {}",
            summary.input_underruns, summary.input_overruns
        ),
        format!("MIDI input: {}", summary.midi_input.text(Locale::En)),
        format!("MIDI output: {}", summary.midi_output.text(Locale::En)),
        format!("DVS: {}", summary.dvs_text(Locale::En)),
        format!("Skin: {}", summary.skin_id),
        String::new(),
        "Recent log (UTC):".to_owned(),
    ];
    if entries.is_empty() {
        lines.push("No entries.".to_owned());
    }
    lines.extend(entries.iter().map(|entry| {
        format!(
            "{} {} [{}] {}",
            entry.clock(),
            entry.level.label(),
            entry.category.label(),
            entry.message.replace(['\r', '\n'], " ")
        )
    }));
    let mut text = lines.join("\n");
    text.push('\n');
    redact_homes(&text, homes)
}

// ── `slktr-cli test` results ─────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TestOutcome {
    Passed,
    Failed,
    NotSure,
    NotTested,
}

/// The newest result of one test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AssistedTestCase {
    /// The catalog ID, such as `A3`.
    pub(crate) id: String,
    pub(crate) outcome: TestOutcome,
    /// UTC, such as `2026-12-28 21:40`.
    pub(crate) finished: String,
    /// The finding of the step that decided the outcome.
    pub(crate) finding: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AssistedTestReport {
    /// When the newest test finished, UTC.
    pub(crate) finished: String,
    pub(crate) passed: usize,
    pub(crate) failed: usize,
    /// Not tested or not sure.
    pub(crate) skipped: usize,
    /// Failures first, then by ID.
    pub(crate) cases: Vec<AssistedTestCase>,
}

/// The fields of `slktr-hwtest`'s `ResultRecord` that the app shows.
#[derive(Deserialize)]
struct ResultRecord {
    id: String,
    outcome: TestOutcome,
    #[serde(default)]
    finished: String,
    #[serde(default)]
    steps: Vec<StepRecord>,
}

#[derive(Deserialize)]
struct StepRecord {
    outcome: TestOutcome,
    #[serde(default)]
    finding: String,
}

/// The newest result of each test saved under `config_dir`. `None` when there is none or the
/// file cannot be read. The file is never changed.
pub(crate) fn load_latest_equipment_test_report(config_dir: &Path) -> Option<AssistedTestReport> {
    let path = config_dir.join(TESTS_DIR).join(RESULTS_FILE);
    if std::fs::metadata(&path).ok()?.len() > MAX_RESULTS_BYTES {
        return None;
    }
    let records: Vec<ResultRecord> =
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    // Newest last in the file, so a later record replaces an earlier one.
    let newest: BTreeMap<String, ResultRecord> = records
        .into_iter()
        .map(|record| (record.id.to_ascii_uppercase(), record))
        .collect();
    let mut cases: Vec<AssistedTestCase> = newest
        .into_iter()
        .map(|(id, record)| {
            let finding = record
                .steps
                .iter()
                .find(|step| step.outcome == record.outcome && !step.finding.is_empty())
                .map(|step| step.finding.clone())
                .unwrap_or_default();
            AssistedTestCase {
                id,
                outcome: record.outcome,
                finished: record.finished,
                finding,
            }
        })
        .collect();
    let finished = cases.iter().map(|case| case.finished.clone()).max()?;
    let count = |outcome| cases.iter().filter(|case| case.outcome == outcome).count();
    let passed = count(TestOutcome::Passed);
    let failed = count(TestOutcome::Failed);
    let skipped = cases.len() - passed - failed;
    // Stable, so each group keeps its ID order.
    cases.sort_by_key(|case| case.outcome != TestOutcome::Failed);
    Some(AssistedTestReport {
        finished,
        passed,
        failed,
        skipped,
        cases,
    })
}

pub(crate) fn equipment_tests_dir() -> PathBuf {
    config_dir().join(TESTS_DIR)
}

// ── Actions ──────────────────────────────────────────────────────────────────────────────────

impl State {
    fn diagnostic_report(&self) -> String {
        format_diagnostic_report(&collect_summary(self), &self.diagnostics_log.entries())
    }

    pub(crate) fn copy_diagnostic_details(&mut self, tx: &mut Tx) {
        let text = self.diagnostic_report();
        tx.copy_then(text, |state: &mut State, result, _| match result {
            Ok(()) => state.status = TextKey::MessageDiagnosticDetailsCopied.into(),
            Err(error) => {
                state.status = say::MessageCouldNotCopyTheDiagnosticDetails {
                    error: reason(&error),
                }
                .say();
                state
                    .diagnostics_log
                    .warn(LogCategory::Engine, state.status.en());
            }
        });
    }

    pub(crate) fn export_diagnostic_log(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: TextKey::DialogExportLog.text(self.settings.locale).into(),
            file_name: Some("slktr-diagnostics.log".into()),
            filters: vec![(
                TextKey::DialogLogFiles.text(self.settings.locale).into(),
                vec!["log".into(), "txt".into()],
            )],
            ..Default::default()
        };
        tx.save_file(options, |state: &mut State, result, _| match result {
            Ok(Some(path)) => match std::fs::write(&path, state.diagnostic_report()) {
                Ok(()) => {
                    state.status = TextKey::MessageDiagnosticLogExported.into();
                    state
                        .diagnostics_log
                        .info(LogCategory::Config, "Diagnostic log exported.");
                }
                Err(error) => {
                    state.status = say::MessageCouldNotExportTheLog {
                        error: reason(&error),
                    }
                    .say();
                    state
                        .diagnostics_log
                        .error(LogCategory::Config, state.status.en());
                }
            },
            Ok(None) => state.status = TextKey::MessageLogExportCancelled.into(),
            Err(error) => {
                state.status = say::MessageLogExportError {
                    error: reason(&error),
                }
                .say()
            }
        });
    }

    pub(crate) fn open_equipment_reports_folder(&mut self) {
        let dir = equipment_tests_dir();
        let program = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let opened = std::fs::create_dir_all(&dir)
            .and_then(|()| Command::new(program).arg(&dir).spawn().map(drop));
        if let Err(error) = opened {
            self.status = say::MessageCouldNotOpenTheReportsFolder {
                error: reason(&error),
            }
            .say();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_keeps_newest_entries_and_hides_the_home_folder() {
        // A full ring keeps the newest entries in order.
        {
            let ring = DiagnosticLogRing::default();
            let shared = ring.clone();
            for n in 0..250 {
                shared.info(LogCategory::Engine, n.to_string());
            }
            let entries = ring.entries();
            assert_eq!(ring.len(), 200);
            assert_eq!(entries[0].message, "50");
            assert_eq!(entries[199].message, "249");
            ring.clear();
            assert!(shared.is_empty());
        }

        // The report lists values and hides the home folder.
        {
            let summary = DiagnosticSummary {
                app_version: "0.2.3".into(),
                sample_rate: 48_000,
                buffer_frames: Some(128),
                latency_ms: Some(128.0 * 1000.0 / 48_000.0),
                output_note: r"Saved in c:\users\al\Music".into(),
                ..Default::default()
            };
            let entry = DiagnosticLogEntry {
                timestamp_secs: 3_723,
                level: LogLevel::Error,
                category: LogCategory::Config,
                message: "C:/Users/Al/a.json and\nC:\\Users\\Alan\\b.json".into(),
            };
            let text = report_text(&summary, &[entry], &[r"C:\Users\Al".to_owned()]);
            assert!(text.contains("Buffer size: 128 frames"), "{text}");
            assert!(text.contains("Estimated latency: 2.7 ms"), "{text}");
            assert!(text.contains(r"Saved in ~\Music"), "{text}");
            assert!(
                text.contains(r"01:02:03 ERROR [Config] ~/a.json and C:\Users\Alan\b.json"),
                "{text}"
            );
        }
    }
}
