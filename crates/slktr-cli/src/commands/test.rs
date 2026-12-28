//! `test`: guided equipment tests, the list, the report and the scripted steps.

use super::Context;
use crate::cli::{
    TestAnswerArg, TestAnswerArgs, TestArgs, TestCommand, TestFromArg, TestSelectArgs,
};
use crate::error::{CliError, CliResult, EXIT_ERROR, EXIT_NOT_RUNNING};
use crate::output::Render;
use serde::Serialize;
use slktr_core::db::LibraryDb;
use slktr_hwtest::{
    AnsweredBy, App, AppError, Audience, Choice, Engine, Gear, Group, Input, IpcApp, Need, Outcome,
    Phase, Readiness, Restored, ResultRecord, Store, TestDef, UndoEntry, UndoList, View,
    build_report, busy, catalog, default_dir, readiness, told_before,
};
use slktr_ipc::IpcError;
use slktr_ipc::protocol::{IsolatorMode, RpcError};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) const NOT_OPEN: &str =
    "SLKTR is not open. Start SLKTR, wait until you see the decks, then run this again.";
pub(crate) const TOO_OLD: &str =
    "This test needs SLKTR 0.2.2 or newer. Update SLKTR, then run this again.";
const WIDTH: usize = 78;
const MEASURE_TICK: Duration = Duration::from_millis(250);
const MEASURE_REFRESH_MS: u64 = 15_000;
const HELP_TEXT: &str = "Type the letter or the whole word shown, then press Enter. \
Type h for help. Type q to stop.";

// ── Entry points ──────────────────────────────────────────────────────────────────────────

pub fn test(ctx: &Context, args: &TestArgs) -> CliResult {
    match &args.command {
        None => guided(ctx, GuideMode::Menu),
        Some(TestCommand::Run(select)) => guided(ctx, GuideMode::Run(select.clone())),
        Some(TestCommand::List { markdown }) => list(ctx, *markdown),
        Some(TestCommand::Report { save }) => report(ctx, save.as_deref()),
        Some(TestCommand::Restore) => restore_command(ctx),
        Some(TestCommand::Start(select)) => script_start(ctx, select),
        Some(TestCommand::View) => script_view(ctx),
        Some(TestCommand::Answer(args)) => script_answer(ctx, args),
        Some(TestCommand::Wait { seconds }) => script_wait(ctx, *seconds),
    }
}

fn reject_guided_json(ctx: &Context) -> CliResult {
    if ctx.global.json {
        return Err(CliError::Usage(
            "the guided test does not support --json; use `slktr-cli test start` for scripts and \
             assistants"
                .into(),
        ));
    }
    Ok(())
}

fn guided_target(ctx: &Context) -> CliResult<slktr_ipc::IpcTarget> {
    ctx.target
        .clone()
        .map_err(|problem| CliError::Usage(problem.clone()))
}

#[derive(Clone)]
struct GuidePaths {
    config_dir: PathBuf,
    library: PathBuf,
}

fn guide_paths(ctx: &Context) -> GuidePaths {
    GuidePaths {
        config_dir: slktr_core::preset::config_dir(),
        library: ctx
            .global
            .db
            .clone()
            .unwrap_or_else(LibraryDb::default_path),
    }
}

enum GuideMode {
    Menu,
    Run(TestSelectArgs),
}

fn guided(ctx: &Context, mode: GuideMode) -> CliResult {
    reject_guided_json(ctx)?;
    let target = guided_target(ctx)?;
    let mut app = IpcApp::new(target);
    let mut console = RealConsole::new()
        .map_err(|error| CliError::Failed(format!("cannot read the terminal: {error}")))?;
    let paths = guide_paths(ctx);
    match run_guided(&mut console, &mut app, &default_dir(), mode, &paths) {
        Ok(()) | Err(GuidedError::Quit) => Ok(()),
        Err(error) => Err(guided_error(error)),
    }
}

fn guided_error(error: GuidedError) -> CliError {
    match error {
        GuidedError::Quit => CliError::Failed("stopped".into()),
        GuidedError::NotOpen => CliError::Friendly {
            message: NOT_OPEN.into(),
            exit_code: EXIT_NOT_RUNNING,
        },
        GuidedError::TooOld => CliError::Friendly {
            message: TOO_OLD.into(),
            exit_code: EXIT_ERROR,
        },
        GuidedError::Usage(message) => CliError::Usage(message),
        GuidedError::Failed(message) => CliError::Failed(message),
    }
}

fn map_app_cli(error: AppError) -> CliError {
    match error {
        AppError::NotRunning => CliError::Ipc(IpcError::NotRunning),
        AppError::Refused(message) => CliError::Ipc(IpcError::Rpc(RpcError::rejected(message))),
        AppError::TooOld => CliError::Failed(TOO_OLD.into()),
        AppError::Other(message) => CliError::Failed(message),
    }
}

fn map_app_guided(error: AppError) -> GuidedError {
    match error {
        AppError::NotRunning => GuidedError::NotOpen,
        AppError::TooOld => GuidedError::TooOld,
        AppError::Refused(message) | AppError::Other(message) => GuidedError::Failed(message),
    }
}

#[derive(Debug)]
enum GuidedError {
    Quit,
    NotOpen,
    TooOld,
    Usage(String),
    Failed(String),
}

// ── Terminal behind a small trait ─────────────────────────────────────────────────────────

enum Event {
    Line(String),
    Eof,
    Empty,
}

trait Console {
    fn print(&mut self, text: &str);
    /// Prints `> `, reads one line, and echoes it when the input is not already echoed by a
    /// terminal. Blocks until a line or the end of input.
    fn prompt(&mut self) -> Event;
    /// Waits up to `duration` for a line or the end of input, or returns [`Event::Empty`].
    fn wait_event(&mut self, duration: Duration) -> Event;
    fn now_ms(&mut self) -> u64;
}

fn spawn_reader() -> Receiver<Event> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let stdin = io::stdin();
        let mut locked = stdin.lock();
        loop {
            let mut line = String::new();
            match locked.read_line(&mut line) {
                Ok(0) | Err(_) => {
                    let _ = tx.send(Event::Eof);
                    break;
                }
                Ok(_) => {
                    let line = line.trim_end_matches(['\r', '\n']).to_string();
                    if tx.send(Event::Line(line)).is_err() {
                        break;
                    }
                }
            }
        }
    });
    rx
}

struct RealConsole {
    rx: Receiver<Event>,
    stdin_is_terminal: bool,
}

impl RealConsole {
    fn new() -> io::Result<Self> {
        let stdin_is_terminal = io::stdin().is_terminal();
        Ok(Self {
            rx: spawn_reader(),
            stdin_is_terminal,
        })
    }

    fn blocking(&mut self) -> Event {
        match self.rx.recv() {
            Ok(event) => event,
            Err(_) => Event::Eof,
        }
    }
}

impl Console for RealConsole {
    fn print(&mut self, text: &str) {
        let mut stdout = io::stdout().lock();
        let _ = stdout.write_all(text.as_bytes());
        let _ = stdout.flush();
    }

    fn prompt(&mut self) -> Event {
        self.print("> ");
        let event = self.blocking();
        // A real terminal shows what the DJ typed and moves to the next line itself.
        if !self.stdin_is_terminal {
            self.print("\n");
        }
        event
    }

    fn wait_event(&mut self, duration: Duration) -> Event {
        let event = match self.rx.recv_timeout(duration) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => Event::Empty,
            Err(RecvTimeoutError::Disconnected) => Event::Eof,
        };
        if !self.stdin_is_terminal && !matches!(event, Event::Empty) {
            self.print("\n");
        }
        event
    }

    fn now_ms(&mut self) -> u64 {
        system_now_ms()
    }
}

fn system_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

struct Term<'a, C: Console> {
    console: &'a mut C,
    started: bool,
    last_blank: bool,
}

impl<'a, C: Console> Term<'a, C> {
    fn new(console: &'a mut C) -> Self {
        Self {
            console,
            started: false,
            last_blank: false,
        }
    }

    fn line(&mut self, text: &str) {
        let text = sanitize_line(text);
        self.console.print(&format!("{text}\n"));
        self.started = true;
        self.last_blank = text.trim().is_empty();
    }

    fn lines(&mut self, text: &str) {
        for line in text.split('\n') {
            if line.is_empty() {
                self.console.print("\n");
                self.started = true;
                self.last_blank = true;
            } else {
                self.line(line);
            }
        }
    }

    fn blank(&mut self) {
        if self.started && !self.last_blank {
            self.console.print("\n");
            self.last_blank = true;
        }
    }

    fn wrapped(&mut self, text: &str) {
        for line in wrap_prefixed(text, WIDTH, "", "") {
            self.line(&line);
        }
    }

    /// Prints a line as it is when it fits, keeping its spacing; otherwise wraps it at words.
    fn paragraph(&mut self, text: &str) {
        for line in text.split('\n') {
            if sanitize_line(line).chars().count() <= WIDTH {
                self.line(line);
            } else {
                self.wrapped(line);
            }
        }
    }

    fn wrapped_hanging(&mut self, text: &str, first: &str, hanging: &str) {
        for line in wrap_prefixed(text, WIDTH, first, hanging) {
            self.line(&line);
        }
    }

    fn indented(&mut self, indent: usize, text: &str) {
        let prefix = " ".repeat(indent);
        for line in wrap_prefixed(text, WIDTH, &prefix, &prefix) {
            self.line(&line);
        }
    }

    fn prompt_line(&mut self) -> Option<String> {
        loop {
            match self.console.prompt() {
                Event::Line(line) => {
                    self.started = true;
                    self.last_blank = false;
                    return Some(line);
                }
                Event::Eof => {
                    self.started = true;
                    self.last_blank = false;
                    return None;
                }
                Event::Empty => continue,
            }
        }
    }

    fn wait_event(&mut self, duration: Duration) -> Event {
        let event = self.console.wait_event(duration);
        if !matches!(event, Event::Empty) {
            self.started = true;
            self.last_blank = false;
        }
        event
    }

    fn now_ms(&mut self) -> u64 {
        self.console.now_ms()
    }

    fn raw_report(&mut self, text: &str) {
        let normalized = text.replace("\r\n", "\n");
        for line in normalized.lines() {
            let clean = sanitize_line(line);
            if clean.chars().count() <= WIDTH {
                self.line(&clean);
            } else {
                let indent = line.len() - line.trim_start().len();
                let prefix = " ".repeat(indent);
                let content = line.trim_start();
                for wrapped in wrap_prefixed(content, WIDTH, &prefix, &prefix) {
                    self.line(&wrapped);
                }
            }
        }
        self.started = true;
        self.last_blank = false;
    }
}

fn sanitize_line(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| match c {
            '\t' | '\r' | '\n' => ' ',
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => '\u{FFFD}',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    cleaned.trim_end().to_string()
}

/// Wraps at words to `width`, with a prefix on the first line and another on wrapped lines.
pub(crate) fn wrap_prefixed(
    text: &str,
    width: usize,
    first_prefix: &str,
    hanging_prefix: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let words: Vec<&str> = paragraph.split_whitespace().collect();
        if words.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        let mut line_index = 0usize;
        let prefix_for = |index: usize| {
            if index == 0 {
                first_prefix
            } else {
                hanging_prefix
            }
        };
        let push_line = |out: &mut Vec<String>, prefix: &str, line: &mut String| {
            out.push(format!("{prefix}{}", line.trim_end()));
            line.clear();
        };
        for word in words {
            let chars: Vec<char> = word.chars().collect();
            let mut pos = 0usize;
            while pos < chars.len() {
                let prefix = prefix_for(line_index);
                let avail = width.saturating_sub(prefix.chars().count()).max(1);
                let used = line.chars().count();
                let sep = usize::from(used > 0);
                let remaining = chars.len() - pos;
                if used + sep + remaining <= avail {
                    if sep == 1 {
                        line.push(' ');
                    }
                    line.extend(chars[pos..].iter());
                    pos = chars.len();
                } else if used == 0 {
                    let take = remaining.min(avail);
                    line.extend(chars[pos..pos + take].iter());
                    pos += take;
                    push_line(&mut out, prefix, &mut line);
                    line_index += 1;
                } else {
                    push_line(&mut out, prefix, &mut line);
                    line_index += 1;
                }
            }
        }
        if !line.is_empty() {
            let prefix = prefix_for(line_index);
            push_line(&mut out, prefix, &mut line);
        }
    }
    out
}

fn normalize_answer(line: &str) -> String {
    line.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

// ── Guided flow ───────────────────────────────────────────────────────────────────────────

fn check_app(app: &mut dyn App) -> Result<(), GuidedError> {
    let status = match app.status() {
        Ok(status) => status,
        Err(AppError::NotRunning) => return Err(GuidedError::NotOpen),
        Err(AppError::TooOld) => return Err(GuidedError::TooOld),
        Err(AppError::Refused(message) | AppError::Other(message)) => {
            return Err(GuidedError::Failed(message));
        }
    };
    // A development build may still carry the old version string while already sending the new
    // fields. `built` is one of the fields only SLKTR 0.2.2 and newer send.
    if !version_at_least(&status.version, 0, 2, 2) && status.built.is_none() {
        return Err(GuidedError::TooOld);
    }
    Ok(())
}

fn version_at_least(version: &str, want_major: u32, want_minor: u32, want_patch: u32) -> bool {
    let core = version.trim().split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let parse = |part: Option<&str>| part.and_then(|p| p.parse::<u32>().ok());
    let (Some(major), Some(minor), Some(patch)) = (
        parse(parts.next()),
        parse(parts.next()),
        parse(parts.next()),
    ) else {
        return true;
    };
    (major, minor, patch) >= (want_major, want_minor, want_patch)
}

fn run_guided<C: Console>(
    console: &mut C,
    app: &mut dyn App,
    store_dir: &Path,
    mode: GuideMode,
    paths: &GuidePaths,
) -> Result<(), GuidedError> {
    check_app(app)?;
    let store = Store::open(store_dir).map_err(GuidedError::Failed)?;
    let mut engine = Engine::open(store).map_err(GuidedError::Failed)?;
    let mut term = Term::new(console);

    // First of all: changes still pending from an earlier test.
    let pending = |engine: &Engine| {
        UndoList::new(engine.store())
            .pending()
            .map(|entries| !entries.is_empty())
            .map_err(GuidedError::Failed)
    };
    let had_pending = pending(&engine)?;
    if handle_pending(&mut term, app, engine.store())? {
        return Err(GuidedError::Quit);
    }
    if had_pending && !pending(&engine)? {
        engine.restart_if_changed().map_err(GuidedError::Failed)?;
    }

    let is_menu = matches!(&mode, GuideMode::Menu);
    let mut continue_session = false;
    if is_menu && let Some(view) = engine.view() {
        if matches!(view.phase, Phase::AllDone) {
            let _ = engine.store().save_session(None);
        } else {
            term.blank();
            term.line("Welcome back. You stopped in the middle of a test:");
            term.wrapped_hanging(
                &format!("{}, step {} of {}", view.title, view.step, view.steps),
                "  ",
                "  ",
            );
            term.blank();
            let choices = [
                Choice {
                    key: "c",
                    input: Input::Next,
                    label: "continue",
                },
                Choice {
                    key: "n",
                    input: Input::Back,
                    label: "start something else",
                },
            ];
            let choice_line = "  c = continue   n = start something else   q = quit";
            term.line(choice_line);
            match choose_input(
                &mut term,
                &choices,
                choice_line,
                &[("n", "start something else"), ("c", "continue")],
            )? {
                PromptResult::Input(Input::Next) => continue_session = true,
                PromptResult::Input(Input::Back) => {}
                PromptResult::Input(_) => {}
                PromptResult::Quit | PromptResult::EndOfInput => return Err(GuidedError::Quit),
            }
        }
    }

    // A busy mixer: warn before anything starts.
    let reasons = busy(app).map_err(map_app_guided)?;
    if !reasons.is_empty() && !busy_warning(&mut term, &reasons)? {
        return Err(GuidedError::Quit);
    }

    if continue_session {
        let summary_ids = summary_ids_for_continue(app, &engine);
        match run_session(&mut term, &mut engine, app, None)? {
            SessionEnd::Completed => {
                end_flow(&mut term, &mut engine, app, None, &summary_ids)?;
            }
            SessionEnd::Stopped => {}
        }
        return Ok(());
    }

    let initial = readiness(app, &BTreeMap::new()).map_err(map_app_guided)?;
    if is_menu {
        print_start_screen(&mut term, &initial);
    }
    let results = engine.store().results().map_err(GuidedError::Failed)?;
    let before = results
        .last()
        .map(|result| result.gear.clone())
        .unwrap_or_default();
    let ready = ask_readiness(&mut term, app, initial, &told_before(&before))?;

    let visible = visible_tests();
    let ready_defs: Vec<&'static TestDef> = ready
        .tests
        .iter()
        .filter(|test| test.ready)
        .filter_map(|test| visible.iter().copied().find(|def| def.id == test.id))
        .collect();
    let ready_ids: Vec<String> = ready_defs.iter().map(|def| def.id.to_string()).collect();

    let selected: Vec<String> = match mode {
        GuideMode::Menu => {
            print_tests_and_menu(&mut term, &ready, &ready_defs, &results)?;

            menu(&mut term, &ready_defs, &ready, &results)?
        }
        GuideMode::Run(select) => {
            let mut ids = resolve_selection(
                &select,
                &visible,
                Some(&ready_ids),
                Some(&ready),
                &results,
                true,
            )
            .map_err(|error| match error {
                SelectError::Usage(message) => GuidedError::Usage(message),
                SelectError::NotReady(message) => GuidedError::Failed(message),
            })?;
            ids.retain(|id| ready_ids.iter().any(|ready| ready == id));
            if ids.is_empty() {
                term.blank();
                term.wrapped("No tests match.");
                return Ok(());
            }
            ids
        }
    };

    let mut gear = ready.found.gear.clone();
    // Keep the names of the turntable, needle and record for the report.
    if gear.told.get("turntable").is_some_and(|told| told == "yes") {
        for (key, name) in &before.told {
            if !matches!(name.as_str(), "yes" | "no") {
                gear.told.insert(key.clone(), name.clone());
            }
        }
    }
    if selected.iter().any(|id| {
        catalog::find(id)
            .map(|def| def.group == Group::Vinyl)
            .unwrap_or(false)
    }) {
        ask_vinyl_gear(&mut term, &mut gear, &before)?;
    }

    if !is_menu {
        term.blank();
        term.wrapped(SPEAKER_WARNING);
    }

    let safety = "First, a safety copy of your settings and MIDI mapping: done.";
    engine
        .store()
        .safety_copy(&paths.config_dir, &paths.library, app.now_ms())
        .map_err(|error| GuidedError::Failed(format!("Could not make a safety copy: {error}")))?;

    engine.start(&selected, gear).map_err(GuidedError::Failed)?;

    match run_session(&mut term, &mut engine, app, Some(safety))? {
        SessionEnd::Completed => {
            end_flow(&mut term, &mut engine, app, None, &ready_ids)?;
        }
        SessionEnd::Stopped => {}
    }
    Ok(())
}

const SPEAKER_WARNING: &str =
    "Turn your speakers down before you start. Use a small system, not a club system.";

fn ready_ids(app: &mut dyn App) -> Vec<String> {
    readiness(app, &BTreeMap::new())
        .map(|readiness| {
            readiness
                .tests
                .iter()
                .filter(|test| test.ready)
                .map(|test| test.id.to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn summary_ids_for_continue(app: &mut dyn App, engine: &Engine) -> Vec<String> {
    let mut ids = ready_ids(app);
    if let Ok(results) = engine.store().results() {
        for result in results {
            if !ids.iter().any(|id| id.eq_ignore_ascii_case(&result.id)) {
                ids.push(result.id);
            }
        }
    }
    let visible = visible_tests();
    visible
        .iter()
        .filter(|def| ids.iter().any(|id| id.eq_ignore_ascii_case(def.id)))
        .map(|def| def.id.to_string())
        .collect()
}

fn handle_pending<C: Console>(
    term: &mut Term<C>,
    app: &mut dyn App,
    store: &Store,
) -> Result<bool, GuidedError> {
    let pending = UndoList::new(store)
        .pending()
        .map_err(GuidedError::Failed)?;
    if pending.is_empty() {
        return Ok(false);
    }
    term.blank();
    term.line("The last test did not finish. These things are still changed:");
    for entry in &pending {
        term.indented(2, &entry.describe());
    }
    term.blank();
    let choices = [
        Choice {
            key: "r",
            input: Input::Yes,
            label: "put it back",
        },
        Choice {
            key: "k",
            input: Input::No,
            label: "keep it",
        },
        Choice {
            key: "d",
            input: Input::Skip,
            label: "decide later",
        },
    ];
    let choice_line = "  r = put it back   k = keep it   d = decide later";
    term.line(choice_line);
    loop {
        match choose_input(
            term,
            &choices,
            choice_line,
            &[
                ("r", "put it back"),
                ("k", "keep it"),
                ("d", "decide later"),
            ],
        )? {
            PromptResult::Input(Input::Yes) => {
                let state = restore_interactive(term, store, app, true)?;
                return Ok(state.quit);
            }
            PromptResult::Input(Input::No) => {
                UndoList::new(store).forget().map_err(GuidedError::Failed)?;
                return Ok(false);
            }
            PromptResult::Input(Input::Skip) => return Ok(false),
            PromptResult::Input(_) => {}
            PromptResult::Quit | PromptResult::EndOfInput => return Ok(true),
        }
    }
}

struct RestoredDone {
    entry: UndoEntry,
    done: String,
}

struct RestoredChanged {
    entry: UndoEntry,
    now: String,
}

struct RestoredFailed {
    entry: UndoEntry,
    reason: String,
}

#[derive(Default)]
struct CollectedRestore {
    done: Vec<RestoredDone>,
    changed: Vec<RestoredChanged>,
    failed: Vec<RestoredFailed>,
}

fn collect_restored(items: Vec<Restored>) -> CollectedRestore {
    let mut collected = CollectedRestore::default();
    for item in items {
        match item {
            Restored::Done(entry) => {
                let done = restored_sentence(&entry);
                collected.done.push(RestoredDone { entry, done });
            }
            Restored::ChangedSince { entry, now } => {
                collected.changed.push(RestoredChanged { entry, now });
            }
            Restored::Failed { entry, reason } => {
                collected.failed.push(RestoredFailed { entry, reason });
            }
        }
    }
    collected
}

struct InteractiveRestore {
    restored: Vec<UndoEntry>,
    quit: bool,
}

fn restore_interactive<C: Console>(
    term: &mut Term<C>,
    store: &Store,
    app: &mut dyn App,
    announce_done: bool,
) -> Result<InteractiveRestore, GuidedError> {
    let mut restored = Vec::new();
    let items = UndoList::new(store)
        .restore(app, false)
        .map_err(map_app_guided)?;
    let collected = collect_restored(items);
    for done in &collected.done {
        if announce_done {
            term.line(&format!("Done. {}", done.done));
        }
        restored.push(done.entry.clone());
    }
    for failed in &collected.failed {
        term.line(&format!("Could not put back: {}", failed.entry.describe()));
        term.indented(2, &failed.reason);
    }
    if collected.changed.is_empty() {
        return Ok(InteractiveRestore {
            restored,
            quit: false,
        });
    }
    term.blank();
    term.line("These changed since the test:");
    for changed in &collected.changed {
        term.indented(2, &changed.entry.describe());
        term.indented(2, &format!("now: {}", changed.now));
    }
    term.blank();
    term.line("Put them back anyway?   y = yes   n = no");
    let choices = yes_no_choices();
    let repeat = "y = yes   n = no";
    loop {
        match choose_input(term, &choices, repeat, &[("y", "yes"), ("n", "no")])? {
            PromptResult::Input(Input::Yes) => {
                let items = UndoList::new(store)
                    .restore(app, true)
                    .map_err(map_app_guided)?;
                let again = collect_restored(items);
                for done in &again.done {
                    if announce_done {
                        term.line(&format!("Done. {}", done.done));
                    }
                    restored.push(done.entry.clone());
                }
                for failed in &again.failed {
                    term.line(&format!("Could not put back: {}", failed.entry.describe()));
                    term.indented(2, &failed.reason);
                }
                for changed in &again.changed {
                    term.indented(2, &changed.entry.describe());
                }
                return Ok(InteractiveRestore {
                    restored,
                    quit: false,
                });
            }
            PromptResult::Input(Input::No) => {
                return Ok(InteractiveRestore {
                    restored,
                    quit: false,
                });
            }
            PromptResult::Input(_) => {}
            PromptResult::Quit | PromptResult::EndOfInput => {
                return Ok(InteractiveRestore {
                    restored,
                    quit: true,
                });
            }
        }
    }
}

fn restored_sentence(entry: &UndoEntry) -> String {
    match entry {
        UndoEntry::IsolatorMode { before, .. } => {
            format!("The isolator mode is {} again.", isolator_label(*before))
        }
        UndoEntry::Pickup { before, .. } => {
            format!("Pickup is {} again.", if *before { "on" } else { "off" })
        }
        UndoEntry::Buffer { before, .. } => format!("The sound buffer is {before} again."),
        UndoEntry::TestTracks { .. } => "The test tracks are removed.".into(),
    }
}

fn isolator_label(mode: IsolatorMode) -> &'static str {
    match mode {
        IsolatorMode::SoundSystem => "Sound System",
        IsolatorMode::Club => "Club",
        IsolatorMode::Standard => "Standard",
    }
}

fn entry_phrase(entry: &UndoEntry) -> &'static str {
    match entry {
        UndoEntry::IsolatorMode { .. } => "your isolator mode",
        UndoEntry::Pickup { .. } => "the pickup setting",
        UndoEntry::Buffer { .. } => "the sound buffer",
        UndoEntry::TestTracks { .. } => "the test tracks",
    }
}

fn changes_sentence(restored: &[UndoEntry], leftover: bool) -> String {
    if leftover {
        return "Some changes are still not put back. Run slktr-cli test restore to try again."
            .into();
    }
    if restored.is_empty() {
        return "SLKTR did not change anything.".into();
    }
    let mut phrases: Vec<&'static str> = restored.iter().map(entry_phrase).collect();
    phrases.dedup();
    let list = match phrases.len() {
        1 => phrases[0].to_string(),
        _ => {
            let last = phrases[phrases.len() - 1];
            format!("{} and {last}", phrases[..phrases.len() - 1].join(", "))
        }
    };
    let it = if phrases.len() == 1 { "it" } else { "them" };
    format!("SLKTR changed {list} and put {it} back. Nothing else is different.")
}

fn busy_warning<C: Console>(term: &mut Term<C>, reasons: &[String]) -> Result<bool, GuidedError> {
    term.blank();
    let joined = match reasons {
        [] => String::new(),
        [one] => one.clone(),
        _ => {
            let last = reasons.last().unwrap();
            format!("{} and {last}", reasons[..reasons.len() - 1].join(", "))
        }
    };
    term.wrapped(&format!("Wait: {joined}."));
    term.wrapped("These tests can stop the sound. Do not run them during a set.");
    term.blank();
    let prompt = "Type  test  to go on anyway, or press Enter to leave.";
    term.line(prompt);
    loop {
        match term.prompt_line() {
            None => return Ok(false),
            Some(line) => match normalize_answer(&line).as_str() {
                "" => return Ok(false),
                "test" => return Ok(true),
                "q" | "quit" => return Ok(false),
                "h" | "help" => {
                    print_help(term);
                    term.line(prompt);
                }
                _ => term.line(prompt),
            },
        }
    }
}

fn print_help<C: Console>(term: &mut Term<C>) {
    term.wrapped(HELP_TEXT);
}

fn print_start_screen<C: Console>(term: &mut Term<C>, readiness: &Readiness) {
    term.blank();
    term.line("SLKTR EQUIPMENT TEST");
    term.blank();
    term.wrapped(
        "This checks SLKTR with your own equipment. You do not need to know anything about \
         computers. You can stop at any time and continue later.",
    );
    term.blank();
    term.line("Found:");
    let rows = found_rows(&readiness.found.gear);
    if rows.is_empty() {
        term.line("  nothing yet");
    } else {
        for (label, value) in rows {
            let prefix = format!("  {label:<13}  ");
            let hanging = " ".repeat(prefix.chars().count());
            term.wrapped_hanging(&value, &prefix, &hanging);
        }
    }
    term.blank();
}

fn found_rows(gear: &Gear) -> Vec<(&'static str, String)> {
    let text = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(sanitize_line)
    };
    let mut rows = Vec::new();
    if let Some(output) = text(&gear.output) {
        let value = match text(&gear.output_kind) {
            Some(kind) => format!("{output} ({kind})"),
            None => output,
        };
        rows.push(("Sound output", value));
    }
    if let Some(headphones) = text(&gear.headphones) {
        rows.push(("Headphones", headphones));
    }
    if let Some(controller) = text(&gear.controller) {
        rows.push(("Controller", controller));
    }
    rows
}

/// Asks what SLKTR cannot detect. Each answer can make the next question unnecessary.
fn ask_readiness<C: Console>(
    term: &mut Term<C>,
    app: &mut dyn App,
    initial: Readiness,
    before: &BTreeMap<Need, bool>,
) -> Result<Readiness, GuidedError> {
    let mut told: BTreeMap<Need, bool> = BTreeMap::new();
    let mut ready = initial;
    if !before.is_empty() && !ready.questions.is_empty() {
        term.line("Last time you told SLKTR:");
        for (need, answer) in before {
            let answer = if *answer { "yes" } else { "no" };
            term.line(&format!("  {:<43}{answer}", asked_name(*need)));
        }
        let repeat = "  y = yes   n = no";
        term.line("Is that still right?   y = yes   n = no");
        match choose_input(
            term,
            &yes_no_choices(),
            repeat,
            &[("y", "yes"), ("n", "no")],
        )? {
            PromptResult::Input(Input::Yes) => {
                told = before.clone();
                ready = readiness(app, &told).map_err(map_app_guided)?;
                ready
                    .questions
                    .retain(|next| !told.contains_key(&next.need));
            }
            PromptResult::Input(_) => {}
            PromptResult::Quit | PromptResult::EndOfInput => return Err(GuidedError::Quit),
        }
    }
    while let Some(question) = ready.questions.first().copied() {
        let line = format!("{}   y = yes   n = no", question.text.trim());
        let choices = yes_no_choices();
        let repeat = "  y = yes   n = no";
        if sanitize_line(&line).chars().count() <= WIDTH {
            term.line(&line);
        } else {
            term.wrapped(question.text.trim());
            term.line(repeat);
        }
        let answer = loop {
            match choose_input(term, &choices, repeat, &[("y", "yes"), ("n", "no")])? {
                PromptResult::Input(Input::Yes) => break true,
                PromptResult::Input(Input::No) => break false,
                PromptResult::Input(_) => continue,
                PromptResult::Quit | PromptResult::EndOfInput => return Err(GuidedError::Quit),
            }
        };
        told.insert(question.need, answer);
        ready = readiness(app, &told).map_err(map_app_guided)?;
        // An answered question must never come back.
        ready
            .questions
            .retain(|next| !told.contains_key(&next.need));
    }
    if !told.is_empty() {
        term.blank();
    }
    Ok(ready)
}

fn asked_name(need: Need) -> &'static str {
    match need {
        Need::SplitterCable => "Splitter cable for the headphones",
        Need::OldMapping => "MIDI mapping from SLKTR 0.2.1 or older",
        Need::Turntable => "Turntable connected to a deck input",
        Need::LineTurntable => "Turntable connected to a line input",
        Need::TimecodeRecord => "Timecode record",
        _ => "Other equipment",
    }
}

fn yes_no_choices() -> Vec<Choice> {
    vec![
        Choice {
            key: "y",
            input: Input::Yes,
            label: "yes",
        },
        Choice {
            key: "n",
            input: Input::No,
            label: "no",
        },
    ]
}

fn print_tests_and_menu<C: Console>(
    term: &mut Term<C>,
    readiness: &Readiness,
    ready_defs: &[&'static TestDef],
    _results: &[ResultRecord],
) -> Result<(), GuidedError> {
    term.line("Tests that fit your equipment:");
    if ready_defs.is_empty() {
        term.line("  none");
    }
    for (index, def) in ready_defs.iter().enumerate() {
        let title = sanitize_line(def.title);
        let minutes = if def.minutes == 1 {
            "about 1 minute".to_string()
        } else {
            format!("about {} minutes", def.minutes)
        };
        let prefix = format!("{:>4}  ", index + 1);
        if prefix.chars().count() + title.chars().count() + 1 + minutes.chars().count() <= WIDTH
            && title.chars().count() <= 37
        {
            term.line(&format!("{prefix}{title:<37}{minutes}"));
        } else {
            term.indented_for_test_item(&title, &prefix, &minutes)?;
        }
    }
    term.blank();
    let missing: Vec<(&'static str, String)> = readiness
        .tests
        .iter()
        .filter(|test| !test.ready)
        .filter_map(|test| {
            let def = catalog::find(test.id)?;
            let why = test
                .missing
                .clone()
                .unwrap_or_else(|| "not possible now".into());
            Some((def.title, why))
        })
        .collect();
    if !missing.is_empty() {
        term.line("Not possible now:");
        for (title, why) in missing {
            let title = sanitize_line(title);
            let gap = 30usize.saturating_sub(title.chars().count()).max(2);
            let prefix = format!("   {title}{}", " ".repeat(gap));
            let line = format!("{prefix}needs {why}");
            if line.chars().count() <= WIDTH {
                term.line(&line);
            } else {
                let hanging = " ".repeat(prefix.chars().count().min(33));
                for wrapped in wrap_prefixed(&format!("needs {why}"), WIDTH, &prefix, &hanging) {
                    term.line(&wrapped);
                }
            }
        }
        term.blank();
    }
    term.wrapped(SPEAKER_WARNING);
    term.blank();
    Ok(())
}

impl<'a, C: Console> Term<'a, C> {
    fn indented_for_test_item(
        &mut self,
        title: &str,
        prefix: &str,
        minutes: &str,
    ) -> Result<(), GuidedError> {
        for line in wrap_prefixed(title, WIDTH, prefix, "      ") {
            self.line(&line);
        }
        for line in wrap_prefixed(minutes, WIDTH, "      ", "      ") {
            self.line(&line);
        }
        Ok(())
    }
}

fn menu_choices_line(count: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    if count > 0 {
        parts.push("a = all of them".into());
        parts.push(if count == 1 {
            "1 = one test".into()
        } else {
            format!("1 to {count} = one test")
        });
    }
    parts.push("l = list everything".into());
    parts.push("q = quit".into());
    let joined = parts.join("   ");
    let line = format!("  {joined}");
    if line.chars().count() <= WIDTH {
        line
    } else {
        wrap_prefixed(&joined, WIDTH, "  ", "  ").join("\n")
    }
}

fn menu<C: Console>(
    term: &mut Term<C>,
    ready_defs: &[&'static TestDef],
    readiness: &Readiness,
    results: &[ResultRecord],
) -> Result<Vec<String>, GuidedError> {
    let count = ready_defs.len();
    let choices_line = menu_choices_line(count);
    term.line("What do you want to do?");
    term.lines(&choices_line);
    loop {
        match term.prompt_line() {
            None => return Err(GuidedError::Quit),
            Some(line) => {
                let key = normalize_answer(&line);
                match key.as_str() {
                    "" => {
                        term.lines(&choices_line);
                    }
                    "q" | "quit" => return Err(GuidedError::Quit),
                    "h" | "help" => {
                        print_help(term);
                        term.lines(&choices_line);
                    }
                    "l" | "list" | "list everything" => {
                        term.blank();
                        print_list(term, Some(readiness), results);
                        term.blank();
                        term.line("What do you want to do?");
                        term.lines(&choices_line);
                    }
                    "a" | "all" | "all of them" => {
                        if count == 0 {
                            term.lines(&choices_line);
                        } else {
                            return Ok(ready_defs.iter().map(|def| def.id.to_string()).collect());
                        }
                    }
                    other => {
                        if let Ok(number) = other.parse::<usize>()
                            && (1..=count).contains(&number)
                        {
                            return Ok(vec![ready_defs[number - 1].id.to_string()]);
                        }
                        term.lines(&choices_line);
                    }
                }
            }
        }
    }
}

fn ask_vinyl_gear<C: Console>(
    term: &mut Term<C>,
    gear: &mut Gear,
    before: &Gear,
) -> Result<(), GuidedError> {
    term.blank();
    term.wrapped("Before you start, tell SLKTR which record and gear you use. Press Enter to skip a question.");
    for (key, question) in [
        ("turntable", "Which turntable do you use?"),
        ("needle", "Which needle or cartridge do you use?"),
        ("record", "Which control record do you use?"),
    ] {
        let last = before
            .told
            .get(key)
            .filter(|name| !matches!(name.as_str(), "yes" | "no"));
        let question = match last {
            Some(name) => format!("{question} Press Enter for: {name}"),
            None => question.to_string(),
        };
        term.wrapped(&question);
        loop {
            match term.prompt_line() {
                None => return Err(GuidedError::Quit),
                Some(line) => {
                    let key_text = normalize_answer(&line);
                    if key_text == "q" || key_text == "quit" {
                        return Err(GuidedError::Quit);
                    }
                    if key_text == "h" || key_text == "help" {
                        print_help(term);
                        term.wrapped(&question);
                        continue;
                    }
                    let answer = line.trim();
                    if !answer.is_empty() {
                        gear.told.insert(key.to_string(), sanitize_line(answer));
                    } else if let Some(name) = last {
                        gear.told.insert(key.to_string(), name.clone());
                    }
                    break;
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
enum PromptResult {
    Input(Input),
    Quit,
    EndOfInput,
}

fn choose_input<C: Console>(
    term: &mut Term<C>,
    choices: &[Choice],
    repeat_line: &str,
    extra_words: &[(&str, &str)],
) -> Result<PromptResult, GuidedError> {
    loop {
        match term.prompt_line() {
            None => return Ok(PromptResult::EndOfInput),
            Some(line) => {
                let key = normalize_answer(&line);
                if key.is_empty() {
                    if let Some(choice) = choices.iter().find(|choice| choice.key.is_empty()) {
                        return Ok(PromptResult::Input(choice.input.clone()));
                    }
                    term.lines(repeat_line);
                    continue;
                }
                if key == "q" || key == "quit" {
                    return Ok(PromptResult::Quit);
                }
                if key == "h" || key == "help" {
                    print_help(term);
                    term.lines(repeat_line);
                    continue;
                }
                for (word_key, _) in extra_words {
                    if key == *word_key {
                        // Prefer matching the choice that carries that key.
                        if let Some(choice) = choices
                            .iter()
                            .find(|choice| choice.key.eq_ignore_ascii_case(word_key))
                        {
                            return Ok(PromptResult::Input(choice.input.clone()));
                        }
                    }
                }
                if let Some(input) = match_choice(choices, &key) {
                    return Ok(PromptResult::Input(input));
                }
                // Unknown answers are never an error: show the choices once more.
                term.lines(repeat_line);
            }
        }
    }
}

fn match_choice(choices: &[Choice], key: &str) -> Option<Input> {
    for choice in choices {
        if !choice.key.is_empty() && choice.key.eq_ignore_ascii_case(key) {
            return Some(choice.input.clone());
        }
    }
    for choice in choices {
        if normalize_answer(choice.label) == key {
            return Some(choice.input.clone());
        }
    }
    for choice in choices {
        if input_matches(&choice.input, key) {
            return Some(choice.input.clone());
        }
    }
    None
}

fn input_matches(input: &Input, key: &str) -> bool {
    match input {
        Input::Next => matches!(key, "next" | "go on" | "continue" | "ok" | "enter"),
        Input::Yes => matches!(key, "yes" | "y"),
        Input::No => matches!(key, "no" | "n"),
        Input::NotSure => matches!(key, "not sure" | "not-sure" | "not_sure" | "unsure" | "?"),
        Input::Again => matches!(key, "again" | "try again" | "retry" | "play it again"),
        Input::Back => matches!(key, "back"),
        Input::Skip => matches!(key, "skip"),
        Input::StopWaiting => matches!(key, "stop waiting" | "stop-waiting" | "stop"),
        Input::Note(_) => false,
    }
}

fn format_inline_choices(choices: &[Choice]) -> String {
    choices
        .iter()
        .filter(|choice| !choice.key.is_empty())
        .map(|choice| format!("{} = {}", choice.key, sanitize_line(choice.label)))
        .collect::<Vec<_>>()
        .join("   ")
}

/// Prints the choices on one line when it fits in 78 columns. Returns the text printed, for
/// repeating after an answer the program does not understand.
fn print_choice_line<C: Console>(
    term: &mut Term<C>,
    choices: &[Choice],
    extra: Option<(&str, &str)>,
) -> String {
    let mut parts: Vec<String> = choices
        .iter()
        .filter(|choice| !matches!(choice.input, Input::Note(_)))
        .filter(|choice| !(choice.key.is_empty() && matches!(choice.input, Input::StopWaiting)))
        .map(|choice| {
            let key = if choice.key.is_empty() {
                "Enter".to_string()
            } else {
                choice.key.to_string()
            };
            format!("{key} = {}", sanitize_line(choice.label))
        })
        .collect();
    if let Some((key, label)) = extra {
        parts.push(format!("{key} = {label}"));
    }
    if parts.is_empty() {
        return String::new();
    }
    for (sep, indent) in [("   ", "  "), ("  ", "  "), ("  ", ""), (" ", "  ")] {
        let line = format!("{indent}{}", parts.join(sep));
        if line.chars().count() <= WIDTH {
            term.line(&line);
            return line;
        }
    }
    let text = parts.join("  ");
    let wrapped = wrap_prefixed(&text, WIDTH, "  ", "  ").join("\n");
    term.lines(&wrapped);
    wrapped
}

fn session_choices(view: &View) -> Vec<Choice> {
    view.choices.clone()
}

fn default_step_failed_choices() -> Vec<Choice> {
    vec![
        Choice {
            key: "r",
            input: Input::Again,
            label: "try again",
        },
        Choice {
            key: "c",
            input: Input::Next,
            label: "continue",
        },
    ]
}

fn default_ask_choices() -> Vec<Choice> {
    vec![
        Choice {
            key: "y",
            input: Input::Yes,
            label: "yes",
        },
        Choice {
            key: "n",
            input: Input::No,
            label: "no",
        },
        Choice {
            key: "?",
            input: Input::NotSure,
            label: "not sure",
        },
        Choice {
            key: "r",
            input: Input::Again,
            label: "play it again",
        },
        Choice {
            key: "b",
            input: Input::Back,
            label: "back",
        },
        Choice {
            key: "s",
            input: Input::Skip,
            label: "skip",
        },
    ]
}

struct RunState {
    printed_findings: usize,
    current_test: Option<String>,
    shown_step: Option<usize>,
    step_intro_needed: bool,
    retry_next: bool,
    safety_line: Option<String>,
    checking_hint_shown: bool,
    last_measure: Option<(String, u64)>,
    /// The reason of the last failed step, until its finding arrives.
    shown_reason: Option<String>,
}

enum SessionEnd {
    Completed,
    Stopped,
}

fn run_session<C: Console>(
    term: &mut Term<C>,
    engine: &mut Engine,
    app: &mut dyn App,
    safety_line: Option<&str>,
) -> Result<SessionEnd, GuidedError> {
    let mut view = engine
        .view()
        .ok_or_else(|| GuidedError::Failed("the test session has no view".into()))?;
    let mut state = RunState {
        printed_findings: 0,
        current_test: None,
        shown_step: None,
        step_intro_needed: true,
        retry_next: false,
        safety_line: safety_line.map(str::to_owned),
        checking_hint_shown: false,
        last_measure: None,
        shown_reason: None,
    };
    loop {
        if matches!(view.phase, Phase::AllDone) {
            return Ok(SessionEnd::Completed);
        }
        if !matches!(view.phase, Phase::Measuring { .. }) {
            state.last_measure = None;
        }
        if state.current_test.as_deref() != Some(view.test_id.as_str()) {
            term.blank();
            print_test_header(term, &view);
            state.current_test = Some(view.test_id.clone());
            // After a break, the DJ has already read the findings so far.
            state.printed_findings = view.findings.len();
            state.shown_step = None;
            state.step_intro_needed = true;
            state.retry_next = false;
            state.checking_hint_shown = false;
            state.last_measure = None;
            if let Some(line) = state.safety_line.take() {
                term.wrapped(&line);
            }
            term.blank();
        }
        print_new_findings(&mut state, term, &view);
        if !matches!(
            view.phase,
            Phase::AllDone | Phase::Note | Phase::TestDone { .. }
        ) {
            print_step_intro(&mut state, term, &view);
        }

        match &view.phase {
            Phase::AllDone => return Ok(SessionEnd::Completed),
            Phase::Measuring {
                message,
                seconds_left,
            } => {
                let can_stop = view
                    .choices
                    .iter()
                    .any(|choice| matches!(choice.input, Input::StopWaiting));
                // A check step starts with a placeholder message until the first tick starts it.
                if can_stop && message == "SLKTR is getting ready." {
                    view = engine.tick(app).map_err(GuidedError::Failed)?;
                    continue;
                }
                if can_stop && !state.checking_hint_shown {
                    term.wrapped("SLKTR is checking. Press Enter to stop waiting.");
                    state.checking_hint_shown = true;
                }
                print_measure(&mut state, term, message, *seconds_left);
                match term.wait_event(MEASURE_TICK) {
                    Event::Line(line) => {
                        let key = normalize_answer(&line);
                        if key == "q" || key == "quit" {
                            return stop_and_save(term, engine, app);
                        }
                        if key == "h" || key == "help" {
                            print_help(term);
                            continue;
                        }
                        if can_stop {
                            view = engine
                                .input(app, Input::StopWaiting, AnsweredBy::Person)
                                .map_err(GuidedError::Failed)?;
                        }
                    }
                    Event::Eof => return stop_and_save(term, engine, app),
                    Event::Empty => {
                        view = engine.tick(app).map_err(GuidedError::Failed)?;
                    }
                }
            }
            Phase::Do => {
                let choices = session_choices(&view);
                let repeat = print_choice_line(term, &choices, Some(("q", "stop")));
                let input = match choose_input(term, &choices, &repeat, &[])? {
                    PromptResult::Input(input) => input,
                    PromptResult::Quit | PromptResult::EndOfInput => {
                        return stop_and_save(term, engine, app);
                    }
                };
                view = engine
                    .input(app, input, AnsweredBy::Person)
                    .map_err(GuidedError::Failed)?;
            }
            Phase::Ask { question } => {
                let question = sanitize_line(question);
                if !question.is_empty() && question != sanitize_line(&view.text) {
                    term.wrapped(&question);
                }
                let choices = if view.choices.is_empty() {
                    default_ask_choices()
                } else {
                    session_choices(&view)
                };
                let repeat = print_choice_line(term, &choices, Some(("q", "stop")));
                let input = match choose_input(term, &choices, &repeat, &[])? {
                    PromptResult::Input(input) => input,
                    PromptResult::Quit | PromptResult::EndOfInput => {
                        return stop_and_save(term, engine, app);
                    }
                };
                view = engine
                    .input(app, input, AnsweredBy::Person)
                    .map_err(GuidedError::Failed)?;
            }
            Phase::Consent => {
                let choices = if view.choices.is_empty() {
                    yes_no_choices()
                } else {
                    session_choices(&view)
                };
                let inline = format_inline_choices(&choices);
                let line = format!("Is that all right?   {inline}");
                term.paragraph(&line);
                let repeat = format!("  {inline}");
                let input = match choose_input(term, &choices, &repeat, &[])? {
                    PromptResult::Input(input) => input,
                    PromptResult::Quit | PromptResult::EndOfInput => {
                        return stop_and_save(term, engine, app);
                    }
                };
                view = engine
                    .input(app, input, AnsweredBy::Person)
                    .map_err(GuidedError::Failed)?;
            }
            Phase::StepFailed { reason, help } | Phase::StepUnclear { reason, help } => {
                let failed = matches!(view.phase, Phase::StepFailed { .. });
                term.blank();
                term.line(if failed {
                    "  THIS DID NOT WORK"
                } else {
                    "  SLKTR COULD NOT TELL"
                });
                term.indented(2, reason);
                state.shown_reason = Some(reason.clone());
                if !help.is_empty() {
                    term.blank();
                    term.line("  Try this:");
                    for (index, item) in help.iter().enumerate() {
                        let first = format!("    {}. ", index + 1);
                        let hang = " ".repeat(first.chars().count());
                        term.wrapped_hanging(item, &first, &hang);
                    }
                }
                term.blank();
                let choices = if view.choices.is_empty() {
                    default_step_failed_choices()
                } else {
                    session_choices(&view)
                };
                let repeat = print_choice_line(term, &choices, Some(("q", "stop and save")));
                let input = match choose_input(term, &choices, &repeat, &[])? {
                    PromptResult::Input(input) => input,
                    PromptResult::Quit | PromptResult::EndOfInput => {
                        return stop_and_save(term, engine, app);
                    }
                };
                if input == Input::Again {
                    state.retry_next = true;
                    state.step_intro_needed = true;
                }
                view = engine
                    .input(app, input, AnsweredBy::Person)
                    .map_err(GuidedError::Failed)?;
            }
            Phase::Note => {
                term.blank();
                let prompt =
                    "Do you want to add a note for the report? Type it, or press Enter to skip.";
                term.wrapped(prompt);
                let note = loop {
                    match term.prompt_line() {
                        None => return stop_and_save(term, engine, app),
                        Some(line) => {
                            let key = normalize_answer(&line);
                            if key == "q" || key == "quit" {
                                return stop_and_save(term, engine, app);
                            }
                            if key == "h" || key == "help" {
                                print_help(term);
                                term.wrapped(prompt);
                                continue;
                            }
                            break line.trim().to_string();
                        }
                    }
                };
                view = engine
                    .input(app, Input::Note(note), AnsweredBy::Person)
                    .map_err(GuidedError::Failed)?;
            }
            Phase::TestDone { result } => {
                term.blank();
                term.line(&format!("RESULT: {}", outcome_upper(result.outcome)));
                if result
                    .note
                    .as_deref()
                    .is_some_and(|note| !note.trim().is_empty())
                {
                    term.line("Saved. SLKTR kept what it measured and your note.");
                } else if result.outcome != Outcome::Passed {
                    term.line("Saved. SLKTR kept what it measured.");
                }
                if view.choices.is_empty()
                    || view
                        .choices
                        .iter()
                        .any(|choice| matches!(choice.input, Input::Next))
                {
                    view = engine
                        .input(app, Input::Next, AnsweredBy::Slktr)
                        .map_err(GuidedError::Failed)?;
                } else {
                    let choices = session_choices(&view);
                    let repeat = print_choice_line(term, &choices, None);
                    let input = match choose_input(term, &choices, &repeat, &[])? {
                        PromptResult::Input(input) => input,
                        PromptResult::Quit | PromptResult::EndOfInput => {
                            return stop_and_save(term, engine, app);
                        }
                    };
                    view = engine
                        .input(app, input, AnsweredBy::Person)
                        .map_err(GuidedError::Failed)?;
                }
            }
        }
    }
}

fn print_test_header<C: Console>(term: &mut Term<C>, view: &View) {
    let title = sanitize_line(&view.title).to_ascii_uppercase();
    let right = format!("Test {} of {}", view.number, view.of);
    let lines = wrap_prefixed(&title, WIDTH, "", "");
    if let Some((last, rest)) = lines.split_last() {
        for line in rest {
            term.line(line);
        }
        if last.chars().count() + 2 + right.chars().count() <= WIDTH {
            let pad = WIDTH - last.chars().count() - right.chars().count();
            term.line(&format!("{last}{}{right}", " ".repeat(pad)));
        } else {
            term.line(last);
            term.project_right(&right);
        }
    } else {
        term.project_right(&right);
    }
    term.wrapped(&view.summary);
    term.blank();
}

impl<'a, C: Console> Term<'a, C> {
    fn project_right(&mut self, right: &str) {
        if right.chars().count() <= WIDTH {
            self.line(&format!(
                "{}{right}",
                " ".repeat(WIDTH - right.chars().count())
            ));
        } else {
            self.wrapped(right);
        }
    }
}

fn print_new_findings<C: Console>(state: &mut RunState, term: &mut Term<C>, view: &View) {
    if view.findings.len() < state.printed_findings {
        // Going back truncates the findings of the earlier step. They were already printed.
        state.printed_findings = view.findings.len();
    }
    if view.findings.len() <= state.printed_findings {
        return;
    }
    let shown = state.shown_reason.take();
    for finding in &view.findings[state.printed_findings..] {
        // A step that did not work already said this.
        if shown.as_ref() != Some(finding) {
            term.indented(2, finding);
        }
    }
    state.printed_findings = view.findings.len();
}

fn print_step_intro<C: Console>(state: &mut RunState, term: &mut Term<C>, view: &View) {
    if !state.step_intro_needed && state.shown_step == Some(view.step) {
        return;
    }
    if state.shown_step.is_some() {
        term.blank();
    }
    let again = if state.retry_next { ", again" } else { "" };
    term.line(&format!("Step {} of {}{again}", view.step, view.steps));
    state.retry_next = false;
    if !view.text.trim().is_empty() {
        term.wrapped(&view.text);
    }
    if let Some(hint) = &view.hint {
        // On its own line, so a long folder name can be copied.
        term.console.print(&format!(
            "  {}
",
            sanitize_line(hint)
        ));
        term.last_blank = false;
    }
    state.shown_step = Some(view.step);
    state.step_intro_needed = false;
}

fn print_measure<C: Console>(
    state: &mut RunState,
    term: &mut Term<C>,
    message: &str,
    seconds_left: Option<u32>,
) {
    let message = message.trim();
    let now = term.now_ms();
    let message_changed = state
        .last_measure
        .as_ref()
        .is_none_or(|(last, _)| last != message);
    let due = state
        .last_measure
        .as_ref()
        .is_some_and(|(_, at)| now.saturating_sub(*at) >= MEASURE_REFRESH_MS);
    if !message_changed && !(seconds_left.is_some() && due) {
        return;
    }
    let mut text = message.to_string();
    if let Some(seconds) = seconds_left {
        let unit = if seconds == 1 { "second" } else { "seconds" };
        text.push_str(&format!(" {seconds} {unit} left"));
    }
    term.indented(2, &text);
    state.last_measure = Some((message.to_string(), now));
}

/// Puts settings back at once: a DJ who stops halfway must not play a set with a test buffer.
fn stop_and_save<C: Console>(
    term: &mut Term<C>,
    engine: &mut Engine,
    app: &mut dyn App,
) -> Result<SessionEnd, GuidedError> {
    term.blank();
    let restored = UndoList::new(engine.store()).restore(app, false);
    let pending = UndoList::new(engine.store())
        .pending()
        .map_err(GuidedError::Failed)?;
    let mut restarted = false;
    if let Ok(items) = restored {
        let collected = collect_restored(items);
        for done in &collected.done {
            term.wrapped(&done.done);
        }
        for failed in &collected.failed {
            term.wrapped(&format!("Could not put back: {}", failed.entry.describe()));
            term.indented(2, &failed.reason);
        }
        if !collected.done.is_empty() {
            restarted = engine.restart_if_changed().map_err(GuidedError::Failed)?;
        }
    }
    if !pending.is_empty() {
        term.wrapped("These things are still changed:");
        for entry in &pending {
            term.indented(2, &entry.describe());
        }
        term.wrapped("SLKTR offers to put them back when you run slktr-cli test again.");
    }
    if restarted {
        term.wrapped("Stopped. Run slktr-cli test again to continue.");
        term.wrapped("This test then starts from step 1.");
    } else {
        term.wrapped("Stopped. Your place is saved. Run slktr-cli test again to continue later.");
    }
    Ok(SessionEnd::Stopped)
}

fn outcome_upper(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Passed => "PASSED",
        Outcome::Failed => "FAILED",
        Outcome::NotSure => "NOT SURE",
        Outcome::NotTested => "NOT TESTED",
    }
}

fn outcome_label(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Passed => "passed",
        Outcome::Failed => "failed",
        Outcome::NotSure => "not sure",
        Outcome::NotTested => "not tested",
    }
}

fn newest_results(results: &[ResultRecord]) -> HashMap<String, &ResultRecord> {
    let mut newest = HashMap::new();
    for result in results {
        newest.insert(result.id.to_ascii_lowercase(), result);
    }
    newest
}

fn end_flow<C: Console>(
    term: &mut Term<C>,
    engine: &mut Engine,
    app: &mut dyn App,
    gear: Option<Gear>,
    summary_ids: &[String],
) -> Result<(), GuidedError> {
    let restore = restore_interactive(term, engine.store(), app, false)?;
    term.blank();
    let results = engine.store().results().map_err(GuidedError::Failed)?;
    let newest = newest_results(&results);
    print_summary(term, summary_ids, &newest);
    term.blank();
    let pending = UndoList::new(engine.store())
        .pending()
        .map_err(GuidedError::Failed)?;
    term.wrapped(&changes_sentence(&restore.restored, !pending.is_empty()));

    let report_gear = gear
        .or_else(|| results.last().map(|result| result.gear.clone()))
        .unwrap_or_default();
    let mut report = build_report(&results, &report_gear, app.now_ms());
    let saved_line = format!("Saved as: {} in SLKTR's settings folder.", report.file_name);
    if !report.text.contains("Saved as:") {
        let mut text = report.text.clone();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&saved_line);
        text.push('\n');
        report.text = text;
    }
    let path = engine.store().dir().join(&report.file_name);
    std::fs::write(&path, report.text.as_bytes())
        .map_err(|error| GuidedError::Failed(format!("Could not save the report: {error}")))?;

    term.blank();
    term.wrapped("Your report is ready. It stays on this computer. Nothing is sent.");
    let question = "Do you want to read it now?   y = yes   n = no";
    term.paragraph(question);
    let choices = yes_no_choices();
    let repeat = "  y = yes   n = no";
    loop {
        match choose_input(term, &choices, repeat, &[("y", "yes"), ("n", "no")])? {
            PromptResult::Input(Input::Yes) => {
                term.blank();
                term.raw_report(&report.text);
                break;
            }
            PromptResult::Input(Input::No) => break,
            PromptResult::Input(_) => {}
            PromptResult::Quit | PromptResult::EndOfInput => break,
        }
    }
    engine.end().map_err(GuidedError::Failed)?;
    Ok(())
}

fn print_summary<C: Console>(
    term: &mut Term<C>,
    summary_ids: &[String],
    newest: &HashMap<String, &ResultRecord>,
) {
    term.line("FINISHED");
    let mut passed = Vec::new();
    let mut failed = Vec::new();
    let mut not_sure = Vec::new();
    let mut not_tested = Vec::new();
    for id in summary_ids {
        let Some(def) = catalog::find(id) else {
            continue;
        };
        let title = sanitize_line(def.title);
        match newest
            .get(&id.to_ascii_lowercase())
            .map(|result| result.outcome)
        {
            Some(Outcome::Passed) => passed.push(title),
            Some(Outcome::Failed) => failed.push(title),
            Some(Outcome::NotSure) => not_sure.push(title),
            Some(Outcome::NotTested) | None => not_tested.push(title),
        }
    }
    for (label, items) in [
        ("Passed", passed),
        ("Failed", failed),
        ("Not sure", not_sure),
        ("Not tested", not_tested),
    ] {
        if items.is_empty() {
            continue;
        }
        let prefix = format!("  {label:<14}");
        let hanging = " ".repeat(prefix.chars().count());
        term.wrapped_hanging(&items.join(", "), &prefix, &hanging);
    }
}

// ── Selection ─────────────────────────────────────────────────────────────────────────────

enum SelectError {
    Usage(String),
    NotReady(String),
}

fn visible_tests() -> Vec<&'static TestDef> {
    let os = if cfg!(target_os = "windows") {
        Audience::Windows
    } else if cfg!(target_os = "macos") {
        Audience::Mac
    } else {
        Audience::Linux
    };
    catalog::TESTS
        .iter()
        .filter(|def| def.audience == Audience::Everyone || def.audience == os)
        .collect()
}

fn group_from_name(name: &str) -> Option<Group> {
    match name {
        "audio" => Some(Group::Audio),
        "midi" => Some(Group::Midi),
        "vinyl" => Some(Group::Vinyl),
        "library" => Some(Group::Library),
        "platform" => Some(Group::Platform),
        _ => None,
    }
}

fn resolve_selection(
    select: &TestSelectArgs,
    visible: &[&'static TestDef],
    ready_ids: Option<&[String]>,
    readiness: Option<&Readiness>,
    results: &[ResultRecord],
    require_ready: bool,
) -> Result<Vec<String>, SelectError> {
    let newest = newest_results(results);
    let default_universe: Vec<&'static TestDef> = match ready_ids {
        Some(ready) if select.what.is_empty() => visible
            .iter()
            .copied()
            .filter(|def| ready.iter().any(|id| id == def.id))
            .collect(),
        _ => visible.to_vec(),
    };
    let selected: Vec<&'static TestDef> = if select.what.is_empty() {
        default_universe
    } else {
        let mut chosen: Vec<&'static TestDef> = Vec::new();
        for what in &select.what {
            let token = normalize_answer(what);
            if token.is_empty() {
                continue;
            }
            if token == "all" {
                for def in visible {
                    if !chosen.iter().any(|already| already.id == def.id) {
                        chosen.push(def);
                    }
                }
                continue;
            }
            if let Some(group) = group_from_name(&token) {
                let mut matched = false;
                for def in visible {
                    if def.group == group {
                        matched = true;
                        if !chosen.iter().any(|already| already.id == def.id) {
                            chosen.push(def);
                        }
                    }
                }
                if !matched {
                    return Err(SelectError::Usage(format!(
                        "no tests for group `{what}` fit this computer"
                    )));
                }
                continue;
            }
            if let Some(def) = catalog::find(&token) {
                if !visible.iter().any(|visible| visible.id == def.id) {
                    return Err(SelectError::Usage(format!(
                        "test {} is not for this computer",
                        def.id
                    )));
                }
                if !chosen.iter().any(|already| already.id == def.id) {
                    chosen.push(def);
                }
                continue;
            }
            return Err(SelectError::Usage(format!(
                "unknown test or group `{what}`; use an ID, a group (audio, midi, vinyl, \
                 library) or `all`"
            )));
        }
        // Keep catalog order regardless of the order given on the command line.
        visible
            .iter()
            .copied()
            .filter(|def| chosen.iter().any(|chosen| chosen.id == def.id))
            .collect()
    };

    let filtered: Vec<&'static TestDef> = if select.failed || select.untested {
        selected
            .into_iter()
            .filter(|def| {
                let outcome = newest
                    .get(&def.id.to_ascii_lowercase())
                    .map(|result| result.outcome);
                let failed = outcome == Some(Outcome::Failed);
                let untested = matches!(outcome, None | Some(Outcome::NotTested));
                (select.failed && failed) || (select.untested && untested)
            })
            .collect()
    } else {
        selected
    };

    let mut ids = Vec::new();
    for def in filtered {
        if require_ready && let Some(readiness) = readiness {
            let status = readiness.tests.iter().find(|test| test.id == def.id);
            let ready = status.map(|test| test.ready).unwrap_or(false);
            if !ready {
                let reason = status
                    .and_then(|test| test.missing.clone())
                    .map(|missing| format!("needs {missing}"))
                    .unwrap_or_else(|| "not possible now".into());
                return Err(SelectError::NotReady(format!(
                    "Not possible now: {} {reason}.",
                    def.title
                )));
            }
        }
        ids.push(def.id.to_string());
    }
    Ok(ids)
}

// ── Scripted steps: start, view, answer, wait ─────────────────────────────────────────────

#[derive(Serialize)]
#[serde(transparent)]
struct ViewOutput(View);

impl Render for ViewOutput {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let view = &self.0;
        writeln!(
            out,
            "{}   Test {} of {}",
            view.title.to_uppercase(),
            view.number,
            view.of
        )?;
        if !view.summary.trim().is_empty() {
            writeln!(out, "{}", clean_view_text(&view.summary))?;
        }
        writeln!(out)?;
        writeln!(out, "Step {} of {}", view.step, view.steps)?;
        if !view.text.trim().is_empty() {
            writeln!(out, "{}", clean_view_text(&view.text))?;
        }
        for finding in &view.findings {
            writeln!(out, "  {}", clean_view_text(finding))?;
        }
        match &view.phase {
            Phase::Do => {}
            Phase::Ask { question } => writeln!(out, "{}", clean_view_text(question))?,
            Phase::Consent => writeln!(out, "Is that all right?")?,
            Phase::Measuring {
                message,
                seconds_left,
            } => {
                if let Some(seconds) = seconds_left {
                    writeln!(
                        out,
                        "  {} ({seconds} seconds left)",
                        clean_view_text(message)
                    )?;
                } else {
                    writeln!(out, "  {}", clean_view_text(message))?;
                }
            }
            Phase::StepFailed { reason, help } | Phase::StepUnclear { reason, help } => {
                writeln!(out, "  THIS DID NOT WORK")?;
                writeln!(out, "  {}", clean_view_text(reason))?;
                for item in help {
                    writeln!(out, "  - {}", clean_view_text(item))?;
                }
            }
            Phase::Note => writeln!(out, "Add a note for the report.")?,
            Phase::TestDone { result } => {
                writeln!(out, "RESULT: {}", outcome_upper(result.outcome))?;
                if let Some(note) = &result.note {
                    writeln!(out, "Note: {}", clean_view_text(note))?;
                }
            }
            Phase::AllDone => writeln!(out, "FINISHED")?,
        }
        if !view.choices.is_empty() {
            let choices = format_inline_choices(&view.choices);
            if !choices.is_empty() {
                writeln!(out, "Choices: {choices}")?;
            }
        }
        Ok(())
    }
}

fn clean_view_text(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\r' => ' ',
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => '\u{FFFD}',
            c if c.is_control() && c != '\n' && c != '\t' => ' ',
            c => c,
        })
        .collect()
}

fn script_app(ctx: &Context) -> CliResult<IpcApp> {
    let target = ctx
        .target
        .as_ref()
        .map_err(|problem| CliError::Usage(problem.clone()))?
        .clone();
    Ok(IpcApp::new(target))
}

fn verify_script_app(app: &mut dyn App) -> CliResult {
    let status = app.status().map_err(map_app_cli)?;
    if !version_at_least(&status.version, 0, 2, 2) && status.built.is_none() {
        return Err(CliError::Failed(TOO_OLD.into()));
    }
    Ok(())
}

fn script_start(ctx: &Context, select: &TestSelectArgs) -> CliResult {
    let mut app = script_app(ctx)?;
    verify_script_app(&mut app)?;
    let store = Store::open(&default_dir()).map_err(CliError::Failed)?;
    let mut engine = Engine::open(store).map_err(CliError::Failed)?;
    let empty = BTreeMap::new();
    let readiness_value = readiness(&mut app, &empty).map_err(map_app_cli)?;
    let visible = visible_tests();
    let ready_ids: Vec<String> = readiness_value
        .tests
        .iter()
        .filter(|test| test.ready)
        .map(|test| test.id.to_string())
        .collect();
    let results = engine.store().results().map_err(CliError::Failed)?;
    let ids = resolve_selection(
        select,
        &visible,
        Some(&ready_ids),
        Some(&readiness_value),
        &results,
        false,
    )
    .map_err(|error| match error {
        SelectError::Usage(message) | SelectError::NotReady(message) => CliError::Usage(message),
    })?;
    if ids.is_empty() {
        return Err(CliError::Failed("no tests match".into()));
    }
    let paths = guide_paths(ctx);
    engine
        .store()
        .safety_copy(&paths.config_dir, &paths.library, app.now_ms())
        .map_err(CliError::Failed)?;
    let gear = readiness_value.found.gear;
    engine.start(&ids, gear).map_err(CliError::Failed)?;
    let view = engine
        .view()
        .ok_or_else(|| CliError::Failed("the test session did not start".into()))?;
    ctx.out.emit(&ViewOutput(view))
}

fn script_view(ctx: &Context) -> CliResult {
    let store = Store::open(&default_dir()).map_err(CliError::Failed)?;
    let engine = Engine::open(store).map_err(CliError::Failed)?;
    let view = engine.view().ok_or_else(no_session)?;
    ctx.out.emit(&ViewOutput(view))
}

fn script_answer(ctx: &Context, args: &TestAnswerArgs) -> CliResult {
    let store = Store::open(&default_dir()).map_err(CliError::Failed)?;
    let mut engine = Engine::open(store).map_err(CliError::Failed)?;
    if engine.view().is_none() {
        return Err(no_session());
    }
    let mut app = script_app(ctx)?;
    verify_script_app(&mut app)?;
    let input = match args.input {
        TestAnswerArg::Next => Input::Next,
        TestAnswerArg::Yes => Input::Yes,
        TestAnswerArg::No => Input::No,
        TestAnswerArg::NotSure => Input::NotSure,
        TestAnswerArg::Again => Input::Again,
        TestAnswerArg::Back => Input::Back,
        TestAnswerArg::Skip => Input::Skip,
        TestAnswerArg::StopWaiting => Input::StopWaiting,
        TestAnswerArg::Note => Input::Note(args.text.clone().unwrap_or_default()),
    };
    let view = engine
        .input(&mut app, input, answer_by(args))
        .map_err(CliError::Failed)?;
    ctx.out.emit(&ViewOutput(view))
}

/// Who gave a scripted answer. Only `--from person` counts for an ear or eye question.
fn answer_by(args: &TestAnswerArgs) -> AnsweredBy {
    match args.from {
        Some(TestFromArg::Person) => AnsweredBy::PersonThroughAssistant,
        Some(TestFromArg::Assistant) | None => AnsweredBy::Assistant,
    }
}

fn script_wait(ctx: &Context, seconds: u64) -> CliResult {
    let store = Store::open(&default_dir()).map_err(CliError::Failed)?;
    let mut engine = Engine::open(store).map_err(CliError::Failed)?;
    let mut view = engine.view().ok_or_else(no_session)?;
    if matches!(view.phase, Phase::Measuring { .. }) {
        let mut app = script_app(ctx)?;
        verify_script_app(&mut app)?;
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while matches!(view.phase, Phase::Measuring { .. }) && Instant::now() < deadline {
            let signature = phase_signature(&view);
            let started = Instant::now();
            view = engine.tick(&mut app).map_err(CliError::Failed)?;
            if !matches!(view.phase, Phase::Measuring { .. }) || phase_signature(&view) != signature
            {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let wait = Duration::from_millis(250)
                .saturating_sub(started.elapsed())
                .min(deadline.saturating_duration_since(now));
            thread::sleep(wait);
        }
    }
    ctx.out.emit(&ViewOutput(view))
}

fn phase_signature(view: &View) -> (u8, String) {
    match &view.phase {
        Phase::Do => (0, String::new()),
        Phase::Ask { question } => (1, question.clone()),
        Phase::Consent => (2, String::new()),
        Phase::Measuring { message, .. } => (3, message.clone()),
        Phase::StepFailed { reason, .. } => (4, reason.clone()),
        Phase::StepUnclear { reason, .. } => (5, reason.clone()),
        Phase::Note => (6, String::new()),
        Phase::TestDone { result } => (7, result.id.clone()),
        Phase::AllDone => (8, String::new()),
    }
}

fn no_session() -> CliError {
    CliError::Failed("No test session is open. Run `slktr-cli test start` first.".into())
}

// ── List, report and restore ──────────────────────────────────────────────────────────────

fn list(ctx: &Context, markdown: bool) -> CliResult {
    if markdown {
        if ctx.global.json {
            return Err(CliError::Usage(
                "--markdown cannot be used with --json".into(),
            ));
        }
        let text = catalog::markdown()
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let mut stdout = io::stdout().lock();
        match stdout
            .write_all(text.as_bytes())
            .and_then(|()| stdout.flush())
        {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
            Err(error) => Err(CliError::Failed(format!(
                "cannot write the result: {error}"
            ))),
            Ok(()) => Ok(()),
        }
    } else {
        let readiness_value = ctx.target.as_ref().ok().and_then(|target| {
            let mut app = IpcApp::new(target.clone());
            readiness(&mut app, &BTreeMap::new()).ok()
        });
        let store = Store::open(&default_dir()).ok();
        let results = store
            .as_ref()
            .and_then(|store| store.results().ok())
            .unwrap_or_default();
        ctx.out
            .emit(&build_list(readiness_value.as_ref(), &results))
    }
}

#[derive(Serialize)]
struct ListLast {
    outcome: Outcome,
    finished: String,
}

#[derive(Serialize)]
struct ListEntry {
    id: &'static str,
    title: &'static str,
    group: Group,
    minutes: u16,
    last: Option<ListLast>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ready: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing: Option<String>,
}

#[derive(Serialize)]
struct ListReport {
    tests: Vec<ListEntry>,
}

fn build_list(readiness: Option<&Readiness>, results: &[ResultRecord]) -> ListReport {
    let newest = newest_results(results);
    let tests = visible_tests()
        .into_iter()
        .map(|def| {
            let last = newest
                .get(&def.id.to_ascii_lowercase())
                .map(|result| ListLast {
                    outcome: result.outcome,
                    finished: result.finished.clone(),
                });
            let (ready, missing) = match readiness {
                None => (None, None),
                Some(readiness) => match readiness.tests.iter().find(|test| test.id == def.id) {
                    Some(status) if status.ready => (Some(true), None),
                    Some(status) => (Some(false), status.missing.clone()),
                    None => (Some(false), None),
                },
            };
            ListEntry {
                id: def.id,
                title: def.title,
                group: def.group,
                minutes: def.minutes,
                last,
                ready,
                missing,
            }
        })
        .collect();
    ListReport { tests }
}

impl Render for ListReport {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        let with_needs = self.tests.iter().any(|test| test.ready.is_some());
        let mut header = vec!["ID", "TEST", "TIME", "LAST"];
        if with_needs {
            header.push("NEEDS");
        }
        let mut rows: Vec<Vec<String>> = vec![header.iter().map(|h| (*h).to_string()).collect()];
        for test in &self.tests {
            let last = match &test.last {
                Some(last) => {
                    let date = last.finished.split(' ').next().unwrap_or("");
                    if date.is_empty() {
                        outcome_label(last.outcome).to_string()
                    } else {
                        format!("{} {date}", outcome_label(last.outcome))
                    }
                }
                None => "not tested".into(),
            };
            let mut row = vec![
                test.id.to_string(),
                test.title.to_string(),
                format!("{} min", test.minutes),
                last,
            ];
            if with_needs {
                row.push(match (test.ready, &test.missing) {
                    (Some(true), _) => "-".into(),
                    (Some(false), Some(missing)) => format!("needs {missing}"),
                    (Some(false), None) => "not possible now".into(),
                    (None, _) => "-".into(),
                });
            }
            rows.push(row);
        }
        let widths: Vec<usize> = (0..rows[0].len())
            .map(|column| {
                rows.iter()
                    .map(|row| row[column].chars().count())
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        for row in rows {
            let mut line = String::new();
            for (index, cell) in row.iter().enumerate() {
                if index > 0 {
                    line.push_str("  ");
                }
                let pad = widths[index].saturating_sub(cell.chars().count());
                line.push_str(cell);
                if index + 1 < row.len() {
                    line.push_str(&" ".repeat(pad));
                }
            }
            writeln!(out, "{}", line.trim_end())?;
        }
        Ok(())
    }
}

fn print_list<C: Console>(
    term: &mut Term<C>,
    readiness: Option<&Readiness>,
    results: &[ResultRecord],
) {
    let report = build_list(readiness, results);
    let mut buffer = Vec::new();
    let _ = report.render(&mut buffer);
    let text = String::from_utf8_lossy(&buffer);
    for line in text.lines() {
        if line.chars().count() <= WIDTH {
            term.line(line);
        } else {
            term.wrapped(line);
        }
    }
}

#[derive(Serialize)]
struct ReportOutput {
    file_name: String,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    saved: Option<String>,
}

impl Render for ReportOutput {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        write!(out, "{}", self.text)?;
        if !self.text.ends_with('\n') {
            writeln!(out)?;
        }
        Ok(())
    }
}

fn report(ctx: &Context, save: Option<&Path>) -> CliResult {
    let store = Store::open(&default_dir()).map_err(CliError::Failed)?;
    let results = store.results().map_err(CliError::Failed)?;
    let mut gear = results
        .last()
        .map(|result| result.gear.clone())
        .unwrap_or_default();
    if let Ok(target) = &ctx.target {
        let mut app = IpcApp::new(target.clone());
        if let Ok(readiness_value) = readiness(&mut app, &BTreeMap::new()) {
            gear = readiness_value.found.gear;
        }
    }
    let report = build_report(&results, &gear, system_now_ms());
    let text = report.text.replace("\r\n", "\n");
    let saved = if let Some(path) = save {
        std::fs::write(path, text.as_bytes()).map_err(|error| {
            CliError::Failed(format!("cannot save {}: {error}", path.display()))
        })?;
        Some(path.to_string_lossy().into_owned())
    } else {
        None
    };
    ctx.out.emit(&ReportOutput {
        file_name: report.file_name,
        text,
        saved,
    })
}

#[derive(Serialize)]
struct RestoreDoneJson {
    what: String,
    done: String,
}

#[derive(Serialize)]
struct RestoreChangedJson {
    what: String,
    now: String,
}

#[derive(Serialize)]
struct RestoreFailedJson {
    what: String,
    reason: String,
}

#[derive(Serialize)]
struct RestoreJson {
    restored: Vec<RestoreDoneJson>,
    changed_since: Vec<RestoreChangedJson>,
    failed: Vec<RestoreFailedJson>,
}

impl Render for RestoreJson {
    fn render(&self, out: &mut dyn Write) -> io::Result<()> {
        if self.restored.is_empty() && self.changed_since.is_empty() && self.failed.is_empty() {
            writeln!(out, "Nothing to put back.")?;
            return Ok(());
        }
        for done in &self.restored {
            writeln!(out, "Done. {}", done.done)?;
        }
        for changed in &self.changed_since {
            writeln!(
                out,
                "Not put back, because it changed since the test: {}",
                changed.what
            )?;
            writeln!(out, "  now: {}", changed.now)?;
        }
        for failed in &self.failed {
            writeln!(out, "Could not put back: {}", failed.what)?;
            writeln!(out, "  {}", failed.reason)?;
        }
        Ok(())
    }
}

fn restore_command(ctx: &Context) -> CliResult {
    let store = Store::open(&default_dir()).map_err(CliError::Failed)?;
    let pending = UndoList::new(&store).pending().map_err(CliError::Failed)?;
    if pending.is_empty() {
        return ctx.out.emit(&RestoreJson {
            restored: Vec::new(),
            changed_since: Vec::new(),
            failed: Vec::new(),
        });
    }
    let mut app = script_app(ctx)?;
    verify_script_app(&mut app)?;
    let items = UndoList::new(&store)
        .restore(&mut app, false)
        .map_err(map_app_cli)?;
    let collected = collect_restored(items);
    if !collected.done.is_empty() {
        Engine::open(store)
            .and_then(|mut engine| engine.restart_if_changed())
            .map_err(CliError::Failed)?;
    }
    ctx.out.emit(&RestoreJson {
        restored: collected
            .done
            .into_iter()
            .map(|done| RestoreDoneJson {
                what: done.entry.describe(),
                done: done.done,
            })
            .collect(),
        changed_since: collected
            .changed
            .into_iter()
            .map(|changed| RestoreChangedJson {
                what: changed.entry.describe(),
                now: changed.now,
            })
            .collect(),
        failed: collected
            .failed
            .into_iter()
            .map(|failed| RestoreFailedJson {
                what: failed.entry.describe(),
                reason: failed.reason,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use slktr_hwtest::Need;
    use slktr_ipc::protocol::{
        AppMode, AppStatusResult, AudioDevice, AudioDevicesResult, AudioSetParams,
        AudioStatusResult, ConsoleKind, DeckId, DeckSource, DeckStatusResult, DvsCalibrationState,
        DvsDeckStatus, DvsLockState, DvsMode, DvsSignalLossPolicy, DvsStatusResult,
        DvsTelemetryResult, HotplugState, InputRoute, LayoutKind, MidiMonitorResult,
        MidiStatusResult, MidiTarget, MidiTargetsResult, OutputRoute,
    };
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn test_clock() -> Arc<AtomicU64> {
        Arc::new(AtomicU64::new(1_798_502_340_000))
    }

    struct FakeConsole {
        lines: VecDeque<Option<String>>,
        output: String,
        clock: Arc<AtomicU64>,
        speed: u64,
    }

    impl FakeConsole {
        fn new(lines: &[&str]) -> Self {
            Self::with_clock(lines, test_clock())
        }

        fn with_clock(lines: &[&str], clock: Arc<AtomicU64>) -> Self {
            Self {
                lines: lines.iter().map(|line| Some((*line).to_string())).collect(),
                output: String::new(),
                clock,
                speed: 1,
            }
        }

        fn fast(mut self) -> Self {
            self.speed = 8;
            self
        }

        fn new_with_eof(mut self) -> Self {
            self.lines.push_back(None);
            self
        }
    }

    impl Console for FakeConsole {
        fn print(&mut self, text: &str) {
            self.output.push_str(text);
        }

        fn prompt(&mut self) -> Event {
            self.print("> ");
            match self.lines.pop_front() {
                Some(Some(line)) => {
                    self.output.push_str(&line);
                    self.output.push('\n');
                    Event::Line(line)
                }
                _ => {
                    self.output.push('\n');
                    Event::Eof
                }
            }
        }

        fn wait_event(&mut self, duration: Duration) -> Event {
            // Lines that are already queued belong to the next prompt. Only an end-of-input
            // marker is seen while measuring.
            if matches!(self.lines.front(), Some(None)) {
                self.lines.pop_front();
                return Event::Eof;
            }
            let step = duration.as_millis() as u64 * self.speed;
            self.clock.fetch_add(step, Ordering::Relaxed);
            Event::Empty
        }

        fn now_ms(&mut self) -> u64 {
            self.clock.load(Ordering::Relaxed)
        }
    }

    fn console_lines(output: &str) -> Vec<&str> {
        output.lines().collect()
    }

    #[test]
    fn wrapping_keeps_every_line_within_78_columns_and_ascii() {
        let sample = "Turn your speakers down before you start. Use a small system, not a club \
                      system. This is a much longer sentence with words of every length so it has \
                      to wrap over several lines cleanly.";
        let lines = wrap_prefixed(sample, WIDTH, "", "");
        assert!(lines.len() >= 3);
        for line in &lines {
            assert!(line.chars().count() <= WIDTH, "{line:?}");
            assert!(line.is_ascii(), "{line:?}");
        }
        let indented = wrap_prefixed(sample, WIDTH, "  ", "  ");
        for line in &indented {
            assert!(line.chars().count() <= WIDTH, "{line:?}");
            assert!(line.starts_with("  "), "{line:?}");
        }
        let hanging = wrap_prefixed(sample, WIDTH, "   1. ", "       ");
        for line in &hanging {
            assert!(line.chars().count() <= WIDTH, "{line:?}");
        }
        let long_word = "a".repeat(100);
        let broken = wrap_prefixed(&long_word, WIDTH, "", "");
        assert!(broken.iter().all(|line| line.chars().count() <= WIDTH));
        assert_eq!(broken.concat(), long_word);
    }

    #[test]
    fn unknown_input_repeats_the_choices_without_an_error() {
        let mut console = FakeConsole::new(&["wat", "N"]);
        let mut term = Term::new(&mut console);
        let choices = default_ask_choices();
        let repeat = print_choice_line(&mut term, &choices, Some(("q", "stop")));
        assert!(repeat.lines().all(|line| line.chars().count() <= WIDTH));
        let answer = choose_input(&mut term, &choices, &repeat, &[]).unwrap();
        assert!(matches!(answer, PromptResult::Input(Input::No)));
        let output = console.output.clone();
        assert!(!output.to_ascii_lowercase().contains("error"), "{output}");
        assert_eq!(output.matches("q = stop").count(), 2, "{output}");
    }

    #[test]
    fn answers_accept_case_spaces_and_full_words() {
        let choices = default_ask_choices();
        for (line, expected) in [
            ("YES", Input::Yes),
            ("  yes  ", Input::Yes),
            ("no", Input::No),
            ("NOT   SURE", Input::NotSure),
            ("not-sure", Input::NotSure),
            ("unsure", Input::NotSure),
            ("?", Input::NotSure),
            ("play it again", Input::Again),
            ("r", Input::Again),
            ("back", Input::Back),
            ("b", Input::Back),
            ("SKIP", Input::Skip),
            ("s", Input::Skip),
        ] {
            let mut console = FakeConsole::new(&[line]);
            let mut term = Term::new(&mut console);
            let answer = choose_input(&mut term, &choices, "choices", &[]).unwrap();
            match answer {
                PromptResult::Input(input) => assert_eq!(input, expected, "{line}"),
                other => panic!("{line}: {other:?}"),
            }
        }
        let mut console = FakeConsole::new(&["q"]);
        let mut term = Term::new(&mut console);
        assert!(matches!(
            choose_input(&mut term, &choices, "choices", &[]).unwrap(),
            PromptResult::Quit
        ));
        let mut console = FakeConsole::new(&["h", "yes"]);
        let mut term = Term::new(&mut console);
        assert!(matches!(
            choose_input(&mut term, &choices, "choices", &[]).unwrap(),
            PromptResult::Input(Input::Yes)
        ));
        assert!(console.output.contains("Type h for help"));
    }

    #[test]
    fn choice_lines_fit_with_the_long_ask_set() {
        let mut console = FakeConsole::new(&[]);
        let mut term = Term::new(&mut console);
        let choices = default_ask_choices();
        let line = print_choice_line(&mut term, &choices, Some(("q", "stop")));
        for part in line.lines() {
            assert!(part.chars().count() <= WIDTH, "{part:?}");
        }
        assert!(line.contains("r = play it again"), "{line}");
        assert!(line.contains("q = stop"), "{line}");
        // The example session's long choice line fits once the spacing is tightened.
        let consent = yes_no_choices();
        assert_eq!(format_inline_choices(&consent), "y = yes   n = no");
    }

    #[test]
    fn version_compare_accepts_newer_builds_and_the_next_release() {
        assert!(!version_at_least("0.2.1", 0, 2, 2));
        assert!(!version_at_least("0.2.1-beta", 0, 2, 2));
        assert!(version_at_least("0.2.2", 0, 2, 2));
        assert!(version_at_least("0.2.2-dev", 0, 2, 2));
        assert!(version_at_least("0.3.0", 0, 2, 2));
        assert!(version_at_least("1.0.0", 0, 2, 2));
        assert!(version_at_least("not-a-version", 0, 2, 2));
    }

    #[test]
    fn selection_takes_ids_groups_and_filters_in_catalog_order() {
        fn def(id: &'static str, group: Group, needs: &'static [Need]) -> &'static TestDef {
            Box::leak(Box::new(TestDef {
                id,
                group,
                audience: Audience::Everyone,
                title: "Test",
                summary: "",
                added_in: "0.2.2",
                minutes: 1,
                needs,
                steps: &[],
            }))
        }
        let a1 = def("A1", Group::Audio, &[]);
        let m5 = def("M5", Group::Midi, &[]);
        let v2 = def("V2", Group::Vinyl, &[Need::Turntable]);
        let l1 = def("L1", Group::Library, &[]);
        let visible = vec![a1, m5, v2, l1];
        let results = vec![ResultRecord {
            id: "V2".into(),
            outcome: Outcome::Failed,
            finished: "2026-12-28 21:40".into(),
            gear: Gear::default(),
            steps: vec![],
            note: None,
        }];
        let select = |what: &[&str], failed: bool, untested: bool| TestSelectArgs {
            what: what.iter().map(|s| (*s).to_string()).collect(),
            failed,
            untested,
        };
        let ids = |ids: Result<Vec<String>, SelectError>| match ids {
            Ok(ids) => ids,
            Err(SelectError::Usage(message)) | Err(SelectError::NotReady(message)) => {
                panic!("{message}")
            }
        };
        let ready = vec![
            "A1".to_string(),
            "M5".to_string(),
            "V2".to_string(),
            "L1".to_string(),
        ];
        assert_eq!(
            ids(resolve_selection(
                &select(&["vinyl"], false, false),
                &visible,
                Some(&ready),
                None,
                &results,
                false
            )),
            ["V2"]
        );
        assert_eq!(
            ids(resolve_selection(
                &select(&["L1", "A1"], false, false),
                &visible,
                Some(&ready),
                None,
                &results,
                false
            )),
            ["A1", "L1"]
        );
        assert_eq!(
            ids(resolve_selection(
                &select(&["all"], false, false),
                &visible,
                Some(&ready),
                None,
                &results,
                false
            )),
            ["A1", "M5", "V2", "L1"]
        );
        assert_eq!(
            ids(resolve_selection(
                &select(&["all"], true, false),
                &visible,
                Some(&ready),
                None,
                &results,
                false
            )),
            ["V2"]
        );
        assert_eq!(
            ids(resolve_selection(
                &select(&["all"], false, true),
                &visible,
                Some(&ready),
                None,
                &results,
                false
            )),
            ["A1", "M5", "L1"]
        );
        assert_eq!(
            ids(resolve_selection(
                &select(&["all"], true, true),
                &visible,
                Some(&ready),
                None,
                &results,
                false
            )),
            ["A1", "M5", "V2", "L1"]
        );
        assert_eq!(
            ids(resolve_selection(
                &select(&[], false, false),
                &visible,
                Some(&["A1".to_string(), "V2".to_string()]),
                None,
                &results,
                false
            )),
            ["A1", "V2"]
        );
        assert!(matches!(
            resolve_selection(
                &select(&["nope"], false, false),
                &visible,
                Some(&ready),
                None,
                &results,
                false
            ),
            Err(SelectError::Usage(_))
        ));
    }

    #[test]
    fn restore_sentences_and_summary_line_follow_the_example_wording() {
        let isolator = UndoEntry::IsolatorMode {
            before: IsolatorMode::SoundSystem,
            after: IsolatorMode::Club,
        };
        let buffer = UndoEntry::Buffer {
            before: 256,
            after: 64,
            device: None,
        };
        assert_eq!(
            restored_sentence(&isolator),
            "The isolator mode is Sound System again."
        );
        assert_eq!(restored_sentence(&buffer), "The sound buffer is 256 again.");
        assert_eq!(
            changes_sentence(std::slice::from_ref(&isolator), false),
            "SLKTR changed your isolator mode and put it back. Nothing else is different."
        );
        assert_eq!(
            changes_sentence(&[isolator, buffer], false),
            "SLKTR changed your isolator mode and the sound buffer and put them back. Nothing else is different."
        );
        assert_eq!(
            changes_sentence(&[], false),
            "SLKTR did not change anything."
        );
        assert!(changes_sentence(&[], true).contains("slktr-cli test restore"));
    }

    #[test]
    fn guided_text_lines_never_pass_78_columns() {
        let mut console = FakeConsole::new(&[]);
        let mut term = Term::new(&mut console);
        term.wrapped(SPEAKER_WARNING);
        term.wrapped_hanging("Sound dropouts, Headphones with the volume down, Load button on your controller, Record sticker", "  Not tested    ", "                ");
        term.line(&format!(
            "{:<67}Test 1 of 1",
            "TURNTABLE UNPLUGGED AND BACK"
        ));
        for line in console_lines(&console.output) {
            assert!(line.chars().count() <= WIDTH, "{line:?}");
            assert!(line.is_ascii(), "{line:?}");
        }
    }

    // ── Simulated SLKTR for the guided flow ───────────────────────────────────────────────

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("slktr-cli-test-{tag}-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn paths(&self) -> GuidePaths {
            GuidePaths {
                config_dir: self.0.join("config"),
                library: self.0.join("config").join("library.db"),
            }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fake_deck(id: DeckId, playing: bool) -> DeckStatusResult {
        DeckStatusResult {
            deck: id,
            source: DeckSource::File,
            loading: false,
            is_playing: playing,
            playhead_samples: 0,
            playhead_seconds: 0.0,
            sample_rate: 48_000,
            duration_seconds: 0.0,
            playback_rate: 1.0,
            bpm: None,
            key: None,
            title: None,
            artist: None,
            path_key: None,
            loop_active: false,
            loop_beats: None,
            sync: false,
            master: false,
            quantize: false,
            load_error: None,
            dvs: None,
            mixer: None,
        }
    }

    fn fake_audio(active: bool) -> AudioStatusResult {
        AudioStatusResult {
            running: true,
            output: Some("Studio Interface".into()),
            output_id: Some("asio-1".into()),
            system_default: Some(false),
            engine_sample_rate: 48_000,
            device_sample_rate: 48_000,
            buffer_frames: Some(256),
            output_latency_ms: Some(5.0),
            full_duplex: true,
            booth_gain_db: 0.0,
            routes: vec![
                OutputRoute {
                    bus: "master".into(),
                    device: Some("Studio Interface".into()),
                    device_id: Some("asio-1".into()),
                    pair: "1/2".into(),
                    active: true,
                },
                OutputRoute {
                    bus: "cue".into(),
                    device: Some("Studio Interface".into()),
                    device_id: Some("asio-1".into()),
                    pair: "3/4".into(),
                    active: true,
                },
            ],
            inputs: vec![InputRoute {
                slot: "deck_a".into(),
                device: Some("Turntable In".into()),
                device_id: Some("in-42".into()),
                pair: "1/2".into(),
                mode: "live".into(),
                sample_rate: Some(48_000),
                active,
            }],
            hotplug: if active {
                HotplugState::Ready
            } else {
                HotplugState::Lost
            },
            device_generation: 1,
            xruns: 0,
            last_error: None,
        }
    }

    fn fake_dvs_deck(deck: DeckId, locked: bool) -> DvsDeckStatus {
        DvsDeckStatus {
            deck,
            mode: DvsMode::Abs,
            effective_mode: DvsMode::Abs,
            format: slktr_ipc::protocol::DvsTimecodeFormat::SeratoVinylA,
            riaa: false,
            input_gain_db: 0.0,
            threshold_db: -42.0,
            lead_in_seconds: 0.0,
            lead_in_offset_secs: 0.0,
            swap_channels: false,
            on_signal_loss: DvsSignalLossPolicy::FallbackInt,
            hold_ms: 300,
            auto_relock: true,
            lock: if locked {
                DvsLockState::Locked
            } else {
                DvsLockState::Unlocked
            },
            signal_quality: if locked { 1.0 } else { 0.0 },
            calibration: DvsCalibrationState::Idle,
        }
    }

    struct FakeApp {
        clock: Arc<AtomicU64>,
        v2: bool,
        busy: bool,
        play_deck: bool,
        play_after: usize,
        status_calls: usize,
        dvs_calls: usize,
        /// Status reads since the last timecode read, so the interface can go away in the step
        /// that follows a record check.
        since_dvs: usize,
        isolator: IsolatorMode,
        buffer: Option<u32>,
        audio: AudioStatusResult,
        last_audio: Option<AudioSetParams>,
    }

    impl FakeApp {
        fn new(clock: Arc<AtomicU64>) -> Self {
            Self {
                clock,
                v2: false,
                busy: false,
                play_deck: false,
                play_after: 0,
                status_calls: 0,
                dvs_calls: 0,
                since_dvs: 0,
                isolator: IsolatorMode::SoundSystem,
                buffer: Some(256),
                audio: fake_audio(true),
                last_audio: None,
            }
        }

        fn v2(clock: Arc<AtomicU64>) -> Self {
            let mut app = Self::new(clock);
            app.v2 = true;
            app
        }

        fn a3(clock: Arc<AtomicU64>) -> Self {
            let mut app = Self::new(clock);
            app.play_deck = true;
            app.play_after = 3;
            app
        }

        fn busy(clock: Arc<AtomicU64>) -> Self {
            let mut app = Self::new(clock);
            app.busy = true;
            app
        }

        fn with_buffer(mut self, frames: u32) -> Self {
            self.buffer = Some(frames);
            self.audio.buffer_frames = Some(frames);
            self
        }
    }

    impl App for FakeApp {
        fn now_ms(&mut self) -> u64 {
            self.clock.load(Ordering::Relaxed)
        }

        fn status(&mut self) -> Result<AppStatusResult, AppError> {
            self.status_calls += 1;
            let playing = if self.busy {
                true
            } else if self.v2 {
                false
            } else {
                self.play_deck && self.status_calls >= self.play_after
            };
            if self.v2 {
                self.since_dvs += 1;
                let unplugged = self.dvs_calls > 0 && self.since_dvs == 2;
                self.audio = fake_audio(!unplugged);
            }
            self.audio.buffer_frames = self.buffer;
            Ok(AppStatusResult {
                version: "0.2.2".into(),
                pid: 1,
                mode: AppMode {
                    console: ConsoleKind::Dj,
                    layout: LayoutKind::DualDeck,
                },
                tooltip_mode: Default::default(),
                locale: Default::default(),
                audio_running: true,
                master_deck: None,
                crossfader: 0.0,
                deck_a: fake_deck(DeckId::A, playing),
                deck_b: fake_deck(DeckId::B, false),
                mic: None,
                fx: None,
                audio: Some(self.audio.clone()),
                update: None,
                built: Some("2026-12-28 19:12".into()),
                recording: self.busy.then_some(true),
                auto_dj: None,
                enter_deck: Some(DeckId::B),
                cue_split: None,
            })
        }

        fn isolator_mode(&mut self) -> Result<IsolatorMode, AppError> {
            Ok(self.isolator)
        }

        fn audio_devices(&mut self) -> Result<AudioDevicesResult, AppError> {
            Ok(AudioDevicesResult {
                generation: 1,
                devices: vec![AudioDevice {
                    id: "asio-1".into(),
                    name: "Studio Interface".into(),
                    host: "ASIOnew".into(),
                    input_channels: 2,
                    output_channels: 2,
                    default_input: false,
                    default_output: false,
                    sample_rates: vec![48_000],
                    buffer_frames_min: Some(64),
                    buffer_frames_max: Some(1024),
                }],
            })
        }

        fn dvs_status(&mut self) -> Result<DvsStatusResult, AppError> {
            self.dvs_calls += 1;
            self.since_dvs = 0;
            let locked = if self.v2 { self.dvs_calls == 1 } else { true };
            Ok(DvsStatusResult {
                dvs_enabled: true,
                deck_a: fake_dvs_deck(DeckId::A, locked),
                deck_b: fake_dvs_deck(DeckId::B, false),
            })
        }

        fn dvs_telemetry(&mut self, _deck: DeckId) -> Result<DvsTelemetryResult, AppError> {
            Err(AppError::Other("not needed".into()))
        }

        fn midi_status(&mut self) -> Result<MidiStatusResult, AppError> {
            Ok(MidiStatusResult {
                input_port: Some("RP-8000 MK2".into()),
                wanted_input_port: None,
                input_status: "connected".into(),
                output_port: None,
                wanted_output_port: None,
                output_status: String::new(),
                feedback_enabled: false,
                soft_takeover: false,
                active_preset: "Reloop RP-8000 MK2".into(),
                binding_count: 1,
                led_rule_count: 0,
                dropped_in: 0,
                dropped_out: 0,
                learn_active: false,
            })
        }

        fn midi_targets(&mut self) -> Result<MidiTargetsResult, AppError> {
            Ok(MidiTargetsResult {
                targets: vec![MidiTarget {
                    source: "ch1:note34".into(),
                    target: "action:crate_load_selected".into(),
                    relative: false,
                }],
            })
        }

        fn midi_monitor(&mut self, _after: Option<u64>) -> Result<MidiMonitorResult, AppError> {
            Err(AppError::Other("not needed".into()))
        }

        fn set_isolator_mode(&mut self, mode: IsolatorMode) -> Result<(), AppError> {
            self.isolator = mode;
            Ok(())
        }

        fn set_pickup(&mut self, _on: bool) -> Result<(), AppError> {
            Ok(())
        }

        fn set_audio(&mut self, params: &AudioSetParams) -> Result<(), AppError> {
            if let Some(frames) = params.buffer_frames {
                self.buffer = Some(frames);
                self.audio.buffer_frames = Some(frames);
            }
            self.last_audio = Some(params.clone());
            Ok(())
        }

        fn reload_library(&mut self) -> Result<(), AppError> {
            Ok(())
        }
    }

    /// Every question answered with yes, one at a time as the terminal asks them.
    fn all_yes(clock: &Arc<AtomicU64>) -> (usize, Readiness) {
        let mut probe = FakeApp::new(clock.clone());
        let mut told = BTreeMap::new();
        loop {
            let ready = readiness(&mut probe, &told).unwrap();
            let Some(question) = ready.questions.first() else {
                return (told.len(), ready);
            };
            told.insert(question.need, true);
        }
    }

    fn menu_index(clock: &Arc<AtomicU64>, id: &str) -> usize {
        let (_, ready) = all_yes(clock);
        ready
            .tests
            .iter()
            .filter(|test| test.ready)
            .position(|test| test.id == id)
            .unwrap_or_else(|| panic!("{id} should be ready"))
            + 1
    }

    fn question_count() -> usize {
        all_yes(&test_clock()).0
    }

    fn run_lines(
        dir: &TempDir,
        app: &mut FakeApp,
        lines: Vec<String>,
        eof_sentinel: bool,
    ) -> (String, Result<(), GuidedError>) {
        let clock = app.clock.clone();
        let slices: Vec<&str> = lines.iter().map(String::as_str).collect();
        let mut console = FakeConsole::with_clock(&slices, clock).fast();
        if eof_sentinel {
            console = console.new_with_eof();
        }
        let paths = dir.paths();
        let result = run_guided(
            &mut console,
            app,
            &dir.path().join("store"),
            GuideMode::Menu,
            &paths,
        );
        (console.output, result)
    }

    #[test]
    fn busy_warning_needs_the_word_test_and_enter_leaves() {
        let dir = TempDir::new("busy");
        let clock = test_clock();
        let mut app = FakeApp::busy(clock.clone());
        let (output, result) = run_lines(
            &dir,
            &mut app,
            vec!["wat".into(), "test".into(), "q".into()],
            false,
        );
        assert!(
            matches!(result, Ok(()) | Err(GuidedError::Quit)),
            "{result:?}"
        );
        assert!(
            output.contains("Wait: A recording is running and Deck A is playing."),
            "{output}"
        );
        assert_eq!(
            output
                .matches("Type  test  to go on anyway, or press Enter to leave.")
                .count(),
            2,
            "{output}"
        );
        assert!(output.contains("SLKTR EQUIPMENT TEST"), "{output}");

        let dir = TempDir::new("busy-leave");
        let mut app = FakeApp::busy(clock);
        let (output, result) = run_lines(&dir, &mut app, vec![String::new()], false);
        assert!(
            matches!(result, Ok(()) | Err(GuidedError::Quit)),
            "{result:?}"
        );
        assert!(output.contains("Do not run them during a set."), "{output}");
        assert!(!output.contains("SLKTR EQUIPMENT TEST"), "{output}");
    }

    #[test]
    fn unknown_menu_input_repeats_the_choices_without_an_error() {
        let dir = TempDir::new("unknown");
        let clock = test_clock();
        let mut app = FakeApp::new(clock);
        // The splitter, an old mapping and a turntable. The record questions need a turntable.
        let mut lines: Vec<String> = vec!["n".into(); 3];
        lines.push("wat".into());
        lines.push("q".into());
        let (output, _) = run_lines(&dir, &mut app, lines, false);
        assert!(!output.to_ascii_lowercase().contains("error:"), "{output}");
        assert_eq!(output.matches("a = all of them").count(), 2, "{output}");
    }

    #[test]
    fn pending_changes_are_offered_before_the_start_screen() {
        let dir = TempDir::new("pending");
        {
            let store = Store::open(&dir.path().join("store")).unwrap();
            UndoList::new(&store)
                .record(UndoEntry::Buffer {
                    before: 256,
                    after: 64,
                    device: None,
                })
                .unwrap();
        }
        let clock = test_clock();
        let mut app = FakeApp::new(clock).with_buffer(64);
        app.audio.output = None;
        app.audio.output_id = None;
        let (output, result) = run_lines(&dir, &mut app, vec!["r".into(), "q".into()], false);
        assert!(
            matches!(result, Ok(()) | Err(GuidedError::Quit)),
            "{result:?}"
        );
        assert!(
            output.starts_with("The last test did not finish. These things are still changed:"),
            "{output}"
        );
        assert!(
            output.contains("Sound buffer: now 64, before 256"),
            "{output}"
        );
        assert!(
            output.contains("Done. The sound buffer is 256 again."),
            "{output}"
        );
        assert!(output.contains("SLKTR EQUIPMENT TEST"), "{output}");
        assert!(
            output.find("The last test did not finish.").unwrap()
                < output.find("SLKTR EQUIPMENT TEST").unwrap()
        );
        assert_eq!(app.buffer, Some(256));
    }

    #[test]
    fn a_test_whose_changes_were_put_back_after_a_crash_starts_from_step_one() {
        let dir = TempDir::new("crash");
        let clock = test_clock();
        let mut app = FakeApp::new(clock);
        {
            let mut engine = Engine::open(Store::open(&dir.path().join("store")).unwrap()).unwrap();
            engine.start(&["M2".to_string()], Gear::default()).unwrap();
            engine
                .input(&mut app, Input::Yes, AnsweredBy::Person)
                .unwrap();
            assert_eq!(engine.view().unwrap().step, 2);
        }
        let (output, _) = run_lines(&dir, &mut app, vec!["r".into(), "q".into()], false);
        assert!(
            output.contains("Middle of a band knob, step 1 of 6"),
            "{output}"
        );
    }

    #[test]
    fn end_of_input_stops_and_saves_the_session() {
        let dir = TempDir::new("eof");
        let clock = test_clock();
        let mut app = FakeApp::v2(clock.clone());
        let mut lines: Vec<String> = vec!["y".into(); question_count()];
        lines.push(menu_index(&clock, "V2").to_string());
        lines.extend([String::new(), String::new(), String::new()]);
        let (output, result) = run_lines(&dir, &mut app, lines, true);
        assert!(result.is_ok(), "{result:?}");
        assert!(output.contains("Stopped. Your place is saved."), "{output}");
        let store = Store::open(&dir.path().join("store")).unwrap();
        assert!(
            store.session().unwrap().is_some(),
            "session should be saved"
        );
    }

    #[test]
    fn the_example_session_runs_with_a_failed_test_passed_test_note_and_summary() {
        let dir = TempDir::new("example");

        // First run: Turntable unplugged and back fails and gets a note.
        let clock = test_clock();
        let mut app = FakeApp::v2(clock.clone());
        let mut lines: Vec<String> = vec!["y".into(); question_count()];
        lines.push(menu_index(&clock, "V2").to_string());
        lines.extend([String::new(), String::new(), String::new()]);
        lines.extend([
            "c".into(),
            "c".into(),
            "c".into(),
            "it worked after I set the deck to INT and back to ABS".into(),
            "n".into(),
        ]);
        let (failed_output, result) = run_lines(&dir, &mut app, lines, false);
        assert!(result.is_ok(), "{result:?}");
        assert!(
            failed_output.contains("SLKTR EQUIPMENT TEST"),
            "{failed_output}"
        );
        assert!(
            failed_output.contains("TURNTABLE UNPLUGGED AND BACK"),
            "{failed_output}"
        );
        assert!(failed_output.contains("RESULT: FAILED"), "{failed_output}");
        assert!(
            failed_output.contains("Saved. SLKTR kept what it measured and your note."),
            "{failed_output}"
        );
        assert!(failed_output.contains("FINISHED"), "{failed_output}");

        // Second run: Changing the isolator mode passes; summary and report follow.
        let clock = test_clock();
        let mut app = FakeApp::a3(clock.clone());
        // One yes keeps every answer of the first run.
        let mut lines: Vec<String> = vec!["y".into()];
        lines.push(menu_index(&clock, "A3").to_string());
        lines.extend(["y".into(), "n".into(), "y".into()]);
        let (passed_output, result) = run_lines(&dir, &mut app, lines, false);
        assert!(result.is_ok(), "{result:?}");
        assert!(
            passed_output.contains("Last time you told SLKTR:"),
            "{passed_output}"
        );
        assert!(
            passed_output.contains("CHANGING THE ISOLATOR MODE"),
            "{passed_output}"
        );
        assert!(
            passed_output.contains("Is that all right?   y = yes   n = no"),
            "{passed_output}"
        );
        assert!(passed_output.contains("RESULT: PASSED"), "{passed_output}");
        assert!(passed_output.contains("FINISHED"), "{passed_output}");
        assert!(passed_output.contains("Passed"), "{passed_output}");
        assert!(
            passed_output.contains("Changing the isolator mode"),
            "{passed_output}"
        );
        assert!(passed_output.contains("Failed"), "{passed_output}");
        assert!(
            passed_output.contains("Turntable unplugged and back"),
            "{passed_output}"
        );
        assert!(passed_output.contains("Not tested"), "{passed_output}");
        assert!(
            passed_output.contains(
                "SLKTR changed your isolator mode and put it back. Nothing else is different."
            ),
            "{passed_output}"
        );
        assert!(
            passed_output.contains("Saved as: equipment-report-"),
            "{passed_output}"
        );
        assert!(
            passed_output.contains("SLKTR equipment test,"),
            "{passed_output}"
        );
        let report_file = std::fs::read_dir(dir.path().join("store"))
            .unwrap()
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("equipment-report-")
            })
            .expect("report saved in the suite folder");
        let report = std::fs::read_to_string(report_file.path()).unwrap();
        assert!(
            report.contains("FAILED  Turntable unplugged and back"),
            "{report}"
        );
        assert!(
            report.contains("PASSED  Changing the isolator mode"),
            "{report}"
        );
        assert!(
            report.contains("Note: it worked after I set the deck to INT and back to ABS"),
            "{report}"
        );

        for output in [&failed_output, &passed_output] {
            for line in output.lines() {
                assert!(line.chars().count() <= WIDTH, "line too long: {line:?}");
                assert!(line.is_ascii(), "line not ASCII: {line:?}");
            }
        }
    }

    #[test]
    fn stopping_after_the_small_buffer_puts_the_buffer_back_and_starts_the_test_again() {
        let dir = TempDir::new("stop-halfway");
        let clock = test_clock();
        let mut app = FakeApp::a3(clock.clone());
        let mut lines: Vec<String> = vec!["y".into(); question_count()];
        lines.push(menu_index(&clock, "A1").to_string());
        lines.extend(["", "", "y", "q"].map(String::from));
        let (output, result) = run_lines(&dir, &mut app, lines, false);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(
            app.last_audio
                .as_ref()
                .and_then(|params| params.buffer_frames),
            Some(256),
            "{output}"
        );
        assert!(
            output.contains("This test then starts from step 1."),
            "{output}"
        );
        let store = Store::open(&dir.path().join("store")).unwrap();
        assert_eq!(store.session().unwrap().unwrap().step, 0, "{output}");
        assert!(UndoList::new(&store).pending().unwrap().is_empty());
    }

    #[test]
    fn answer_from_maps_person_through_assistant_and_default_to_assistant() {
        let args = |from| TestAnswerArgs {
            input: TestAnswerArg::Yes,
            text: None,
            from,
        };
        assert_eq!(
            answer_by(&args(Some(TestFromArg::Person))),
            AnsweredBy::PersonThroughAssistant
        );
        assert_eq!(
            answer_by(&args(Some(TestFromArg::Assistant))),
            AnsweredBy::Assistant
        );
        assert_eq!(answer_by(&args(None)), AnsweredBy::Assistant);
    }
}
