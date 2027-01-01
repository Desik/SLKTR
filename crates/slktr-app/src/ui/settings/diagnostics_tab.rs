//! Diagnostics: an Overview page (live values, actions, portable settings, recent log) and an
//! Assisted Test page that runs the guided tests of `slktr-hwtest` inside SLKTR.
//!
//! The runner uses the same engine, store and result files as `slktr-cli test`. It reaches SLKTR
//! through the IPC command handler on the UI thread, so it needs no connection. `State::poll`
//! drives it with [`State::poll_assisted_test`], also while Settings is closed, because most
//! steps need the console.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{DiagnosticsPage, hairline, pane, section_title};
use crate::State;
use crate::diagnostics::{
    AssistedTestCase, AssistedTestReport, DiagnosticLogEntry, LogLevel, TestOutcome,
    collect_summary, equipment_tests_dir, load_latest_equipment_test_report,
};
use crate::ipc_host::AudioEngineState;
use crate::preset::config_dir;
use crate::ui::theme::{HARDWARE_RADIUS, Palette, TYPE_BUTTON_SMALL, TYPE_META, label, mono};
use crate::ui::tooltip::{TooltipExt, tr};
use rune::{Color, Cursor, El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row, text_input};
use slktr_core::i18n::{Text, TextKey, reason};
use slktr_core::say;
use slktr_core::tooltips::{Locale, TooltipId};
use slktr_hwtest::catalog::{self, TESTS};
use slktr_hwtest::{
    AnsweredBy, App, AppError, Audience, Engine, Group, Input, Line, Outcome, Phase, Step,
    StepKind, Store, TestDef, UndoEntry, UndoList, View, YesNo, build_report, readiness,
    told_before,
};
use slktr_ipc::protocol::{
    AppSetParams, AppStatusResult, AudioDevicesParams, AudioDevicesResult, AudioSetParams, Command,
    DeckId, DvsStatusResult, DvsTelemetryParams, DvsTelemetryResult, IsolatorMode,
    METHOD_NOT_FOUND, MidiMonitorParams, MidiMonitorResult, MidiSetParams, MidiStatusResult,
    MidiTargetsResult, NoParams, REJECTED, Reply, RpcError,
};
use slktr_ui::popover::settings_segmented_button as popover_segmented_button;

/// Height of the log well before it scrolls.
const LOG_H: f32 = 132.0;
/// How long the test results are kept before the file is read again.
const REPORT_EVERY: Duration = Duration::from_secs(2);

/// When the results were read, the settings folder then, and what was found.
type CachedReport = (Instant, PathBuf, Option<AssistedTestReport>);

thread_local! {
    static REPORT: RefCell<Option<CachedReport>> = const { RefCell::new(None) };
}

fn latest_report() -> Option<AssistedTestReport> {
    let dir = config_dir();
    REPORT.with_borrow_mut(|cache| {
        if let Some((read, from, report)) = cache
            && *from == dir
            && read.elapsed() < REPORT_EVERY
        {
            return report.clone();
        }
        let report = load_latest_equipment_test_report(&dir);
        *cache = Some((Instant::now(), dir, report.clone()));
        report
    })
}

// ── Shared pieces ────────────────────────────────────────────────────────────────────────────

fn button_face(p: &Palette, key: &'static str, caption: &'static str) -> El {
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .h(24.0)
        .min_h(24.0)
        .px(8.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .child(label(caption, TYPE_META, 700.0, p.ink))
}

fn heading(p: &Palette, title: &str) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(section_title(p, title))
        .child(hairline(p))
}

fn note(p: &Palette, copy: &str) -> El {
    label(copy, TYPE_META, 500.0, p.muted)
        .wrap()
        .w_full()
        .shrink_by(0.0)
}

fn card(p: &Palette) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .padding(8.0)
        .gap(6.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
}

// ── Overview ─────────────────────────────────────────────────────────────────────────────────

/// One half of a telemetry row: the name over the value.
fn metric(p: &Palette, name: &str, value: String, color: Color) -> El {
    col()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .gap(2.0)
        .child(label(name, TYPE_META, 500.0, p.muted))
        .child(mono(value, TYPE_BUTTON_SMALL, 500.0, color).wrap().w_full())
}

fn pair(left: El, right: El) -> El {
    row()
        .w_full()
        .shrink_by(0.0)
        .gap(10.0)
        .child(left)
        .child(right)
}

fn telemetry(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let summary = collect_summary(state);
    let engine_color = if summary.engine_state == AudioEngineState::Running {
        p.status_ok
    } else {
        p.amber
    };
    let device = summary
        .output_device
        .clone()
        .unwrap_or_else(|| TextKey::DiagnosticsNoOutput.text(locale).to_owned());
    let count_color = |count: u64| if count == 0 { p.ink } else { p.amber };
    let port_color = |waiting: bool| if waiting { p.amber } else { p.ink };
    let dropouts = summary
        .output_dropouts
        .saturating_add(summary.input_underruns)
        .saturating_add(summary.input_overruns);
    card(p)
        .gap(8.0)
        .child(pair(
            metric(
                p,
                TextKey::DiagnosticsAudioEngine.text(locale),
                match summary.engine_state {
                    AudioEngineState::Running => TextKey::DiagnosticsEngineRunning.text(locale),
                    AudioEngineState::Stopped => TextKey::DiagnosticsEngineStopped.text(locale),
                    AudioEngineState::Stalled => TextKey::DiagnosticsEngineStalled.text(locale),
                }
                .to_owned(),
                engine_color,
            ),
            metric(
                p,
                TextKey::DiagnosticsBackendDevice.text(locale),
                format!("{} · {device}", summary.backend),
                p.ink,
            ),
        ))
        .child(pair(
            metric(
                p,
                TextKey::DiagnosticsSampleRate.text(locale),
                summary.sample_rate_text(),
                p.ink,
            ),
            metric(
                p,
                TextKey::DiagnosticsBufferSize.text(locale),
                summary.buffer_text(locale),
                p.ink,
            ),
        ))
        .child(pair(
            metric(
                p,
                TextKey::DiagnosticsLatency.text(locale),
                summary.latency_text(locale),
                p.ink,
            ),
            metric(
                p,
                TextKey::DiagnosticsDropouts.text(locale),
                summary.dropout_text(locale),
                count_color(dropouts),
            ),
        ))
        .child(pair(
            metric(
                p,
                TextKey::DiagnosticsMidiIn.text(locale),
                summary.midi_input.text(locale),
                port_color(summary.midi_input.is_waiting()),
            ),
            metric(
                p,
                TextKey::DiagnosticsMidiOut.text(locale),
                summary.midi_output.text(locale),
                port_color(summary.midi_output.is_waiting()),
            ),
        ))
        .child(pair(
            metric(p, "DVS", summary.dvs_text(locale), p.ink),
            metric(
                p,
                TextKey::DiagnosticsSkinVersion.text(locale),
                format!("{} · {}", summary.skin_id, summary.app_version),
                p.ink,
            ),
        ))
}

fn actions(locale: Locale, p: &Palette) -> El {
    row()
        .w_full()
        .shrink_by(0.0)
        .gap(5.0)
        .child(
            button_face(
                p,
                "settings-diagnostics-rescan",
                TextKey::AudioRescanDevices.text(locale),
            )
            .on_press(|state: &mut State| state.rescan_audio_routing())
            .tooltip(TooltipId::AudioSettingsRefresh),
        )
        .child(
            button_face(
                p,
                "settings-diagnostics-copy",
                TextKey::DiagnosticsCopy.text(locale),
            )
            .on_press(|state: &mut State, tx: &mut Tx| state.copy_diagnostic_details(tx))
            .text_tooltip(
                tr("Copy diagnostic details", "Copiar datos de diagnóstico"),
                Some(tr(
                    "Copy these values and the recent log as plain text.",
                    "Copia estos valores y el registro reciente como texto.",
                )),
            ),
        )
        .child(
            button_face(
                p,
                "settings-diagnostics-export",
                TextKey::DiagnosticsExportLog.text(locale),
            )
            .on_press(|state: &mut State, tx: &mut Tx| state.export_diagnostic_log(tx))
            .text_tooltip(
                tr("Export log file", "Exportar registro"),
                Some(tr(
                    "Save the same text to a file you choose.",
                    "Guarda el mismo texto en el archivo que elijas.",
                )),
            ),
        )
}

fn portable(locale: Locale, p: &Palette) -> El {
    card(p)
        .child(note(
            p,
            TextKey::UiSaveOrRestoreSettingsKeybindsMidi.text(locale),
        ))
        .child(
            row()
                .w_full()
                .shrink_by(0.0)
                .gap(5.0)
                .child(
                    button_face(
                        p,
                        "settings-diagnostics-export-settings",
                        TextKey::DiagnosticsExportSettings.text(locale),
                    )
                    .on_press(|state: &mut State, tx: &mut Tx| state.export_portable_settings(tx))
                    .text_tooltip(
                        tr("Export settings", "Exportar ajustes"),
                        Some(tr(
                            "Save your setup to a slktr-settings.json file.",
                            "Guarda tu configuración en un archivo slktr-settings.json.",
                        )),
                    ),
                )
                .child(
                    button_face(
                        p,
                        "settings-diagnostics-import-settings",
                        TextKey::DiagnosticsImportSettings.text(locale),
                    )
                    .on_press(|state: &mut State, tx: &mut Tx| state.import_portable_settings(tx))
                    .text_tooltip(
                        tr("Import settings", "Importar ajustes"),
                        Some(tr(
                            "Restore your setup from a slktr-settings.json file.",
                            "Restaura tu configuración desde un archivo slktr-settings.json.",
                        )),
                    ),
                ),
        )
}

fn log_row(p: &Palette, entry: &DiagnosticLogEntry) -> El {
    let color = match entry.level {
        LogLevel::Info => p.muted,
        LogLevel::Warn => p.amber,
        LogLevel::Error => p.red,
    };
    row()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(mono(entry.clock(), TYPE_META, 500.0, p.dim).shrink_by(0.0))
        .child(chip(p, entry.level.label(), color, 40.0))
        .child(
            label(entry.category.label(), TYPE_META, 500.0, p.muted)
                .w(40.0)
                .min_w(40.0)
                .shrink_by(0.0),
        )
        .child(
            label(&entry.message, TYPE_META, 500.0, p.ink)
                .wrap()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0),
        )
}

/// A small status badge with its text in the status colour.
fn chip(p: &Palette, caption: &str, color: Color, width: f32) -> El {
    el().w(width)
        .min_w(width)
        .h(15.0)
        .min_h(15.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, color.alpha(0.5))
        .child(label(caption, 9.0, 800.0, color))
}

fn recent_log(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    let entries = state.diagnostics_log.entries();
    let header = row()
        .w_full()
        .shrink_by(0.0)
        .items_center()
        .gap(6.0)
        .child(section_title(p, TextKey::DiagnosticsLogTitle.text(locale)).grow(1.0))
        .child(
            button_face(
                p,
                "settings-diagnostics-clear",
                TextKey::DiagnosticsClear.text(locale),
            )
            .on_press(|state: &mut State| state.diagnostics_log.clear())
            .text_tooltip(
                tr("Clear the log", "Vaciar el registro"),
                Some(tr("Remove every entry.", "Borra todas las entradas.")),
            ),
        );
    let well = if entries.is_empty() {
        card(p).child(note(p, TextKey::DiagnosticsLogEmpty.text(locale)))
    } else {
        col()
            .key("settings-diagnostics-log")
            .w_full()
            .h(LOG_H)
            .min_h(LOG_H)
            .shrink_by(0.0)
            .padding(6.0)
            .gap(4.0)
            .radius(HARDWARE_RADIUS)
            .fill(p.well)
            .border(1.0, p.line)
            .scroll(ScrollSpec::default())
            // Newest first, so the latest problem shows without scrolling.
            .children(entries.iter().rev().map(|entry| log_row(p, entry)))
    };
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(6.0)
        .child(header)
        .child(hairline(p))
        .child(well)
}

fn overview(state: &State, p: &Palette) -> El {
    let locale = state.settings.locale;
    pane()
        .child(telemetry(state, p))
        .child(actions(locale, p))
        .child(heading(p, TextKey::DiagnosticsPortable.text(locale)))
        .child(portable(locale, p))
        .child(recent_log(state, p))
}

// ── Assisted test: state ─────────────────────────────────────────────────────────────────────

/// How often a running measurement is looked at.
const TICK_EVERY: Duration = Duration::from_millis(250);
/// Which tests START runs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Selection {
    #[default]
    All,
    Category(Group),
    One(&'static str),
}

/// Everything the runner remembers. It outlives the popup, so a test keeps running while the
/// person uses the console.
#[derive(Default)]
pub(crate) struct AssistedTestUiState {
    selection: Selection,
    /// Holds the lock of the test folder, so it exists only while a test is open.
    engine: Option<Engine>,
    view: Option<View>,
    /// The store being opened and the safety copy being made, off the UI thread.
    opening: Option<mpsc::Receiver<Result<Store, Text>>>,
    /// Continue the saved session once the store is open, instead of starting the selection.
    resuming: bool,
    last_tick: Option<Instant>,
    note: TextEdit,
    message: Option<Text>,
    #[cfg(debug_assertions)]
    staged_once: bool,
}

// ── Assisted test: SLKTR as the suite sees it ────────────────────────────────────────────────

/// [`App`] on the UI thread: the same command handler IPC uses, without a connection.
struct InProcess<'a> {
    state: &'a mut State,
    /// Lets an audio change interrupt a playing deck. Only for putting things back on exit and
    /// launch; a test never does.
    force: bool,
}

fn app_error(error: RpcError) -> AppError {
    match error.code {
        REJECTED => AppError::Refused(error.message),
        METHOD_NOT_FOUND => AppError::TooOld,
        _ => AppError::Other(error.message),
    }
}

impl InProcess<'_> {
    fn call(&mut self, command: Command) -> Result<Reply, AppError> {
        let mut changed = false;
        self.state
            .ipc_command(command, &mut changed)
            .map_err(app_error)
    }
}

fn wrong_answer() -> AppError {
    AppError::Other("SLKTR gave an unexpected answer.".into())
}

macro_rules! ask {
    ($app:ident, $command:expr, $reply:pat => $value:expr) => {
        match $app.call($command)? {
            $reply => Ok($value),
            _ => Err(wrong_answer()),
        }
    };
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

impl App for InProcess<'_> {
    fn now_ms(&mut self) -> u64 {
        unix_ms()
    }

    fn status(&mut self) -> Result<AppStatusResult, AppError> {
        ask!(self, Command::AppStatus(NoParams {}), Reply::AppStatus(value) => *value)
    }

    fn isolator_mode(&mut self) -> Result<IsolatorMode, AppError> {
        ask!(self, Command::AppSettings(NoParams {}), Reply::AppSettings(value) => value.isolator_mode)
    }

    fn audio_devices(&mut self) -> Result<AudioDevicesResult, AppError> {
        let params = AudioDevicesParams { refresh: false };
        ask!(self, Command::AudioDevices(params), Reply::AudioDevices(value) => value)
    }

    fn dvs_status(&mut self) -> Result<DvsStatusResult, AppError> {
        ask!(self, Command::DvsStatus(NoParams {}), Reply::DvsStatus(value) => *value)
    }

    fn dvs_telemetry(&mut self, deck: DeckId) -> Result<DvsTelemetryResult, AppError> {
        let params = DvsTelemetryParams {
            deck,
            scope_points: 0,
        };
        ask!(self, Command::DvsTelemetry(params), Reply::DvsTelemetry(value) => *value)
    }

    fn midi_status(&mut self) -> Result<MidiStatusResult, AppError> {
        ask!(self, Command::MidiStatus(NoParams {}), Reply::MidiStatus(value) => *value)
    }

    fn midi_targets(&mut self) -> Result<MidiTargetsResult, AppError> {
        ask!(self, Command::MidiTargets(NoParams {}), Reply::MidiTargets(value) => value)
    }

    fn midi_monitor(&mut self, after: Option<u64>) -> Result<MidiMonitorResult, AppError> {
        let params = MidiMonitorParams { after };
        ask!(self, Command::MidiMonitor(params), Reply::MidiMonitor(value) => value)
    }

    fn set_isolator_mode(&mut self, mode: IsolatorMode) -> Result<(), AppError> {
        let params = AppSetParams {
            isolator_mode: Some(mode),
            ..AppSetParams::default()
        };
        self.call(Command::AppSet(params)).map(drop)
    }

    fn set_pickup(&mut self, on: bool) -> Result<(), AppError> {
        let params = MidiSetParams {
            soft_takeover: Some(on),
            ..MidiSetParams::default()
        };
        self.call(Command::MidiSet(params)).map(drop)
    }

    fn set_audio(&mut self, params: &AudioSetParams) -> Result<(), AppError> {
        let mut params = params.clone();
        params.force = self.force.then_some(true);
        self.call(Command::AudioSet(params)).map(drop)
    }

    fn reload_library(&mut self) -> Result<(), AppError> {
        self.state
            .reload_library_in_process()
            .map_err(AppError::Refused)
    }
}

// ── Assisted test: actions ───────────────────────────────────────────────────────────────────

fn runs_here(def: &TestDef) -> bool {
    match def.audience {
        Audience::Everyone => true,
        Audience::Windows => cfg!(windows),
        Audience::Mac => cfg!(target_os = "macos"),
        Audience::Linux => cfg!(target_os = "linux"),
        Audience::Developer => false,
    }
}

/// A batch leaves out tests for other systems. One chosen test always runs.
fn selected_ids(selection: Selection) -> Vec<String> {
    TESTS
        .iter()
        .filter(|def| match selection {
            Selection::All => runs_here(def),
            Selection::Category(group) => def.group == group && runs_here(def),
            Selection::One(id) => def.id == id,
        })
        .map(|def| def.id.to_owned())
        .collect()
}

const fn group_name(group: Group) -> TextKey {
    match group {
        Group::Audio => TextKey::AssistedGroupAudio,
        Group::Midi => TextKey::AssistedGroupMidi,
        Group::Vinyl => TextKey::AssistedGroupVinyl,
        Group::Library => TextKey::AssistedGroupLibrary,
        Group::Platform => TextKey::AssistedGroupPlatform,
    }
}

/// The ID, place and count of the interrupted test, read without taking the folder's lock.
fn saved_session() -> Option<(String, usize, usize)> {
    let text = std::fs::read_to_string(equipment_tests_dir().join("session.json")).ok()?;
    let session: serde_json::Value = serde_json::from_str(&text).ok()?;
    let tests = session.get("tests")?.as_array()?;
    let current = usize::try_from(session.get("current")?.as_u64()?).ok()?;
    let id = tests.get(current)?.as_str()?.to_owned();
    Some((id, current + 1, tests.len()))
}

/// The changes a test still has to put back, read without taking the folder's lock.
fn saved_changes() -> Vec<UndoEntry> {
    std::fs::read_to_string(equipment_tests_dir().join("undo.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Puts back what a test changed. Returns a sentence about anything that stayed changed.
/// `overwrite` also replaces values changed since the test; `force` interrupts a playing deck.
fn restore_changes(
    state: &mut State,
    engine: &mut Engine,
    overwrite: bool,
    force: bool,
) -> Option<Text> {
    let pending = UndoList::new(engine.store()).pending().unwrap_or_default();
    if pending.is_empty() {
        return None;
    }
    let restored =
        UndoList::new(engine.store()).restore(&mut InProcess { state, force }, overwrite);
    let left = UndoList::new(engine.store()).pending().unwrap_or_default();
    if left.len() < pending.len()
        && let Err(error) = engine.restart_if_changed()
    {
        return Some(reason(&error));
    }
    if !left.is_empty() {
        let mut list = Text::default();
        for entry in &left {
            if !list.is_empty() {
                list.push("; ");
            }
            list.push(reason(&entry.describe()));
        }
        return Some(say!(TextKey::AssistedStillChanged, list));
    }
    restored.err().map(|error| reason(&error))
}

fn write_report(engine: &Engine) -> Result<(), Text> {
    let results = engine.store().results().map_err(|error| reason(&error))?;
    let Some(gear) = results.last().map(|result| result.gear.clone()) else {
        return Ok(());
    };
    let report = build_report(&results, &gear, unix_ms());
    std::fs::write(
        engine.store().dir().join(&report.file_name),
        report.text.as_bytes(),
    )
    .map_err(|error| say!(TextKey::AssistedReportFailed, reason(&error)))
}

impl State {
    /// Opens the test folder and makes the safety copy off the UI thread.
    fn open_assisted_test(&mut self, resume: bool) {
        let assisted = &mut self.settings_ui.assisted;
        if assisted.opening.is_some() || assisted.engine.is_some() {
            return;
        }
        let (send, receive) = mpsc::channel();
        let config = config_dir();
        let dir = equipment_tests_dir();
        let spawned = std::thread::Builder::new()
            .name("assisted-test-open".into())
            .spawn(move || {
                let opened =
                    Store::open(&dir)
                        .map_err(|error| reason(&error))
                        .and_then(|store| {
                            if !resume {
                                let library = slktr_core::db::LibraryDb::default_path();
                                store.safety_copy(&config, &library, unix_ms()).map_err(
                                    |error| say!(TextKey::AssistedCopyFailed, reason(&error)),
                                )?;
                            }
                            Ok(store)
                        });
                let _ = send.send(opened);
            });
        match spawned {
            Ok(_) => {
                assisted.opening = Some(receive);
                assisted.resuming = resume;
                assisted.message = None;
            }
            Err(error) => {
                assisted.message = Some(say!(TextKey::AssistedStartFailed, reason(&error)))
            }
        }
    }

    fn assisted_test_opened(&mut self, store: Store) -> Result<(), Text> {
        let mut engine = Engine::open(store).map_err(|error| reason(&error))?;
        // Changes left by a test that was cut off are put back first.
        self.settings_ui.assisted.message = restore_changes(self, &mut engine, false, false);
        if !self.settings_ui.assisted.resuming {
            let told = engine
                .store()
                .results()
                .map_err(|error| reason(&error))?
                .last()
                .map(|result| told_before(&result.gear))
                .unwrap_or_default();
            let mut app = InProcess {
                state: self,
                force: false,
            };
            let found = readiness(&mut app, &told).map_err(|error| reason(&error))?;
            let ids = selected_ids(self.settings_ui.assisted.selection);
            engine
                .start(&ids, found.found.gear)
                .map_err(|error| reason(&error))?;
        }
        let assisted = &mut self.settings_ui.assisted;
        assisted.view = engine.view();
        if assisted.view.is_none() {
            return Err(TextKey::AssistedNothingToResume.into());
        }
        assisted.engine = Some(engine);
        assisted.note = TextEdit::default();
        Ok(())
    }

    fn assisted_input(&mut self, input: Input) {
        let Some(mut engine) = self.settings_ui.assisted.engine.take() else {
            return;
        };
        let mut app = InProcess {
            state: self,
            force: false,
        };
        let answer = engine.input(&mut app, input, AnsweredBy::Person);
        match answer {
            Ok(view) => {
                let finished = matches!(view.phase, Phase::AllDone);
                let assisted = &mut self.settings_ui.assisted;
                assisted.message = None;
                if !matches!(view.phase, Phase::Note) {
                    assisted.note = TextEdit::default();
                }
                assisted.view = Some(view);
                REPORT.with_borrow_mut(|cache| *cache = None);
                if finished {
                    let left = restore_changes(self, &mut engine, false, false);
                    let report = write_report(&engine).err();
                    let ended = engine.end().err().map(|error| reason(&error));
                    let assisted = &mut self.settings_ui.assisted;
                    assisted.message = left.or(report).or(ended);
                    assisted.view = None;
                    self.status = TextKey::AssistedFinished.into();
                    return;
                }
            }
            Err(error) => self.settings_ui.assisted.message = Some(reason(&error)),
        }
        self.settings_ui.assisted.engine = Some(engine);
    }

    /// Puts changes back, keeps the place and releases the test folder.
    pub(crate) fn stop_assisted_test(&mut self) {
        self.close_assisted_test(false);
    }

    /// For `main.rs`, on exit once audio has stopped and on launch: stops a running test and puts
    /// back every change still on the undo list, also while a deck plays. Values the DJ changed
    /// since stay as they are.
    pub(crate) fn restore_assisted_test_changes(&mut self) {
        if self.settings_ui.assisted.engine.is_some() {
            self.close_assisted_test(true);
        } else {
            self.restore_saved_changes(false, true);
        }
    }

    fn close_assisted_test(&mut self, force: bool) {
        let Some(mut engine) = self.settings_ui.assisted.engine.take() else {
            return;
        };
        let left = restore_changes(self, &mut engine, false, force);
        let report = write_report(&engine).err();
        let assisted = &mut self.settings_ui.assisted;
        assisted.view = None;
        assisted.message = left.or(report);
        REPORT.with_borrow_mut(|cache| *cache = None);
        self.status = TextKey::AssistedStopped.into();
    }

    /// Puts back changes left by a test that is no longer open.
    fn restore_saved_changes(&mut self, overwrite: bool, force: bool) {
        if saved_changes().is_empty() {
            return;
        }
        let message = match Store::open(&equipment_tests_dir()).and_then(Engine::open) {
            Ok(mut engine) => restore_changes(self, &mut engine, overwrite, force),
            Err(error) => Some(reason(&error)),
        };
        if let Some(message) = &message {
            self.status = say!(TextKey::AssistedStatus, message);
        }
        self.settings_ui.assisted.message = message;
    }

    /// Drops the undo list, so what the DJ has now stays.
    fn keep_current_settings(&mut self) {
        let forgotten =
            Store::open(&equipment_tests_dir()).and_then(|store| UndoList::new(&store).forget());
        self.settings_ui.assisted.message = forgotten.err().map(|error| reason(&error));
    }

    /// Drives the running test. Returns true when the view must be rebuilt.
    pub(crate) fn poll_assisted_test(&mut self) -> bool {
        if let Some(receive) = &self.settings_ui.assisted.opening {
            let opened = match receive.try_recv() {
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Err(TextKey::AssistedFolderFailed.into()),
                Ok(opened) => opened,
            };
            self.settings_ui.assisted.opening = None;
            if let Err(error) = opened.and_then(|store| self.assisted_test_opened(store)) {
                self.status = say!(TextKey::AssistedStatus, &error);
                self.settings_ui.assisted.message = Some(error);
            }
            return true;
        }
        let assisted = &mut self.settings_ui.assisted;
        let measuring = assisted
            .view
            .as_ref()
            .is_some_and(|view| matches!(view.phase, Phase::Measuring { .. }));
        if !measuring
            || assisted
                .last_tick
                .is_some_and(|at| at.elapsed() < TICK_EVERY)
        {
            return false;
        }
        let Some(mut engine) = assisted.engine.take() else {
            return false;
        };
        assisted.last_tick = Some(Instant::now());
        let ticked = engine.tick(&mut InProcess {
            state: self,
            force: false,
        });
        match ticked {
            Ok(view) => {
                let assisted = &mut self.settings_ui.assisted;
                assisted.engine = Some(engine);
                if assisted.view.as_ref() == Some(&view) {
                    return false;
                }
                // With Settings closed, the footer says what to do next.
                let moved = assisted.view.as_ref().is_none_or(|old| {
                    old.step != view.step || old.test_id != view.test_id || old.phase != view.phase
                });
                let waiting = matches!(view.phase, Phase::Measuring { .. });
                let line = if waiting {
                    say!(
                        TextKey::AssistedStepStatus,
                        &view.test_id,
                        view.step.to_string(),
                        step_of(&view)
                            .map_or_else(|| view.text.as_str().into(), |step| shown(step.text))
                    )
                } else {
                    say!(TextKey::AssistedAnswerStatus, &view.test_id)
                };
                assisted.view = Some(view);
                if moved && !self.settings_open() {
                    self.status = line;
                }
                true
            }
            Err(error) => {
                let left = restore_changes(self, &mut engine, false, false);
                let assisted = &mut self.settings_ui.assisted;
                let mut message = reason(&error);
                if let Some(left) = left {
                    message.push(" ");
                    message.push(left);
                }
                assisted.message = Some(message);
                assisted.view = None;
                true
            }
        }
    }

    /// `SLKTR_STAGE_ASSISTED_TEST` shows a running step for a screenshot. The variable can name a
    /// test ID; otherwise the first test is shown. No safety copy and no changes are made.
    #[cfg(debug_assertions)]
    pub(crate) fn stage_active_assisted_test(&mut self) {
        if std::mem::replace(&mut self.settings_ui.assisted.staged_once, true) {
            return;
        }
        let wanted = std::env::var("SLKTR_STAGE_ASSISTED_TEST").unwrap_or_default();
        let id = catalog::find(wanted.trim()).map_or("A1", |def| def.id);
        let staged = Store::open(&equipment_tests_dir())
            .and_then(Engine::open)
            .and_then(|mut engine| {
                if engine.session().is_none() {
                    engine.start(&[id.to_owned()], slktr_hwtest::Gear::default())?;
                }
                Ok(engine)
            });
        let assisted = &mut self.settings_ui.assisted;
        match staged {
            Ok(engine) => {
                assisted.view = engine.view();
                assisted.engine = Some(engine);
            }
            Err(error) => assisted.message = Some(reason(&error)),
        }
    }
}

// ── Assisted test: view ──────────────────────────────────────────────────────────────────────

fn outcome_color(p: &Palette, outcome: TestOutcome) -> Color {
    match outcome {
        TestOutcome::Passed => p.status_ok,
        TestOutcome::Failed => p.red,
        TestOutcome::NotSure => p.amber,
        TestOutcome::NotTested => p.muted,
    }
}

const fn outcome_label(outcome: TestOutcome) -> TextKey {
    match outcome {
        TestOutcome::Passed => TextKey::AssistedOutcomePassed,
        TestOutcome::Failed => TextKey::AssistedOutcomeFailed,
        TestOutcome::NotSure => TextKey::AssistedOutcomeNotSure,
        TestOutcome::NotTested => TextKey::AssistedOutcomeNotTested,
    }
}

fn shown_outcome(outcome: Outcome) -> TestOutcome {
    match outcome {
        Outcome::Passed => TestOutcome::Passed,
        Outcome::Failed => TestOutcome::Failed,
        Outcome::NotSure => TestOutcome::NotSure,
        Outcome::NotTested => TestOutcome::NotTested,
    }
}

fn text_line(copy: &str, color: Color) -> El {
    label(copy, TYPE_BUTTON_SMALL, 500.0, color)
        .wrap()
        .w_full()
        .shrink_by(0.0)
}

fn warning(locale: Locale, p: &Palette) -> El {
    card(p).border(1.0, p.amber).child(text_line(
        TextKey::AssistedSpeakerWarning.text(locale),
        p.amber,
    ))
}

fn action_button(p: &Palette, key: String, caption: &str) -> El {
    el().key(key)
        .role("button")
        .label(caption)
        .focusable(true)
        .press_on_return()
        .h(24.0)
        .min_h(24.0)
        .px(8.0)
        .shrink_by(0.0)
        .center()
        .radius(HARDWARE_RADIUS)
        .fill(p.panel_hi)
        .border(1.0, p.line)
        .hover_fill(p.control_hover)
        .hover_border(p.control_hover_line)
        .cursor(Cursor::Pointer)
        .child(label(caption, TYPE_META, 700.0, p.ink))
}

fn button_row(buttons: Vec<El>) -> El {
    row()
        .w_full()
        .shrink_by(0.0)
        .flex_wrap()
        .gap(5.0)
        .children(buttons)
}

fn input_button(p: &Palette, index: usize, caption: &str, input: Input) -> El {
    action_button(p, format!("assisted-input-{index}"), caption)
        .on_press(move |state: &mut State| state.assisted_input(input.clone()))
}

/// The buttons the current phase accepts, in words a person expects.
fn choice_buttons(locale: Locale, p: &Palette, view: &View, note: &TextEdit) -> Vec<El> {
    // Which answer passes an eye or ear question.
    let good = step_of(view).and_then(|step| match step.kind {
        StepKind::Ask { good, .. } => Some(good),
        _ => None,
    });
    let mut buttons: Vec<El> = view
        .choices
        .iter()
        .enumerate()
        .map(|(index, choice)| {
            let caption = match (&view.phase, &choice.input) {
                (Phase::Ask { .. }, Input::Yes) if good == Some(YesNo::Yes) => {
                    TextKey::AssistedPassYes.text(locale)
                }
                (Phase::Ask { .. }, Input::Yes) => TextKey::AssistedFailYes.text(locale),
                (Phase::Ask { .. }, Input::No) if good == Some(YesNo::No) => {
                    TextKey::AssistedPassNo.text(locale)
                }
                (Phase::Ask { .. }, Input::No) => TextKey::AssistedFailNo.text(locale),
                (Phase::Consent, Input::Yes) => TextKey::AssistedYesChange.text(locale),
                (Phase::Consent, Input::No) => TextKey::AssistedSkip.text(locale),
                (Phase::Do, Input::Next) => TextKey::AssistedDone.text(locale),
                (_, Input::NotSure) => TextKey::AssistedNotSure.text(locale),
                (_, Input::Again) => TextKey::AssistedRetry.text(locale),
                (_, Input::Back) => TextKey::AssistedBack.text(locale),
                (_, Input::Skip) => TextKey::AssistedSkip.text(locale),
                (_, Input::StopWaiting) => TextKey::AssistedStopWaiting.text(locale),
                (Phase::StepFailed { .. }, Input::Next) => {
                    TextKey::AssistedFailContinue.text(locale)
                }
                (Phase::StepUnclear { .. }, Input::Next) => {
                    TextKey::AssistedUnclearContinue.text(locale)
                }
                (Phase::Note, _) => TextKey::AssistedSkipNote.text(locale),
                (Phase::TestDone { .. }, Input::Next) if view.number < view.of => {
                    TextKey::AssistedNextTest.text(locale)
                }
                (Phase::TestDone { .. }, Input::Next) => TextKey::AssistedFinish.text(locale),
                _ => choice.label,
            };
            input_button(p, index, caption, choice.input.clone())
        })
        .collect();
    if matches!(view.phase, Phase::Note) && !note.text.trim().is_empty() {
        let text = note.text.clone();
        buttons.insert(
            0,
            input_button(
                p,
                view.choices.len(),
                TextKey::AssistedSaveNote.text(locale),
                Input::Note(text),
            ),
        );
    }
    buttons
}

fn note_field(locale: Locale, p: &Palette, note: &TextEdit) -> El {
    let style = TextStyle::new(TYPE_BUTTON_SMALL, 500.0);
    row()
        .w_full()
        .h(28.0)
        .min_h(28.0)
        .shrink_by(0.0)
        .px(4.0)
        .items_center()
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            text_input(note, style)
                .key("assisted-note")
                .label(TextKey::AssistedReportNote.text(locale))
                .single_line()
                .placeholder(TextKey::AssistedReportNoteHint.text(locale), p.dim)
                .color(p.ink)
                .caret_color(p.deck_a)
                .selection_color(p.deck_a.alpha(0.30))
                .grow(1.0)
                .min_w(0.0)
                .h(22.0)
                .px(2.0)
                .py(4.0)
                .fill(Color::TRANSPARENT)
                .on_edit(|state: &mut State| &mut state.settings_ui.assisted.note),
        )
}

fn progress_bar(p: &Palette, done: usize, total: usize) -> El {
    let done = done.min(total);
    row()
        .w_full()
        .h(6.0)
        .min_h(6.0)
        .shrink_by(0.0)
        .radius(HARDWARE_RADIUS)
        .fill(p.well)
        .child(el().h(6.0).w(0.0).grow(done as f32).fill(p.green))
        .child(el().h(6.0).w(0.0).grow((total - done) as f32))
}

/// The step that `view` shows, with its text in every language.
fn step_of(view: &View) -> Option<&'static Step> {
    catalog::find(&view.test_id)?
        .steps
        .get(view.step.saturating_sub(1))
}

fn shown(line: Line) -> Text {
    tr(line.en, line.es)
}

fn bullet_list<'a>(p: &Palette, items: impl IntoIterator<Item = &'a str>) -> El {
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(3.0)
        .children(items.into_iter().map(|item| note(p, &format!("- {item}"))))
}

fn runner(locale: Locale, p: &Palette, view: &View, assisted: &AssistedTestUiState) -> El {
    let (Some(def), Some(shown_step)) = (catalog::find(&view.test_id), step_of(view)) else {
        return col();
    };
    let help = || bullet_list(p, shown_step.help.iter().map(|line| line.get(locale)));
    // Finished tests plus the share of this one.
    let finished = usize::from(matches!(view.phase, Phase::TestDone { .. }));
    let done = (view.number - 1) * view.steps + (view.step - 1) + finished;
    let mut step = card(p)
        .gap(8.0)
        .child(text_line(shown_step.text.get(locale), p.ink))
        .children(
            view.hint
                .as_deref()
                .map(|hint| note(p, reason(hint).get(locale))),
        )
        .child(note(
            p,
            &TextKey::AssistedExpected.with(locale, &[shown_step.expected.get(locale)]),
        ));
    step = match &view.phase {
        Phase::Ask { .. } => match shown_step.kind {
            StepKind::Ask { question, .. } => step.child(text_line(question.get(locale), p.amber)),
            _ => step,
        },
        Phase::Consent => step.child(text_line(TextKey::AssistedConsent.text(locale), p.amber)),
        Phase::Measuring {
            message,
            seconds_left,
        } => {
            let message = reason(message);
            let message = match seconds_left {
                Some(seconds) => say!(TextKey::AssistedSecondsLeft, message, seconds.to_string()),
                None => message,
            };
            step.child(text_line(message.get(locale), p.status_ok))
        }
        Phase::StepFailed { reason: why, .. } => step
            .child(text_line(reason(why).get(locale), p.red))
            .child(help()),
        Phase::StepUnclear { reason: why, .. } => step
            .child(text_line(reason(why).get(locale), p.amber))
            .child(help()),
        Phase::Note => step.child(note_field(locale, p, &assisted.note)),
        Phase::TestDone { result } => {
            let outcome = shown_outcome(result.outcome);
            step.child(chip(
                p,
                outcome_label(outcome).text(locale),
                outcome_color(p, outcome),
                80.0,
            ))
        }
        Phase::Do | Phase::AllDone => step,
    };
    let mut console = vec![
        action_button(
            p,
            "assisted-console".into(),
            TextKey::AssistedGoToConsole.text(locale),
        )
        .on_press(|state: &mut State| state.close_settings())
        .text_tooltip(
            TextKey::AssistedGoToConsole,
            Some(tr(
                "Close Settings to use the decks. The test keeps running; open Diagnostics to \
                     go on.",
                "Cierra los ajustes para usar los platos. La prueba sigue; abre Diagnóstico \
                     para continuar.",
            )),
        ),
    ];
    console.push(
        action_button(
            p,
            "assisted-stop".into(),
            TextKey::AssistedStopResume.text(locale),
        )
        .on_press(|state: &mut State| state.stop_assisted_test())
        .text_tooltip(
            tr("Stop and resume later", "Parar y seguir más tarde"),
            Some(tr(
                "Put changes back and keep your place.",
                "Deshace los cambios y guarda por dónde vas.",
            )),
        ),
    );
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(8.0)
        .child(note(
            p,
            &TextKey::AssistedPlace.with(
                locale,
                &[
                    &view.number.to_string(),
                    &view.of.to_string(),
                    group_name(def.group).text(locale),
                    &format!("{}  {}", def.id, def.title.get(locale)),
                    &view.step.to_string(),
                    &view.steps.to_string(),
                ],
            ),
        ))
        .child(progress_bar(p, done, view.of * view.steps))
        .child(step)
        .child(button_row(choice_buttons(locale, p, view, &assisted.note)))
        .child(hairline(p))
        .child(button_row(console))
        .children((!view.findings.is_empty()).then(|| {
            let findings: Vec<_> = view.findings.iter().map(reason).collect();
            bullet_list(p, findings.iter().map(|line| line.get(locale)))
        }))
}

fn selection_chip(p: &Palette, key: &'static str, caption: &str, to: Selection, on: bool) -> El {
    popover_segmented_button(p, key, caption, on, p.green, move |state: &mut State| {
        state.settings_ui.assisted.selection = to;
    })
}

fn test_row(
    locale: Locale,
    p: &Palette,
    def: &'static TestDef,
    chosen: bool,
    result: Option<&AssistedTestCase>,
) -> El {
    let title = def.title.get(locale);
    let (caption, color) = result.map_or((TextKey::AssistedNotRun.text(locale), p.dim), |case| {
        (
            outcome_label(case.outcome).text(locale),
            outcome_color(p, case.outcome),
        )
    });
    let detail = match result {
        Some(case) if !case.finding.is_empty() => {
            format!("{title}: {}", reason(&case.finding).get(locale))
        }
        Some(case) => format!("{} ({} UTC)", title, case.finished),
        None if !runs_here(def) => TextKey::AssistedOtherSystem.with(locale, &[title]),
        None => title.to_owned(),
    };
    let mut line = row()
        .key(format!("assisted-test-{}", def.id))
        .role("button")
        .label(title)
        .focusable(true)
        .press_on_return()
        .w_full()
        .min_h(22.0)
        .shrink_by(0.0)
        .items_center()
        .gap(7.0)
        .px(4.0)
        .radius(HARDWARE_RADIUS)
        .hover_fill(p.control_hover)
        .cursor(Cursor::Pointer)
        .on_press(move |state: &mut State| {
            state.settings_ui.assisted.selection = Selection::One(def.id);
        })
        .child(chip(p, caption, color, 66.0))
        .child(
            label(def.id, TYPE_BUTTON_SMALL, 800.0, p.ink)
                .w(26.0)
                .min_w(26.0)
                .shrink_by(0.0),
        )
        .child(
            label(
                &detail,
                TYPE_META,
                500.0,
                if chosen { p.ink } else { p.muted },
            )
            .wrap()
            .grow(1.0)
            .w(0.0)
            .min_w(0.0),
        );
    if chosen {
        line = line.fill(p.panel_hi);
    }
    line
}

fn summary(locale: Locale, p: &Palette, report: &AssistedTestReport) -> El {
    let not_sure = report
        .cases
        .iter()
        .filter(|case| case.outcome == TestOutcome::NotSure)
        .count();
    let count_color = |count: usize, color: Color| if count == 0 { p.ink } else { color };
    card(p)
        .child(note(
            p,
            &TextKey::AssistedLatest.with(locale, &[&report.finished]),
        ))
        .child(
            row()
                .w_full()
                .shrink_by(0.0)
                .gap(10.0)
                .child(metric(
                    p,
                    TextKey::AssistedPassed.text(locale),
                    report.passed.to_string(),
                    p.status_ok,
                ))
                .child(metric(
                    p,
                    TextKey::AssistedFailed.text(locale),
                    report.failed.to_string(),
                    count_color(report.failed, p.red),
                ))
                .child(metric(
                    p,
                    TextKey::AssistedUnsure.text(locale),
                    not_sure.to_string(),
                    count_color(not_sure, p.amber),
                ))
                .child(metric(
                    p,
                    TextKey::AssistedSkipped.text(locale),
                    report.skipped.saturating_sub(not_sure).to_string(),
                    p.ink,
                )),
        )
}

/// Changes an earlier test could not put back, with the two ways to settle them.
fn leftovers(locale: Locale, p: &Palette, entries: &[UndoEntry]) -> El {
    let list: Vec<Text> = entries
        .iter()
        .map(|entry| reason(&entry.describe()))
        .collect();
    card(p)
        .border(1.0, p.amber)
        .child(text_line(TextKey::AssistedLeftovers.text(locale), p.amber))
        .child(bullet_list(p, list.iter().map(|line| line.get(locale))))
        .child(button_row(vec![
            action_button(
                p,
                "assisted-restore".into(),
                TextKey::AssistedRestore.text(locale),
            )
            .on_press(|state: &mut State| state.restore_saved_changes(true, false))
            .text_tooltip(
                TextKey::AssistedRestore,
                Some(tr(
                    "Put back the settings from before the test.",
                    "Recupera los ajustes de antes de la prueba.",
                )),
            ),
            action_button(
                p,
                "assisted-keep".into(),
                TextKey::AssistedKeepMine.text(locale),
            )
            .on_press(|state: &mut State| state.keep_current_settings())
            .text_tooltip(
                TextKey::AssistedKeepMine,
                Some(tr(
                    "Keep your settings as they are now and forget these.",
                    "Mantiene tus ajustes actuales y olvida estos.",
                )),
            ),
        ]))
}

fn chooser(locale: Locale, p: &Palette, assisted: &AssistedTestUiState) -> El {
    let report = latest_report();
    let cases: BTreeMap<&str, &AssistedTestCase> = report
        .iter()
        .flat_map(|report| report.cases.iter())
        .map(|case| (case.id.as_str(), case))
        .collect();
    let selection = assisted.selection;
    let chips = [
        ("assisted-all", TextKey::AssistedGroupAll, Selection::All),
        (
            "assisted-audio",
            group_name(Group::Audio),
            Selection::Category(Group::Audio),
        ),
        (
            "assisted-midi",
            group_name(Group::Midi),
            Selection::Category(Group::Midi),
        ),
        (
            "assisted-vinyl",
            group_name(Group::Vinyl),
            Selection::Category(Group::Vinyl),
        ),
        (
            "assisted-library",
            group_name(Group::Library),
            Selection::Category(Group::Library),
        ),
        (
            "assisted-platform",
            group_name(Group::Platform),
            Selection::Category(Group::Platform),
        ),
    ]
    .map(|(key, caption, to)| selection_chip(p, key, caption.text(locale), to, selection == to));
    let ids = selected_ids(selection);
    let minutes: u32 = ids
        .iter()
        .filter_map(|id| catalog::find(id))
        .map(|def| u32::from(def.minutes))
        .sum();
    let count = match ids.len() {
        1 => TextKey::AssistedOneTest.text(locale).to_owned(),
        n => TextKey::AssistedManyTests.with(locale, &[&n.to_string()]),
    };
    let mut buttons = Vec::new();
    if assisted.opening.is_some() {
        buttons.push(note(p, TextKey::AssistedBackupProgress.text(locale)));
    } else {
        if !ids.is_empty() {
            buttons.push(
                action_button(
                    p,
                    "assisted-start".into(),
                    TextKey::AssistedStart.text(locale),
                )
                .on_press(|state: &mut State| state.open_assisted_test(false))
                .text_tooltip(
                    TextKey::AssistedStart,
                    Some(tr(
                        "Save a safety copy, then run the chosen tests.",
                        "Guarda una copia de seguridad y ejecuta las pruebas elegidas.",
                    )),
                ),
            );
        }
        if let Some((id, number, of)) = saved_session() {
            buttons.push(
                action_button(
                    p,
                    "assisted-resume".into(),
                    &TextKey::AssistedResume
                        .with(locale, &[&id, &number.to_string(), &of.to_string()]),
                )
                .on_press(|state: &mut State| state.open_assisted_test(true))
                .text_tooltip(
                    tr("Resume", "Continuar"),
                    Some(tr(
                        "Continue the interrupted test run.",
                        "Sigue la serie de pruebas interrumpida.",
                    )),
                ),
            );
        }
    }
    buttons.push(
        action_button(
            p,
            "settings-diagnostics-reports".into(),
            TextKey::AssistedReportsFolder.text(locale),
        )
        .on_press(|state: &mut State| state.open_equipment_reports_folder())
        .text_tooltip(
            tr(
                TextKey::AssistedReportsFolder.text(locale),
                "Abrir la carpeta de informes",
            ),
            Some(tr(
                "Show the saved test results and reports.",
                "Muestra los resultados e informes guardados.",
            )),
        ),
    );
    buttons.push(
        action_button(
            p,
            "settings-diagnostics-refresh".into(),
            TextKey::AssistedRefresh.text(locale),
        )
        .on_press(|state: &mut State| {
            REPORT.with_borrow_mut(|cache| *cache = None);
            state.status = TextKey::AssistedRefreshed.into();
        })
        .text_tooltip(
            TextKey::AssistedRefresh,
            Some(tr(
                "Read the test results again.",
                "Vuelve a leer los resultados de las pruebas.",
            )),
        ),
    );
    col()
        .w_full()
        .shrink_by(0.0)
        .gap(8.0)
        .children(
            report
                .as_ref()
                .map(|report| summary(locale, p, report).key("assisted-summary")),
        )
        .children(
            Some(saved_changes())
                .filter(|entries| !entries.is_empty() && assisted.opening.is_none())
                .map(|entries| leftovers(locale, p, &entries).key("assisted-leftovers")),
        )
        .child(
            row()
                .key("assisted-selection")
                .w_full()
                .shrink_by(0.0)
                .flex_wrap()
                .gap(4.0)
                .children(chips),
        )
        .child(
            note(
                p,
                &TextKey::AssistedChosen.with(locale, &[&count, &minutes.to_string()]),
            )
            .key("assisted-count"),
        )
        .child(button_row(buttons).key("assisted-actions"))
        .child(heading(p, TextKey::DiagnosticsTests.text(locale)).key("assisted-heading"))
        .child(
            col()
                .key("assisted-tests")
                .w_full()
                .shrink_by(0.0)
                .gap(3.0)
                .children(TESTS.iter().map(|def| {
                    let chosen = ids.iter().any(|id| id == def.id);
                    test_row(locale, p, def, chosen, cases.get(def.id).copied())
                })),
        )
}

fn assisted_page(state: &State, p: &Palette) -> El {
    let assisted = &state.settings_ui.assisted;
    let locale = state.settings.locale;
    let body = match &assisted.view {
        Some(view) if !matches!(view.phase, Phase::AllDone) => {
            runner(state.settings.locale, p, view, assisted).key("assisted-runner")
        }
        _ => chooser(state.settings.locale, p, assisted).key("assisted-chooser"),
    };
    let page = pane()
        .child(warning(locale, p).key("assisted-warning"))
        .children(assisted.message.as_ref().map(|message| {
            card(p)
                .key("assisted-message")
                .child(text_line(message.get(locale), p.amber))
        }))
        .child(body);
    #[cfg(debug_assertions)]
    if std::env::var_os("SLKTR_STAGE_ASSISTED_TEST").is_some() {
        return page
            .key("assisted-staged")
            .on_mount(|state: &mut State, _: &mut Tx| state.stage_active_assisted_test());
    }
    page
}

// ── Tab ──────────────────────────────────────────────────────────────────────────────────────

pub(super) fn view(state: &State, p: &Palette) -> El {
    let current = state.settings_ui.diagnostics_page;
    let pages = [
        (
            DiagnosticsPage::Overview,
            TextKey::DiagnosticsOverview,
            "settings-diagnostics-overview",
        ),
        (
            DiagnosticsPage::AssistedTest,
            TextKey::DiagnosticsAssisted,
            "settings-diagnostics-assisted",
        ),
    ]
    .map(|(page, caption, key)| {
        popover_segmented_button(
            p,
            key,
            caption.text(state.settings.locale),
            current == page,
            p.green,
            move |state: &mut State| state.settings_ui.diagnostics_page = page,
        )
    });
    pane()
        .child(row().w_full().gap(4.0).children(pages))
        .child(match current {
            DiagnosticsPage::Overview => overview(state, p),
            DiagnosticsPage::AssistedTest => assisted_page(state, p),
        })
}
